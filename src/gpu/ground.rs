//! The detailed ground: streets drawn from their tiles, and photos. The roads are drawn once into a
//! picture of their own, which goes under the radar and then faintly over it.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use rune_gpu::{
    AddressMode, Color, CommandEncoder, FilterMode, LoadOp, Operations, RenderPassColorAttachment, RenderPassDescriptor, Sampler, SamplerDescriptor, StoreOp,
};

use super::*;
use crate::geo::Point;
use crate::theme::{PHOTOS, Streets};
use crate::tiles::mvt::{EXTENT, Fill, Line};
use crate::tiles::{self, Key, Piece, STREETS_FROM, Tile, TileId, Tiles, Upload};

/// What the roads' own picture is kept in.
const ROADS: TextureFormat = TextureFormat::Rgba8Unorm;

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
struct View {
    origin: [f32; 2],
    step: f32,
    encoded: f32,
    target_size: [f32; 2],
    line: [f32; 2],
    color: [f32; 4],
    within: [f32; 4],
    part: [f32; 4],
    tone: [f32; 4],
}

enum Loaded {
    Streets { points: Buffer, indices: Buffer, segments: Buffer },
    Photo(BindGroup),
}

struct Pipes {
    shape: RenderPipeline,
    line: RenderPipeline,
    flat: RenderPipeline,
    photo: RenderPipeline,
    roads: RenderPipeline,
}

/// What a picture of roads was drawn from: while it's the same, so is the picture.
#[derive(PartialEq)]
struct Drawn {
    camera: Camera,
    size: [u32; 2],
    density: f32,
    theme: Theme,
    pieces: Vec<(usize, TileId)>,
}

struct Roads {
    of: Drawn,
    view: TextureView,
    group: BindGroup,
}

pub struct Ground {
    module: ShaderModule,
    views: Rc<Views>,
    layout: BindGroupLayout,
    sampler: Sampler,
    pipes: HashMap<TextureFormat, Pipes>,
    loaded: HashMap<Key, (Arc<Tile>, Loaded)>,
    roads: Option<Roads>,
    /// What to draw this frame.
    shown: tiles::Ground,
}

/// Where the map is in the target, and how it's drawn there.
#[derive(Clone, Copy)]
pub struct Place {
    pub camera: Camera,
    /// Left, top, width and height, in pixels.
    pub slot: [f32; 4],
    pub target_size: [f32; 2],
    pub encoded: f32,
    pub density: f32,
    /// What may be drawn on, as left, top, width and height.
    pub scissor: [u32; 4],
}

impl Place {
    fn view(&self) -> View {
        View { encoded: self.encoded, target_size: self.target_size, ..View::default() }
    }

    fn px(&self, p: Point) -> [f64; 2] {
        let scale = self.camera.scale() * self.density as f64;
        let c = self.camera.center;
        [(p.x - c.x) * scale + (self.slot[0] + self.slot[2] / 2.0) as f64, (p.y - c.y) * scale + (self.slot[1] + self.slot[3] / 2.0) as f64]
    }

    /// A tile's corners, as left, top, right and bottom.
    fn rect(&self, id: TileId) -> [f64; 4] {
        let (min, max) = id.bounds();
        let ([x0, y0], [x1, y1]) = (self.px(min), self.px(max));
        [x0, y0, x1, y1]
    }

    /// Set so that a tile's own coordinates land where they belong.
    fn over(&self, id: TileId) -> View {
        let [x, y, right, _] = self.rect(id);
        View { origin: [x as f32, y as f32], step: ((right - x) / EXTENT) as f32, ..self.view() }
    }

    /// The pixels a tile covers, of those that may be drawn on. Neighbours share an edge exactly.
    fn clip(&self, id: TileId) -> Option<[u32; 4]> {
        let [x, y, w, h] = self.scissor.map(|v| v as f64);
        let [x0, y0, x1, y1] = self.rect(id).map(f64::round);
        let (left, top, right, bottom) = (x0.max(x), y0.max(y), x1.min(x + w), y1.min(y + h));
        (right > left && bottom > top).then(|| [left, top, right - left, bottom - top].map(|v| v as u32))
    }
}

impl Ground {
    pub fn new(device: &Device, views: &Rc<Views>) -> Self {
        let module = shaders::GROUND.module(device);
        let layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor { label: Some("ground"), entries: shaders::GROUND.groups[1] });
        let sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("ground"),
            address_mode_u: AddressMode::ClampToEdge,
            address_mode_v: AddressMode::ClampToEdge,
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..Default::default()
        });
        Self { module, views: views.clone(), layout, sampler, pipes: HashMap::new(), loaded: HashMap::new(), roads: None, shown: Default::default() }
    }

    pub fn ready(&mut self, device: &Device, format: TextureFormat) {
        if self.pipes.contains_key(&format) {
            return;
        }
        let groups = [Some(&self.views.layout), Some(&self.layout)];
        let build = |name: &str, topology, buffers: &[Option<VertexBufferLayout<'_>>]| {
            let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
                label: Some(name),
                bind_group_layouts: &groups[..shaders::GROUND.given(name)],
                immediate_size: 0,
            });
            let (vs, fs) = (format!("{name}_vs"), format!("{name}_fs"));
            device.create_render_pipeline(&RenderPipelineDescriptor {
                label: Some(name),
                layout: Some(&layout),
                vertex: VertexState { module: &self.module, entry_point: Some(&vs), compilation_options: Default::default(), buffers },
                fragment: Some(FragmentState {
                    module: &self.module,
                    entry_point: Some(&fs),
                    compilation_options: Default::default(),
                    targets: &[Some(ColorTargetState { format, blend: Some(BlendState::ALPHA_BLENDING), write_mask: ColorWrites::ALL })],
                }),
                primitive: PrimitiveState { topology, ..Default::default() },
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        };
        let point = [VertexAttribute { format: VertexFormat::Sint16x2, offset: 0, shader_location: 0 }];
        let segment = [VertexAttribute { format: VertexFormat::Sint16x4, offset: 0, shader_location: 0 }];
        let points = VertexBufferLayout { array_stride: 4, step_mode: VertexStepMode::Vertex, attributes: &point };
        let segments = VertexBufferLayout { array_stride: 8, step_mode: VertexStepMode::Instance, attributes: &segment };
        let pipes = timed("streets and photos", || Pipes {
            shape: build("shape", PrimitiveTopology::TriangleList, &[Some(points)]),
            line: build("line", PrimitiveTopology::TriangleStrip, &[Some(segments)]),
            flat: build("flat", PrimitiveTopology::TriangleStrip, &[]),
            photo: build("photo", PrimitiveTopology::TriangleStrip, &[]),
            roads: build("roads", PrimitiveTopology::TriangleStrip, &[]),
        });
        self.pipes.insert(format, pipes);
    }

    /// Uploads what's newly on show. What a tile holds goes to the GPU once and isn't kept twice, so
    /// when the GPU loses it, `tiles` is told.
    pub fn load(&mut self, device: &Device, queue: &Queue, tiles: &Tiles, shown: tiles::Ground) {
        self.loaded.retain(|_, (tile, _)| Arc::strong_count(tile) > 1);
        for piece in shown.streets.iter().chain(&shown.photos) {
            let tile = &piece.tile;
            if self.loaded.get(&tile.key).is_some_and(|(held, _)| Arc::ptr_eq(held, tile)) {
                continue;
            }
            let Some(upload) = tile.upload.lock().ok().and_then(|mut u| u.take()) else {
                tiles.lost().store(true, Ordering::Relaxed);
                continue;
            };
            let loaded = self.upload(device, queue, upload);
            self.loaded.insert(tile.key, (tile.clone(), loaded));
        }
        self.shown = shown;
    }

    fn upload(&self, device: &Device, queue: &Queue, upload: Upload) -> Loaded {
        match upload {
            Upload::Streets { points, indices, segments } => Loaded::Streets {
                points: buffer(device, cast_slice(&points), BufferUsages::VERTEX),
                indices: buffer(device, cast_slice(&indices), BufferUsages::INDEX),
                segments: buffer(device, cast_slice(&segments), BufferUsages::VERTEX),
            },
            Upload::Photo { width, height, rgba } => {
                let texture = self.texture(device, [width, height], TextureUsages::COPY_DST);
                let layout = TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(width * 4), rows_per_image: None };
                queue.write_texture(texture.as_image_copy(), &rgba, layout, Extent3d { width, height, depth_or_array_layers: 1 });
                Loaded::Photo(self.group(device, &texture.create_view(&Default::default())))
            }
        }
    }

    fn texture(&self, device: &Device, [width, height]: [u32; 2], usage: TextureUsages) -> rune_gpu::Texture {
        device.create_texture(&TextureDescriptor {
            label: Some("ground"),
            size: Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: ROADS,
            usage: usage | TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
    }

    fn group(&self, device: &Device, view: &TextureView) -> BindGroup {
        device.create_bind_group(&BindGroupDescriptor {
            label: Some("ground"),
            layout: &self.layout,
            entries: &[
                BindGroupEntry { binding: 0, resource: BindingResource::TextureView(view) },
                BindGroupEntry { binding: 1, resource: BindingResource::Sampler(&self.sampler) },
            ],
        })
    }

    /// Draws the picture of roads, unless the last one will do. `size` is the map's, in pixels.
    pub fn draw_roads(&mut self, device: &Device, encoder: &mut CommandEncoder, camera: Camera, size: [u32; 2], density: f32, theme: Theme) {
        if self.shown.streets.is_empty() || size.contains(&0) {
            self.roads = None;
            return;
        }
        let pieces = self.shown.streets.iter().map(|p| (Arc::as_ptr(&p.tile) as usize, p.within)).collect();
        let of = Drawn { camera, size, density, theme, pieces };
        if self.roads.as_ref().is_some_and(|r| r.of == of) {
            return;
        }
        self.ready(device, ROADS);
        let (view, group) = match self.roads.take().filter(|r| r.of.size == size) {
            Some(roads) => (roads.view, roads.group),
            None => {
                let view = self.texture(device, size, TextureUsages::RENDER_ATTACHMENT).create_view(&Default::default());
                let group = self.group(device, &view);
                (view, group)
            }
        };
        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            label: Some("roads"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: Operations { load: LoadOp::Clear(Color::TRANSPARENT), store: StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        let [w, h] = size.map(|s| s as f32);
        let place = Place { camera, slot: [0.0, 0.0, w, h], target_size: [w, h], encoded: 1.0, density, scissor: [0, 0, size[0], size[1]] };
        pass.set_pipeline(&self.pipes[&ROADS].line);
        let paint = theme.streets();
        for piece in &self.shown.streets {
            self.roads_of(&mut pass, &place, piece, &paint);
        }
        drop(pass);
        self.roads = Some(Roads { of, view, group });
    }

    /// Every casing goes under every road, so that crossings look open.
    fn roads_of(&self, pass: &mut RenderPass<'_>, place: &Place, piece: &Piece, paint: &Streets) {
        let (Some(part), Some((_, Loaded::Streets { segments, .. }))) = (place.clip(piece.within), self.loaded.get(&piece.tile.key)) else { return };
        clip(pass, part);
        pass.set_vertex_buffer(0, segments.slice(..));
        let over = place.over(piece.tile.key.1);
        for casing in [true, false] {
            for (line, range) in piece.tile.streets.lines.iter().filter(|(line, _)| *line != Line::Stream) {
                let Some((mut width, mut alpha)) = width(*line, place.camera.zoom) else { continue };
                let mut color = color(*line, paint);
                if casing {
                    if !is_edged(*line) || width < 2.2 {
                        continue;
                    }
                    (width, color) = (width + 1.6, paint.casing);
                }
                width *= place.density;
                // Thinner than a pixel can only be fainter.
                (width, alpha) = (width.max(1.0), alpha * width.min(1.0));
                let [r, g, b] = color;
                self.views.tell(pass, &View { line: [width, (width > 2.5) as u32 as f32], color: [r, g, b, alpha], ..over });
                pass.draw(0..4, range.clone());
            }
        }
    }

    /// Land, water, parks and buildings, or photos. Leaves the scissor as `place` has it.
    pub fn draw_ground(&self, pass: &mut RenderPass<'_>, format: TextureFormat, place: &Place, theme: Theme) {
        let pipes = &self.pipes[&format];
        if !(theme.has_photos() && self.shown.photos_cover) {
            let paint = theme.streets();
            for piece in &self.shown.streets {
                drew("streets");
                self.shapes_of(pass, pipes, place, piece, &paint, theme.paint().land);
            }
            clip(pass, place.scissor);
        }
        self.draw_photos(pass, pipes, place);
        self.draw_water(pass, pipes, place, theme);
    }

    fn draw_photos(&self, pass: &mut RenderPass<'_>, pipes: &Pipes, place: &Place) {
        pass.set_pipeline(&pipes.photo);
        for piece in &self.shown.photos {
            let Some((_, Loaded::Photo(group))) = self.loaded.get(&piece.tile.key) else { continue };
            let ([x0, y0, x1, y1], whole) = (place.rect(piece.within), place.rect(piece.tile.key.1));
            let side = whole[2] - whole[0];
            let part = [(x0 - whole[0]) / side, (y0 - whole[1]) / side, (x1 - whole[0]) / side, (y1 - whole[1]) / side];
            pass.set_bind_group(1, group, &[]);
            drew("photos");
            let view = View {
                within: [x0, y0, x1, y1].map(|v| v as f32),
                part: part.map(|v| v as f32),
                tone: [PHOTOS.color, PHOTOS.light, piece.opacity, 0.0],
                ..place.view()
            };
            self.views.tell(pass, &view);
            pass.draw(0..4, 0..1);
        }
    }

    /// Paints the sea and lakes over photos of them.
    fn draw_water(&self, pass: &mut RenderPass<'_>, pipes: &Pipes, place: &Place, theme: Theme) {
        let water = water(place.camera.zoom);
        if self.shown.photos.is_empty() || water == 0.0 {
            return;
        }
        pass.set_pipeline(&pipes.shape);
        let [r, g, b] = theme.streets().water;
        for piece in &self.shown.streets {
            let (Some(part), Some((_, Loaded::Streets { points, indices, .. }))) = (place.clip(piece.within), self.loaded.get(&piece.tile.key)) else {
                continue;
            };
            clip(pass, part);
            pass.set_vertex_buffer(0, points.slice(..));
            pass.set_index_buffer(indices.slice(..), IndexFormat::Uint32);
            self.views.tell(pass, &View { color: [r, g, b, water], ..place.over(piece.tile.key.1) });
            for (_, range) in piece.tile.streets.fills.iter().filter(|(fill, _)| *fill == Fill::Water) {
                pass.draw_indexed(range.clone(), 0, 0..1);
            }
        }
        clip(pass, place.scissor);
    }

    fn shapes_of(&self, pass: &mut RenderPass<'_>, pipes: &Pipes, place: &Place, piece: &Piece, paint: &Streets, land: [f32; 3]) {
        let (Some([x, y, w, h]), Some((_, Loaded::Streets { points, indices, segments }))) = (place.clip(piece.within), self.loaded.get(&piece.tile.key))
        else {
            return;
        };
        let over = place.over(piece.tile.key.1);
        clip(pass, [x, y, w, h]);
        pass.set_pipeline(&pipes.flat);
        self.views.tell(pass, &View { color: opaque(land), within: [x as f32, y as f32, (x + w) as f32, (y + h) as f32], ..over });
        pass.draw(0..4, 0..1);
        let zoom = place.camera.zoom;
        let streets = &piece.tile.streets;
        let mut stream = streets.lines.iter().find(|l| l.0 == Line::Stream).map(|l| l.1.clone()).zip(width(Line::Stream, zoom));
        for ((fill, range), (_, edge)) in streets.fills.iter().zip(&streets.edges) {
            let (color, rim) = match fill {
                Fill::Green => (paint.green, paint.green),
                Fill::Water => (paint.water, paint.water),
                Fill::Land => (land, land),
                Fill::Airfield => (paint.airfield, paint.airfield),
                Fill::Building if zoom < 22.6 => continue,
                Fill::Building => (paint.building, paint.building_edge),
            };
            pass.set_pipeline(&pipes.shape);
            self.views.tell(pass, &View { color: opaque(color), ..over });
            pass.set_vertex_buffer(0, points.slice(..));
            pass.set_index_buffer(indices.slice(..), IndexFormat::Uint32);
            pass.draw_indexed(range.clone(), 0, 0..1);
            // Smooths the shape's edge, which is jagged by itself.
            pass.set_pipeline(&pipes.line);
            self.views.tell(pass, &View { line: [1.0, 0.0], color: opaque(rim), ..over });
            pass.set_vertex_buffer(0, segments.slice(..));
            pass.draw(0..4, edge.clone());
            if *fill == Fill::Water {
                self.stream(pass, &over, stream.take(), place.density, paint.water);
            }
        }
        if stream.is_some() {
            pass.set_pipeline(&pipes.line);
            pass.set_vertex_buffer(0, segments.slice(..));
            self.stream(pass, &over, stream, place.density, paint.water);
        }
    }

    /// Rivers and canals too thin to have a shape. The line pipeline and its segments are already set.
    fn stream(&self, pass: &mut RenderPass<'_>, over: &View, stream: Option<(Range<u32>, (f32, f32))>, density: f32, [r, g, b]: [f32; 3]) {
        let Some((range, (width, alpha))) = stream else { return };
        self.views.tell(pass, &View { line: [width * density, 1.0], color: [r, g, b, alpha], ..*over });
        pass.draw(0..4, range);
    }

    /// Lays the picture of roads over the map.
    pub fn lay_roads(&self, pass: &mut RenderPass<'_>, format: TextureFormat, place: &Place, opacity: f32) {
        let Some(roads) = self.roads.as_ref().filter(|_| opacity > 0.0) else { return };
        let [x, y, w, h] = place.slot;
        pass.set_pipeline(&self.pipes[&format].roads);
        pass.set_bind_group(1, &roads.group, &[]);
        self.views.tell(pass, &View { within: [x, y, x + w, y + h], tone: [0.0, 0.0, opacity, 0.0], ..place.view() });
        pass.draw(0..4, 0..1);
    }

    /// How far streets have taken over from the embedded map's own lines.
    pub fn streets_opacity(&self, zoom: f64) -> f32 {
        if self.shown.streets_cover { ((zoom - STREETS_FROM) / 0.5).clamp(0.0, 1.0) as f32 } else { 0.0 }
    }

    /// How far their borders have, which the embedded map draws well enough from further out.
    pub fn borders_opacity(&self, zoom: f64) -> f32 {
        if self.shown.streets_cover { borders(zoom) } else { 0.0 }
    }
}

/// Keeps drawing within these pixels: left, top, width and height.
fn clip(pass: &mut RenderPass<'_>, [x, y, w, h]: [u32; 4]) {
    pass.set_scissor_rect(x, y, w, h);
}

/// How far water is painted over in photos. They're pieced together from many days and stop offshore, so
/// from afar the sea would be a patchwork. Close up, the photo says more.
fn water(zoom: f64) -> f32 {
    0.92 * fade(zoom, STREETS_FROM, STREETS_FROM + 0.8) - 0.57 * fade(zoom, 19.0, 22.0)
}

fn color(line: Line, paint: &Streets) -> [f32; 3] {
    match line {
        Line::Stream => paint.water,
        Line::Path | Line::Rail => paint.path,
        Line::Taxiway | Line::Runway => paint.airfield,
        Line::Service | Line::Minor => paint.minor,
        Line::Tertiary | Line::Secondary | Line::Primary => paint.major,
        Line::Ramp | Line::Motorway => paint.motorway,
        Line::County | Line::State => paint.border,
    }
}

/// Whether a line has a casing once it's wide enough, as roads do.
fn is_edged(line: Line) -> bool {
    !matches!(line, Line::Path | Line::Rail | Line::Taxiway | Line::Runway | Line::County | Line::State)
}

fn borders(zoom: f64) -> f32 {
    ((zoom - 18.0) / 0.8).clamp(0.0, 1.0) as f32
}

/// How wide a line is at a zoom, in points, and how strong. `None` before it shows.
fn width(line: Line, zoom: f64) -> Option<(f32, f32)> {
    const FADE: f64 = 0.6;
    // Each a zoom and the width there.
    let stops: &[(f64, f64)] = match line {
        Line::Stream => &[(20.0, 0.8), (23.0, 1.8), (27.0, 8.0)],
        Line::Taxiway => &[(20.5, 0.6), (23.0, 3.0), (27.0, 40.0)],
        Line::Runway => &[(18.5, 0.8), (21.0, 3.0), (23.0, 9.0), (27.0, 120.0)],
        Line::Path => &[(23.6, 0.6), (25.0, 1.1), (27.0, 2.6)],
        Line::Rail => &[(20.0, 0.5), (23.0, 0.9), (27.0, 2.4)],
        Line::Service => &[(22.8, 0.5), (24.0, 1.5), (25.0, 3.4), (27.0, 11.0)],
        Line::Minor => &[(20.8, 0.4), (22.0, 1.0), (23.0, 2.2), (25.0, 8.0), (27.0, 24.0)],
        Line::Tertiary => &[(19.2, 0.4), (21.0, 1.1), (22.0, 2.0), (23.0, 3.4), (25.0, 10.0), (27.0, 28.0)],
        Line::Secondary => &[(18.0, 0.5), (20.0, 1.0), (22.0, 2.6), (23.0, 4.2), (25.0, 12.0), (27.0, 32.0)],
        Line::Primary => &[(15.8, 0.5), (18.0, 0.9), (20.0, 1.6), (22.0, 3.4), (23.0, 5.0), (25.0, 14.0), (27.0, 36.0)],
        Line::Ramp => &[(19.4, 0.5), (21.0, 1.2), (23.0, 3.2), (25.0, 9.0), (27.0, 24.0)],
        Line::Motorway => &[(14.6, 0.9), (17.0, 1.5), (19.0, 2.2), (21.0, 3.2), (23.0, 6.0), (25.0, 16.0), (27.0, 44.0)],
        Line::County | Line::State => {
            // Faint enough that nobody takes one for a road.
            let (width, alpha) = if line == Line::State { (1.3, 0.9) } else { (0.9, 0.45) };
            return Some((width, alpha * borders(zoom))).filter(|w| w.1 > 0.0);
        }
    };
    let (first, last) = (stops[0], stops[stops.len() - 1]);
    if zoom <= first.0 {
        return None;
    }
    // Roads widen by a share of their width, as zooming does.
    let width = stops.windows(2).find(|w| zoom < w[1].0).map_or(last.1, |w| w[0].1 * (w[1].1 / w[0].1).powf((zoom - w[0].0) / (w[1].0 - w[0].0)));
    Some((width as f32, ((zoom - first.0) / FADE).min(1.0) as f32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roads_only_widen_as_the_map_comes_closer_and_the_biggest_are_widest() {
        for line in [Line::Path, Line::Rail, Line::Service, Line::Minor, Line::Tertiary, Line::Secondary, Line::Primary, Line::Motorway] {
            let widths: Vec<f32> = (110..=270).filter_map(|z| Some(width(line, z as f64 / 10.0)?.0)).collect();
            assert!(!widths.is_empty() && widths.is_sorted(), "{line:?} {widths:?}");
        }
        for zoom in [21.0, 23.0, 25.0, 26.9] {
            let of = |line| width(line, zoom).map_or(0.0, |w| w.0);
            assert!([Line::Service, Line::Minor, Line::Tertiary, Line::Secondary, Line::Primary, Line::Motorway].map(of).is_sorted(), "{zoom}");
        }
        assert_eq!(width(Line::Minor, 18.0), None, "every street in a county would be a blur");
    }

    #[test]
    fn neighbouring_tiles_share_an_edge_exactly() {
        let place = Place {
            camera: Camera { center: Point::from_lat_lon(27.95, -82.46), zoom: 23.37 },
            slot: [0.0, 0.0, 2560.0, 1640.0],
            target_size: [2560.0, 1640.0],
            encoded: 1.0,
            density: 2.0,
            scissor: [0, 0, 2560, 1640],
        };
        let id = TileId::over(place.camera.center, 16);
        let [a, b] = [id, TileId { x: id.x + 1, ..id }].map(|id| place.clip(id).unwrap());
        assert_eq!(a[0] + a[2], b[0]);
        let finer = TileId { z: 17, x: id.x * 2 + 2, y: id.y * 2 };
        assert_eq!(place.clip(finer).unwrap()[0], b[0], "and with a finer one");
        assert_eq!(place.clip(TileId { x: id.x + 90, ..id }), None);
    }
}
