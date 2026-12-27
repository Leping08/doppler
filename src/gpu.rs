//! Draws the map at its slot in Rune's scene: the ground, the radar sweep, roads, borders and warnings.

mod cells;
mod clouds;
mod fires;
mod forecast;
mod ground;
mod hurricanes;
mod others;
mod sun;
mod views;

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable, cast_slice};
use rune::compose::{Compositor, DeviceKey, Frame};
use rune_gpu::util::DeviceExt;
use rune_gpu::{
    BindGroup, BindGroupDescriptor, BindGroupEntry, BindGroupLayout, BindGroupLayoutDescriptor, BindGroupLayoutEntry, BindingResource,
    BindingType, BlendState, Buffer, BufferBindingType, BufferUsages, ColorTargetState, ColorWrites, Device, Extent3d, FragmentState, IndexFormat,
    PipelineLayoutDescriptor, PrimitiveState, PrimitiveTopology, Queue, RenderPass, RenderPipeline, RenderPipelineDescriptor, ShaderModule,
    ShaderModuleDescriptor, ShaderSource, ShaderStages, TexelCopyBufferLayout, TexelCopyTextureInfo, TextureDescriptor, TextureDimension, TextureFormat, TextureSampleType, TextureUsages,
    TextureView, TextureViewDimension, VertexAttribute, VertexBufferLayout, VertexFormat, VertexState, VertexStepMode,
};

use crate::{State, platform};
use crate::alerts::{Kind, Warning};
use crate::compare::Side;
use crate::geo::{Camera, EARTH_M, ORIGIN, Point, RANGE_M, SITES, destination, distance_bearing};
use crate::mosaic::{self, Grid, Mosaic, SHEET_TILES, TILE};
use crate::palette::{Moment, Product};
use crate::rainfall;
use crate::rotation::REACH_M;
use crate::satellite::Shown;
use crate::section::STEEPEST;
use crate::sweep::Sweep;
use crate::theme::Theme;
use crate::track::{Track, middle};
use views::Views;

/// The effect slot the map paints, or its left half, and the one for its right half.
pub const MAP: u32 = 1;
pub const MAP_RIGHT: u32 = 2;

static BASEMAP: &[u8] = include_bytes!("../assets/basemap.bin");
const SEGMENT: u64 = 16;
/// Pixels per point on the displays the national picture's detail is chosen for.
const DENSITY: f64 = 2.0;

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
struct View {
    center: [f32; 2],
    scale: f32,
    encoded: f32,
    slot: [f32; 4],
    target_size: [f32; 2],
    a: [f32; 2],
    b: [f32; 4],
    c: [f32; 4],
    d: [f32; 4],
    e: [f32; 4],
    ink: [f32; 4],
}

/// How one kind of line is drawn. Widths are in points.
struct Stroke {
    width: f32,
    color: [f32; 4],
    round: bool,
}

fn line(width: f32, [r, g, b]: [f32; 3], alpha: f32) -> Stroke {
    Stroke { width, color: [r, g, b, alpha], round: false }
}

fn opaque([r, g, b]: [f32; 3]) -> [f32; 4] {
    [r, g, b, 1.0]
}

/// The basemap's layers, in file order.
#[derive(Clone, Copy, PartialEq)]
enum Layer {
    Coast,
    County,
    State,
    Road,
}

/// A run of one layer's segments that lie in one grid cell.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Cell {
    min: [f32; 2],
    max: [f32; 2],
    layer: u32,
    start: u32,
    count: u32,
}

struct Pipelines {
    fill: RenderPipeline,
    line: RenderPipeline,
    radar: RenderPipeline,
    national: RenderPipeline,
    rainfall: RenderPipeline,
    sun: RenderPipeline,
}

struct SweepTexture {
    sweep: Arc<Sweep>,
    group: BindGroup,
}

struct GridTexture {
    grid: Arc<Grid>,
    group: BindGroup,
}

struct Shapes {
    of: Arc<Vec<Warning>>,
    vertices: Buffer,
    segments: Buffer,
    /// Each warning's fill vertices and outline segments.
    ranges: Vec<(Range<u32>, Range<u32>)>,
}

struct Engine {
    module: ShaderModule,
    views: Rc<Views>,
    radar_layout: BindGroupLayout,
    pipelines: HashMap<TextureFormat, Pipelines>,
    land: Buffer,
    land_indices: Buffer,
    land_count: u32,
    segments: Buffer,
    cells: Vec<Cell>,
    sites: Buffer,
    /// Sweeps already uploaded, so a loop uploads each of its frames once.
    sweeps: Vec<SweepTexture>,
    grids: Vec<GridTexture>,
    clouds: clouds::Clouds,
    forecasts: forecast::Forecasts,
    /// The rainfall on show, and the one before it.
    totals: Vec<GridTexture>,
    shapes: Option<Shapes>,
    ruler: Option<Ruler>,
    tracks: Option<cells::Tracks>,
    fires: Option<fires::Fires>,
    hurricanes: Option<hurricanes::Hurricanes>,
    others: Option<others::Others>,
    path: Option<Path>,
    couplet: Option<Couplet>,
    ground: ground::Ground,
}

/// Makes what draws something. Windows compiles shaders as they're first used, which can take a slow PC a while, so
/// its log says how long.
fn timed<T>(what: &str, make: impl FnOnce() -> T) -> T {
    let start = std::time::Instant::now();
    let made = make();
    platform::note(&format!("Got ready to draw {what} in {} ms", start.elapsed().as_millis()));
    made
}

/// Tells the map check what is on the map, since a picture that's missing is no error to the driver.
fn drew(_what: &'static str) {
    #[cfg(feature = "check")]
    crate::check::drew(_what);
}

impl Engine {
    fn new(device: &Device) -> Self {
        rune::gpu::register_wgsl_compiler();
        let module = device.create_shader_module(ShaderModuleDescriptor { label: Some("map"), source: ShaderSource::Wgsl(include_str!("map.wgsl").into()) });
        let texture = |binding, sample_type| BindGroupLayoutEntry {
            binding,
            visibility: ShaderStages::FRAGMENT,
            ty: BindingType::Texture { sample_type, view_dimension: TextureViewDimension::D2, multisampled: false },
            count: None,
        };
        let radar_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("radar"),
            entries: &[
                texture(0, TextureSampleType::Uint),
                texture(1, TextureSampleType::Float { filterable: false }),
                texture(2, TextureSampleType::Sint),
            ],
        });
        let (header, rest) = BASEMAP.split_at(16);
        let count = |i: usize| u32::from_le_bytes(header[i * 4..][..4].try_into().expect("four bytes")) as usize;
        let (vertices, rest) = rest.split_at(count(0) * 8);
        let (indices, rest) = rest.split_at(count(1) * 4);
        let (cells, segments) = rest.split_at(count(2) * size_of::<Cell>());
        let sites: Vec<[f32; 4]> = SITES.iter().map(|s| s.at.local()).map(|[x, y]| [x, y, x, y]).collect();
        let views = Views::new(device);
        Self {
            module,
            radar_layout,
            pipelines: HashMap::new(),
            land: buffer(device, vertices, BufferUsages::VERTEX),
            land_indices: buffer(device, indices, BufferUsages::INDEX),
            land_count: count(1) as u32,
            segments: buffer(device, segments, BufferUsages::VERTEX),
            cells: bytemuck::pod_collect_to_vec(cells),
            sites: buffer(device, cast_slice(&sites), BufferUsages::VERTEX),
            sweeps: Vec::new(),
            grids: Vec::new(),
            clouds: clouds::Clouds::new(device, &views),
            forecasts: forecast::Forecasts::new(device, &views),
            totals: Vec::new(),
            shapes: None,
            ruler: None,
            tracks: None,
            fires: None,
            hurricanes: None,
            others: None,
            path: None,
            couplet: None,
            ground: ground::Ground::new(device, &views),
            views,
        }
    }

    fn prepare(&mut self, device: &Device, queue: &Queue, sweeps: [Option<&Arc<Sweep>>; 2], grid: Option<&Arc<Grid>>, rain: Option<&Arc<Grid>>, warnings: &Arc<Vec<Warning>>) {
        // One nothing else holds has been replaced, or has left the loop.
        self.sweeps.retain(|s| Arc::strong_count(&s.sweep) > 1);
        for sweep in sweeps.into_iter().flatten() {
            // Both velocities come from one sweep.
            if self.sweeps.iter().any(|s| Arc::ptr_eq(&s.sweep, sweep)) {
                continue;
            }
            let f = sweep.format;
            let folds = if sweep.folds.is_empty() { (1, [0].as_slice()) } else { (f.gates, sweep.folds.as_slice()) };
            let group = self.upload(device, queue, &Product::table_of(sweep.moment), (f.gates, &sweep.codes), (folds.0, TextureFormat::R8Sint, cast_slice(folds.1)));
            self.sweeps.push(SweepTexture { sweep: sweep.clone(), group });
        }
        self.grids.retain(|g| Arc::strong_count(&g.grid) > 1);
        if let Some(grid) = grid.filter(|grid| self.grids.iter().all(|g| !Arc::ptr_eq(&g.grid, grid))) {
            let group = self.upload_grid(device, queue, &Product::table_of(Moment::Reflectivity), grid);
            self.grids.push(GridTexture { grid: grid.clone(), group });
        }
        self.totals.retain(|g| Arc::strong_count(&g.grid) > 1);
        if let Some(grid) = rain.filter(|grid| self.totals.iter().all(|g| !Arc::ptr_eq(&g.grid, grid))) {
            let group = self.upload_grid(device, queue, &rainfall::table(), grid);
            self.totals.push(GridTexture { grid: grid.clone(), group });
        }
        if self.shapes.as_ref().is_none_or(|s| !Arc::ptr_eq(&s.of, warnings)) {
            self.shapes = Some(Shapes::new(device, warnings));
        }
    }

    fn upload_grid(&self, device: &Device, queue: &Queue, colors: &[[u8; 4]; 256], grid: &Grid) -> BindGroup {
        self.upload(device, queue, colors, (SHEET_TILES * TILE, &grid.sheet), (grid.cols.div_ceil(TILE), TextureFormat::R16Sint, cast_slice(&grid.index)))
    }

    /// Bins and what the shader needs to colour them: codes, and their folds or a grid's index, each with its width.
    fn upload(&self, device: &Device, queue: &Queue, colors: &[[u8; 4]; 256], codes: (usize, &[u8]), folds: (usize, TextureFormat, &[u8])) -> BindGroup {
        let texture = |label, format: TextureFormat, width: usize, bytes: &[u8]| -> TextureView {
            let row = width * match format {
                TextureFormat::Rgba8Unorm => 4,
                TextureFormat::R16Sint => 2,
                _ => 1,
            };
            let height = bytes.len() / row;
            let size = Extent3d { width: width as u32, height: height as u32, depth_or_array_layers: 1 };
            let descriptor = TextureDescriptor {
                label: Some(label),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D2,
                format,
                usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
                view_formats: &[],
            };
            let texture = device.create_texture(&descriptor);
            let layout = TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row as u32), rows_per_image: None };
            queue.write_texture(texture.as_image_copy(), bytes, layout, size);
            texture.create_view(&Default::default())
        };
        let codes = texture("codes", TextureFormat::R8Uint, codes.0, codes.1);
        let colors = texture("colors", TextureFormat::Rgba8Unorm, 256, cast_slice(colors));
        let folds = texture("folds", folds.1, folds.0, folds.2);
        device.create_bind_group(&BindGroupDescriptor {
            label: Some("radar"),
            layout: &self.radar_layout,
            entries: &[
                BindGroupEntry { binding: 0, resource: BindingResource::TextureView(&codes) },
                BindGroupEntry { binding: 1, resource: BindingResource::TextureView(&colors) },
                BindGroupEntry { binding: 2, resource: BindingResource::TextureView(&folds) },
            ],
        })
    }

    fn pipelines(&mut self, device: &Device, format: TextureFormat) {
        if self.pipelines.contains_key(&format) {
            return;
        }
        let build = |name: &str, groups: &[Option<&BindGroupLayout>], topology, buffers: &[Option<VertexBufferLayout<'_>>]| {
            let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
                label: Some(name),
                bind_group_layouts: groups,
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
        let point = [VertexAttribute { format: VertexFormat::Float32x2, offset: 0, shader_location: 0 }];
        let segment = [VertexAttribute { format: VertexFormat::Float32x4, offset: 0, shader_location: 0 }];
        let points = VertexBufferLayout { array_stride: 8, step_mode: VertexStepMode::Vertex, attributes: &point };
        let segments = VertexBufferLayout { array_stride: SEGMENT, step_mode: VertexStepMode::Instance, attributes: &segment };
        let plain = [Some(&self.views.layout)];
        let pictured = [Some(&self.views.layout), Some(&self.radar_layout)];
        let pipelines = timed("the map", || Pipelines {
            fill: build("fill", &plain, PrimitiveTopology::TriangleList, &[Some(points)]),
            line: build("line", &plain, PrimitiveTopology::TriangleStrip, &[Some(segments)]),
            radar: build("radar", &pictured, PrimitiveTopology::TriangleStrip, &[]),
            national: build("national", &pictured, PrimitiveTopology::TriangleStrip, &[]),
            rainfall: build("rainfall", &pictured, PrimitiveTopology::TriangleStrip, &[]),
            sun: build("sun", &plain, PrimitiveTopology::TriangleStrip, &[]),
        });
        self.pipelines.insert(format, pipelines);
    }

    fn draw(&self, pass: &mut RenderPass<'_>, format: TextureFormat, scene: &Scene<'_>, base: View) {
        let pipelines = &self.pipelines[&format];
        let pen = Pen { pipelines, views: &self.views, base, density: scene.density };
        let zoom = scene.camera.zoom;
        let paint = scene.theme.paint();
        let (ink, halo) = (paint.ink, paint.halo);

        pass.set_pipeline(&pipelines.fill);
        self.views.tell(pass, &View { b: opaque(paint.land), ..base });
        pass.set_vertex_buffer(0, self.land.slice(..));
        pass.set_index_buffer(self.land_indices.slice(..), IndexFormat::Uint32);
        pass.draw_indexed(0..self.land_count, 0, 0..1);

        let (place, lines) = (&scene.place, scene.theme.streets());
        let (streets, borders) = (self.ground.streets_opacity(zoom), self.ground.borders_opacity(zoom));
        self.ground.draw_ground(pass, format, place, scene.theme);
        // Close up, a photo shows the road itself.
        let laid = if scene.theme.has_photos() { streets * (1.0 - 0.5 * ((zoom - 22.5) / 2.0).clamp(0.0, 1.0) as f32) } else { streets };
        self.ground.lay_roads(pass, format, place, lines.under * laid);

        self.clouds.draw(pass, format, scene, &base);
        // Under every echo, so that none changes colour.
        if let Some(sun) = scene.sun {
            sun::draw(pass, &pipelines.sun, &self.views, sun, scene, base);
        }
        // Only an outline over a forecast, which may cover some of it.
        if let Some(hurricanes) = self.hurricanes.as_ref().filter(|_| !scene.ahead) {
            hurricanes.draw_cones(pass, &pen, ink);
        }
        if let Some(fires) = &self.fires {
            fires.draw_ground(pass, &pen, &paint);
        }
        if let Some(others) = self.others.as_ref().filter(|_| !scene.ahead) {
            others.draw_ground(pass, &pen, scene);
        }
        if let Some(texture) = scene.grid.and_then(|grid| self.grids.iter().find(|g| Arc::ptr_eq(&g.grid, grid))) {
            self.national(pass, texture, pipelines, scene, base);
        }
        if let Some(texture) = scene.sweep.filter(|_| scene.opacity > 0.0).and_then(|sweep| self.sweeps.iter().find(|s| Arc::ptr_eq(&s.sweep, sweep))) {
            self.radar(pass, texture, pipelines, scene, base);
        }
        if let Some(texture) = scene.rain.and_then(|grid| self.totals.iter().find(|g| Arc::ptr_eq(&g.grid, grid))) {
            self.rainfall(pass, texture, pipelines, scene, base);
        }
        self.forecasts.draw(pass, format, scene, &base);
        self.ground.lay_roads(pass, format, place, lines.over * laid);

        let half = [base.slot[2] / base.scale / 2.0, base.slot[3] / base.scale / 2.0];
        let visible: Vec<&Cell> = self
            .cells
            .iter()
            .filter(|c| (0..2).all(|i| c.max[i] >= base.center[i] - half[i] && c.min[i] <= base.center[i] + half[i]))
            .collect();
        let mut layer = |layer: Layer, mut stroke: Stroke| {
            // Streets come with finer roads and shores of their own, and borders once they're close.
            stroke.color[3] *= 1.0 - if matches!(layer, Layer::Road | Layer::Coast) { streets } else { borders };
            if stroke.color[3] <= 0.0 {
                return;
            }
            pen.pick(pass, &stroke);
            pass.set_vertex_buffer(0, self.segments.slice(..));
            for cell in visible.iter().filter(|c| c.layer == layer as u32) {
                pass.draw(0..4, cell.start..cell.start + cell.count);
            }
        };
        let fade = |from: f64, to: f64| ((zoom - from) / (to - from)).clamp(0.0, 1.0) as f32;
        let (counties, roads) = (fade(14.2, 15.4), fade(13.4, 14.8));
        if counties > 0.0 {
            // Up close, echoes often cover the whole view: the lines need to hold up over them.
            let close = fade(16.0, 17.5);
            layer(Layer::County, line(2.4, halo, 0.3 * close));
            layer(Layer::County, line(1.0, ink, (0.11 + 0.2 * close) * counties));
        }
        if roads > 0.0 {
            layer(Layer::Road, line(2.6, halo, 0.3 * roads));
            layer(Layer::Road, line(1.1, paint.road, 0.42 * roads));
        }
        // A forecast fills the map with light colours and dark ones, so its lines need more of both.
        let (coast, border) = if scene.ahead { ([0.34, 0.36], [0.5, 0.6]) } else { ([0.0, 0.2], [0.32, 0.42]) };
        layer(Layer::Coast, line(2.6, halo, coast[0]));
        layer(Layer::Coast, line(1.0, ink, coast[1]));
        layer(Layer::State, line(3.0, halo, border[0]));
        layer(Layer::State, line(1.1, ink, border[1]));

        if let Some(others) = &self.others {
            others.draw_edges(pass, &pen, scene, halo);
        }
        // The urgent warnings go over them: those are for the next minutes, not days.
        if let Some(hurricanes) = &self.hurricanes {
            hurricanes.draw(pass, &pen, &paint, scene.hurricane);
        }
        if let Some(fires) = &self.fires {
            fires.draw_marks(pass, &pen, &paint, scene.fires, scene.fire);
        }
        if let Some(shapes) = &self.shapes {
            shapes.draw(pass, &pen, scene);
        }
        // Over the warnings' shapes and under the selected storm's path.
        if let Some(tracks) = &self.tracks {
            tracks.draw(pass, &pen, &paint, &self.sites);
        }
        if let Some(path) = &self.path {
            path.draw(pass, &pen, ink, halo, &self.sites);
        }

        pass.set_vertex_buffer(0, self.sites.slice(..));
        let current = SITES.iter().position(|s| std::ptr::eq(s, scene.site)).unwrap_or(0) as u32;
        let hovered = scene.hovered_site.and_then(|h| SITES.iter().position(|s| std::ptr::eq(s, h))).map(|i| i as u32);
        let mut dots = |width, color, range: Range<u32>| {
            pen.pick(pass, &Stroke { width, color, round: true });
            pass.draw(0..4, range);
        };
        // The airports' come last. They'd crowd the whole country. A forecast isn't any radar's, and in the satellite's
        // view there's none to choose between.
        let dotted = scene.radar && !scene.ahead;
        let count = if !dotted { 0 } else { SITES.partition_point(|s| !s.is_airport()) as u32 };
        if !scene.national && dotted {
            let airports = count..SITES.len() as u32;
            dots(5.5, line(0.0, halo, 0.8).color, airports.clone());
            dots(3.0, line(0.0, paint.site, 0.9).color, airports);
        }
        dots(6.5, line(0.0, halo, 0.8).color, 0..count);
        dots(4.0, line(0.0, paint.site, 0.9).color, 0..count);
        if let Some(i) = hovered {
            dots(9.0, opaque(paint.current_site), i..i + 1);
        }
        if !scene.national && dotted {
            dots(12.0, line(0.0, halo, 0.85).color, current..current + 1);
            dots(8.0, opaque(paint.current_site), current..current + 1);
        }
        if let Some([x, y]) = scene.here.map(Point::local) {
            let anchor = SITES[0].at.local();
            pen.dot(pass, [x, y], anchor, 19.0, [0.25, 0.56, 1.0, 0.25]);
            pen.dot(pass, [x, y], anchor, 13.0, [1.0, 1.0, 1.0, 1.0]);
            pen.dot(pass, [x, y], anchor, 9.0, [0.16, 0.5, 1.0, 1.0]);
        }
        if let Some(ruler) = &self.ruler {
            ruler.draw(pass, &pen, paint.measure, halo, &self.sites);
        }
        if let Some(couplet) = &self.couplet {
            couplet.draw(pass, &pen, paint.rotation, halo, &self.sites);
        }
    }

    fn national(&self, pass: &mut RenderPass<'_>, texture: &GridTexture, pipelines: &Pipelines, scene: &Scene<'_>, base: View) {
        let grid = &texture.grid;
        let (lo, hi) = Product::Reflectivity.table_range();
        let steps = 255.0 / (hi - lo);
        let per_code = steps / mosaic::SCALE;
        let view = View {
            a: [scene.grid_opacity, if scene.smooth { ANY_STEP } else { 0.0 }],
            e: [per_code, -mosaic::OFFSET * per_code - lo * steps, 0.0, 0.0],
            ..over_grid(grid, base)
        };
        pass.set_pipeline(&pipelines.national);
        drew("the country's rain");
        pass.set_bind_group(1, &texture.group, &[]);
        self.views.tell(pass, &view);
        pass.draw(0..4, 0..1);
    }

    fn rainfall(&self, pass: &mut RenderPass<'_>, texture: &GridTexture, pipelines: &Pipelines, scene: &Scene<'_>, base: View) {
        const STRIPES: f64 = 9.0;
        let view = over_grid(&texture.grid, base);
        let (apart, center) = (STRIPES * scene.density as f64, scene.camera.center);
        // The stripes stay with the ground as the map moves.
        let along = ((center.x + center.y) * base.scale as f64).rem_euclid(apart);
        let view = View {
            a: [1.0, if scene.smooth { ANY_STEP } else { 0.0 }],
            d: [view.d[0], apart as f32, along as f32, 0.0],
            e: [1.0, 0.0, 0.0, 0.0],
            ink: opaque(scene.theme.paint().ink),
            ..view
        };
        pass.set_pipeline(&pipelines.rainfall);
        drew("rainfall");
        pass.set_bind_group(1, &texture.group, &[]);
        self.views.tell(pass, &view);
        pass.draw(0..4, 0..1);
    }

    fn radar(&self, pass: &mut RenderPass<'_>, texture: &SweepTexture, pipelines: &Pipelines, scene: &Scene<'_>, base: View) {
        let (sweep, site, camera) = (&texture.sweep, scene.site, scene.camera);
        let lat = site.at.lat().to_radians();
        let f = sweep.format;
        let (lo, hi) = scene.product.table_range();
        // From the radar's units to steps along the colour table.
        let steps = scene.product.per_unit() * 255.0 / (hi - lo);
        let per_code = steps / f.scale;
        let [east, north] = scene.motion.map(|v| v * steps);
        let view = View {
            center: [(camera.center.x - site.at.x) as f32, (camera.center.y - site.at.y) as f32],
            a: [scene.opacity, if scene.smooth { widest_step(sweep) } else { 0.0 }],
            b: [lat.sin() as f32, lat.cos() as f32, lat.tan().asinh().exp() as f32, sweep.elevation_deg.to_radians()],
            c: [f.rows as f32, f.gates as f32, f.first_gate_m, f.gate_m],
            d: [(1.0 / (base.scale as f64 * camera.center.per_metre())) as f32, RANGE_M as f32, if scene.unfold || !sweep.wraps() { f.interval } else { 0.0 }, sweep.moment.range_folds() as u32 as f32],
            e: [per_code, -f.offset * per_code - lo * 255.0 / (hi - lo), east, north],
            ink: opaque(scene.theme.paint().ink),
            ..base
        };
        pass.set_pipeline(&pipelines.radar);
        drew("radar");
        pass.set_bind_group(1, &texture.group, &[]);
        self.views.tell(pass, &view);
        pass.draw(0..4, 0..1);
    }
}

/// More codes than there are.
const ANY_STEP: f32 = 1e6;

/// The most codes an inbound and an outbound bin beside each other may differ by and still be blended when smoothing.
/// Only velocities have edges to keep: couplets, and wraps.
fn widest_step(sweep: &Sweep) -> f32 {
    let f = &sweep.format;
    let step = STEEPEST * f.scale;
    match sweep.moment {
        // Either side of the radar's limit they're nearly alike, but read a whole interval apart as measured.
        Moment::Velocity if sweep.wraps() => step.min(f.interval / 4.0),
        Moment::Velocity => step,
        _ => ANY_STEP,
    }
}

/// What the shader needs to find a latitude-longitude grid's cells.
fn over_grid(grid: &Grid, base: View) -> View {
    View {
        b: [ORIGIN.lon() as f32, ORIGIN.lat() as f32, mosaic::WEST as f32, mosaic::NORTH as f32],
        c: [grid.rows as f32, grid.cols as f32, grid.cell_deg as f32, 0.0],
        d: [(1.0 / pixels_per_cell(base.scale, grid)) as f32, 0.0, 0.0, 0.0],
        ..base
    }
}

fn pixels_per_cell(scale: f32, grid: &Grid) -> f64 {
    scale as f64 * grid.cell_deg / 360.0
}

/// The detail of a picture this scale can show: all of it, until even cells twice as wide are less than a pixel.
fn detail(mosaic: &Mosaic, scale: f32) -> &Arc<Grid> {
    if pixels_per_cell(scale, &mosaic.half) < 1.0 { &mosaic.half } else { &mosaic.full }
}

/// Sets up strokes for the line pipeline.
struct Pen<'a> {
    pipelines: &'a Pipelines,
    views: &'a Views,
    base: View,
    density: f32,
}

impl Pen<'_> {
    fn pick(&self, pass: &mut RenderPass<'_>, stroke: &Stroke) {
        pass.set_pipeline(&self.pipelines.line);
        let view = View { a: [stroke.width * self.density, stroke.round as u32 as f32], b: stroke.color, ..self.base };
        self.views.tell(pass, &view);
    }

    /// Sets up a flame this wide and tall for each instance, whose ends are in one place.
    fn flame(&self, pass: &mut RenderPass<'_>, width: f32, color: [f32; 4]) {
        pass.set_pipeline(&self.pipelines.line);
        self.views.tell(pass, &View { a: [width * self.density, 2.0], b: color, ..self.base });
    }

    /// A dot at `at`, drawn by shifting the camera so that `anchor`, the first instance in the
    /// bound buffer, lands there.
    fn dot(&self, pass: &mut RenderPass<'_>, at: [f32; 2], anchor: [f32; 2], width: f32, color: [f32; 4]) {
        // What the shift comes to goes in the small part of the centre, which keeps it exact close up.
        let [x, y, z, w] = self.base.e;
        let small = [self.base.center[0] - at[0] + x, self.base.center[1] - at[1] + y, z, w];
        Pen { pipelines: self.pipelines, views: self.views, base: View { center: anchor, e: small, ..self.base }, density: self.density }.pick(pass, &Stroke { width, color, round: true });
        pass.draw(0..4, 0..1);
    }

    fn fill(&self, pass: &mut RenderPass<'_>, color: [f32; 4]) {
        pass.set_pipeline(&self.pipelines.fill);
        self.views.tell(pass, &View { b: color, ..self.base });
    }
}

impl Shapes {
    fn new(device: &Device, warnings: &Arc<Vec<Warning>>) -> Self {
        let (mut vertices, mut segments, mut ranges) = (Vec::<[f32; 2]>::new(), Vec::<[f32; 4]>::new(), Vec::new());
        for warning in warnings.iter() {
            let (v, s) = (vertices.len() as u32, segments.len() as u32);
            // The others are drawn on their own, so nothing is drawn for them here.
            for ring in warning.rings.iter().filter(|_| !warning.kind.is_other()) {
                let points: Vec<[f32; 2]> = ring.iter().map(|p| p.local()).collect();
                let flat: Vec<f64> = ring.iter().flat_map(|p| [p.x - ORIGIN.x, p.y - ORIGIN.y]).collect();
                vertices.extend(earcutr::earcut(&flat, &[], 2).unwrap_or_default().into_iter().map(|i| points[i]));
                segments.extend(points.iter().zip(points.iter().cycle().skip(1)).map(|(a, b)| [a[0], a[1], b[0], b[1]]));
            }
            ranges.push((v..vertices.len() as u32, s..segments.len() as u32));
        }
        Self {
            of: warnings.clone(),
            vertices: buffer(device, cast_slice(&vertices), BufferUsages::VERTEX),
            segments: buffer(device, cast_slice(&segments), BufferUsages::VERTEX),
            ranges,
        }
    }

    /// Least urgent first, so a tornado warning is never under a thunderstorm's; the selected one on top. Over a forecast
    /// they're only outlines, since they say what's in effect now rather than then.
    fn draw(&self, pass: &mut RenderPass<'_>, pen: &Pen<'_>, scene: &Scene<'_>) {
        if self.ranges.iter().any(|(_, outline)| !outline.is_empty()) {
            drew("warnings");
        }
        let (selected, ahead) = (scene.selected, scene.ahead);
        let (rest, top): (Vec<_>, Vec<_>) = self.of.iter().zip(&self.ranges).rev().partition(|(w, _)| Some(w.key.as_str()) != selected);
        for (chosen, (warning, (fill, outline))) in rest.into_iter().map(|w| (false, w)).chain(top.into_iter().map(|w| (true, w))) {
            if outline.is_empty() {
                continue;
            }
            let [r, g, b] = scene.theme.warning(warning.kind).map(|c| c as f32 / 255.0);
            if !ahead {
                pen.fill(pass, [r, g, b, if chosen { 0.16 } else { 0.05 }]);
                pass.set_vertex_buffer(0, self.vertices.slice(..));
                pass.draw(fill.clone(), 0..1);
            }
            pass.set_vertex_buffer(0, self.segments.slice(..));
            let (width, solid) = (if chosen { 3.0 } else { 1.8 }, if ahead && !chosen { 0.75 } else { 1.0 });
            pen.pick(pass, &Stroke { width: width + 2.4, color: [0.02, 0.03, 0.05, solid], round: true });
            pass.draw(0..4, outline.clone());
            pen.pick(pass, &Stroke { width, color: [r, g, b, solid], round: true });
            pass.draw(0..4, outline.clone());
        }
    }
}

/// The measurement: a dashed line between its points, and everywhere as far from the first.
struct Ruler {
    ends: [[f32; 2]; 2],
    disc: Buffer,
    lines: Buffer,
    /// Segments in the circle, then in the line.
    circle: u32,
    dashes: u32,
}

impl Ruler {
    /// `scale` is in points per Mercator unit.
    fn new(device: &Device, from: Point, to: Point, scale: f64) -> Self {
        const STEPS: usize = 720;
        const PERIOD: f64 = 9.0;
        const DASH: f64 = 0.55;
        const MOST_DASHES: f64 = 2000.0;
        let (metres, bearing) = distance_bearing(from, to);
        let center = from.local();
        // One that comes near the pole would stretch without end on this projection.
        let fits = metres / EARTH_M < 0.8 * (90.0 - from.lat().abs()).to_radians();
        let turns = (0..=STEPS).filter(|_| fits && metres > 0.0).map(|i| bearing + i as f64 * 360.0 / STEPS as f64);
        let rim: Vec<[f32; 2]> = turns.map(|turn| destination(from, metres, turn).local()).collect();
        let disc: Vec<[[f32; 2]; 3]> = rim.windows(2).map(|w| [center, w[0], w[1]]).collect();
        let join = |a: [f32; 2], b: [f32; 2]| [a[0], a[1], b[0], b[1]];
        let mut lines: Vec<[f32; 4]> = rim.windows(2).map(|w| join(w[0], w[1])).collect();
        let circle = lines.len() as u32;
        let dashes = ((to.x - from.x).hypot(to.y - from.y) * scale / PERIOD).clamp(1.0, MOST_DASHES);
        let along = |dash: f64| destination(from, metres * (dash / dashes).min(1.0), bearing).local();
        lines.extend((0..dashes.ceil() as usize).map(|i| join(along(i as f64), along(i as f64 + DASH))));
        Self {
            ends: [center, to.local()],
            disc: buffer(device, cast_slice(&disc), BufferUsages::VERTEX),
            dashes: lines.len() as u32 - circle,
            lines: buffer(device, cast_slice(&lines), BufferUsages::VERTEX),
            circle,
        }
    }

    fn draw(&self, pass: &mut RenderPass<'_>, pen: &Pen<'_>, color: [f32; 3], halo: [f32; 3], sites: &Buffer) {
        let [r, g, b] = color;
        pen.fill(pass, [r, g, b, 0.08]);
        pass.set_vertex_buffer(0, self.disc.slice(..));
        pass.draw(0..self.circle * 3, 0..1);
        pass.set_vertex_buffer(0, self.lines.slice(..));
        for range in [0..self.circle, self.circle..self.circle + self.dashes] {
            for (width, color) in [(4.0, halo), (1.8, color)] {
                pen.pick(pass, &Stroke { width, color: opaque(color), round: true });
                pass.draw(0..4, range.clone());
            }
        }
        pass.set_vertex_buffer(0, sites.slice(..));
        let anchor = SITES[0].at.local();
        for end in self.ends {
            pen.dot(pass, end, anchor, 15.0, opaque(halo));
            pen.dot(pass, end, anchor, 11.0, opaque(color));
        }
    }
}

/// The selected warning's storm: where it was seen, and a solid line to where it will be when the
/// warning ends, crossed every quarter of an hour. A line of storms is crossed by its own shape.
struct Path {
    /// Where a single storm was seen; a line's shape shows that by itself.
    seen: Option<[f32; 2]>,
    lines: Buffer,
    /// Segments in the crossings, then in the line as seen and the path.
    marks: u32,
    path: u32,
}

impl Path {
    /// `scale` is in points per Mercator unit.
    fn new(device: &Device, track: &Track, expires: jiff::Timestamp, scale: f64) -> Self {
        const TICK: f64 = 7.0;
        const HEAD: f64 = 10.0;
        let [dx, dy] = track.direction();
        // So many points ahead of `p`, and to the right of its way.
        let beside = |p: Point, ahead: f64, right: f64| Point { x: p.x + (dx * ahead - dy * right) / scale, y: p.y + (dy * ahead + dx * right) / scale };
        let join = |a: Point, b: Point| [a.local()[0], a.local()[1], b.local()[0], b.local()[1]];
        let shape = |points: &[Point]| points.windows(2).map(|w| join(w[0], w[1])).collect::<Vec<_>>();
        let single = track.points.len() == 1;
        let mut lines: Vec<[f32; 4]> = Vec::new();
        for time in track.marks(expires, scale) {
            let points = track.at(time);
            lines.extend(if single { vec![join(beside(points[0], 0.0, -TICK), beside(points[0], 0.0, TICK))] } else { shape(&points) });
        }
        let marks = lines.len() as u32;
        lines.extend(shape(&track.points));
        let (from, to) = (middle(&track.points), middle(&track.at(expires)));
        if !track.is_still(expires) {
            lines.extend([join(from, to), join(beside(to, -HEAD, -TICK), to), join(beside(to, -HEAD, TICK), to)]);
        }
        Self { seen: single.then(|| from.local()), marks, path: lines.len() as u32 - marks, lines: buffer(device, cast_slice(&lines), BufferUsages::VERTEX) }
    }

    fn draw(&self, pass: &mut RenderPass<'_>, pen: &Pen<'_>, color: [f32; 3], halo: [f32; 3], sites: &Buffer) {
        pass.set_vertex_buffer(0, self.lines.slice(..));
        let (marks, path) = (0..self.marks, self.marks..self.marks + self.path);
        // Every halo goes under every line, so none cuts across another.
        for (range, width, color) in [(marks.clone(), 4.2, halo), (path.clone(), 6.0, halo), (marks, 1.8, color), (path, 3.0, color)] {
            pen.pick(pass, &Stroke { width, color: opaque(color), round: true });
            pass.draw(0..4, range);
        }
        if let Some(seen) = self.seen {
            pass.set_vertex_buffer(0, sites.slice(..));
            let anchor = SITES[0].at.local();
            for (width, color) in [(18.0, halo), (15.0, color), (9.0, halo)] {
                pen.dot(pass, seen, anchor, width, opaque(color));
            }
        }
    }
}

/// What the rotation meter found: a solid line between two ringed gates, in a circle around the
/// ground it looked at.
struct Couplet {
    /// Inbound, then outbound.
    peaks: Option<[[f32; 2]; 2]>,
    /// The circle's segments, then the line's.
    lines: Buffer,
    circle: u32,
}

impl Couplet {
    fn new(device: &Device, at: Point, peaks: Option<[Point; 2]>) -> Self {
        const STEPS: u32 = 96;
        let rim = |i: u32| destination(at, REACH_M, i as f64 * 360.0 / STEPS as f64).local();
        let peaks = peaks.map(|p| p.map(Point::local));
        let ends = (0..STEPS).map(|i| [rim(i), rim(i + 1)]).chain(peaks);
        let lines: Vec<[f32; 4]> = ends.map(|[a, b]| [a[0], a[1], b[0], b[1]]).collect();
        Self { peaks, lines: buffer(device, cast_slice(&lines), BufferUsages::VERTEX), circle: STEPS }
    }

    fn draw(&self, pass: &mut RenderPass<'_>, pen: &Pen<'_>, color: [f32; 3], halo: [f32; 3], sites: &Buffer) {
        pass.set_vertex_buffer(0, self.lines.slice(..));
        for (width, color) in [(3.0, halo), (1.2, color)] {
            pen.pick(pass, &line(width, color, 0.75));
            pass.draw(0..4, 0..self.circle);
        }
        let Some(peaks) = self.peaks else { return };
        for (width, color) in [(5.5, halo), (2.6, color)] {
            pen.pick(pass, &Stroke { width, color: opaque(color), round: true });
            pass.draw(0..4, self.circle..self.circle + 1);
        }
        pass.set_vertex_buffer(0, sites.slice(..));
        let anchor = SITES[0].at.local();
        // Each centre has the colour the scale gives its direction.
        for (peak, knots) in peaks.into_iter().zip([-50.0, 50.0]) {
            let [r, g, b, _] = Product::Velocity.color(knots).map(|c| c as f32 / 255.0);
            for (width, color) in [(13.0, halo), (10.5, color), (6.5, halo), (4.5, [r, g, b])] {
                pen.dot(pass, peak, anchor, width, opaque(color));
            }
        }
    }
}

/// A buffer holding `bytes`; an empty one still gets some room, since the GPU needs it.
fn buffer(device: &Device, bytes: &[u8], usage: BufferUsages) -> Buffer {
    let contents = if bytes.is_empty() { &[0; SEGMENT as usize] } else { bytes };
    device.create_buffer_init(&rune_gpu::util::BufferInitDescriptor { label: None, contents, usage })
}

/// What the map shows this frame.
struct Scene<'a> {
    camera: Camera,
    site: &'static crate::geo::Site,
    hovered_site: Option<&'static crate::geo::Site>,
    selected: Option<&'a str>,
    /// Which of the other warnings are on the map, by their place among those drawn, and the one whose details are open.
    others: &'a [bool],
    other: Option<Kind>,
    /// How many wildfires have a mark, and the one selected.
    fires: usize,
    fire: Option<&'a str>,
    /// The hurricane whose card is open.
    hurricane: Option<&'a str>,
    sweep: Option<&'a Arc<Sweep>>,
    clouds: Option<Shown<'a>>,
    cloud_opacity: f32,
    grid: Option<&'a Arc<Grid>>,
    grid_opacity: f32,
    /// Rainfall, which takes the radar's place.
    rain: Option<&'a Arc<Grid>>,
    /// A forecast, which takes it too.
    forecast: Option<&'a Arc<crate::forecast::picture::Picture>>,
    /// The map is of a time to come, whether or not its forecast has loaded.
    ahead: bool,
    sun: Option<crate::sun::Sun>,
    national: bool,
    /// The radar is switched on, though something may be in its place.
    radar: bool,
    product: Product,
    unfold: bool,
    /// The storm motion taken off velocities, in metres per second east and north.
    motion: [f32; 2],
    here: Option<Point>,
    opacity: f32,
    smooth: bool,
    theme: Theme,
    /// Pixels per point.
    density: f32,
    place: ground::Place,
}

#[derive(Default)]
pub struct Map {
    engine: Option<(DeviceKey, Engine)>,
}

impl Compositor<State> for Map {
    fn render(&mut self, f: &mut Frame<'_, State>) {
        let key = f.device_key();
        if self.engine.as_ref().is_none_or(|(k, _)| *k != key) {
            self.engine = Some((key, Engine::new(f.device)));
        }
        let (_, engine) = self.engine.as_mut().expect("made above");
        let state = &f.rt.state;
        let fade = state.national_opacity();
        let hidden = state.radar_hidden();
        let rain = state.rainfall.total().map(|t| &t.grid);
        let grid = state.mosaic().filter(|_| fade > 0.0 && !hidden).map(|m| detail(m, (state.camera.scale() * DENSITY) as f32).clone());
        engine.clouds.prepare(f.device, f.queue, state.shown_clouds(), state.theme);
        engine.forecasts.prepare(f.device, f.queue, Side::BOTH.map(|side| state.forecast_picture(side)));
        engine.prepare(f.device, f.queue, Side::BOTH.map(|side| state.sweep_in(side).filter(|_| !hidden)), grid.as_ref(), rain, &state.warnings.list);
        engine.ruler = state.measured().map(|(from, to)| Ruler::new(f.device, from, to, state.camera.scale()));
        engine.tracks = cells::Tracks::new(f.device, state.shown_cells(), state.cells.selected.as_deref(), state.camera.scale());
        engine.fires = fires::Fires::prepare(engine.fires.take(), f.device, state.layers.fires.then_some(&state.fires));
        let hurricanes = (!state.shown_hurricanes().is_empty()).then_some(&state.hurricanes.list);
        if !hurricanes.is_some_and(|list| engine.hurricanes.as_ref().is_some_and(|h| h.is_of(list))) {
            engine.hurricanes = hurricanes.map(|list| hurricanes::Hurricanes::new(f.device, list));
        }
        engine.others = others::Others::prepare(engine.others.take(), f.device, &state.warnings.drawn, state.chosen_other().map(|w| &w.area));
        // It says where a storm will be in the next hour, which a forecast further ahead would seem to agree or argue with.
        engine.path = state.selected_warning().filter(|_| !state.forecast.on).and_then(|w| Some(Path::new(f.device, w.track.as_ref()?, w.expires, state.camera.scale())));
        engine.couplet = state.rotation_report().map(|(at, _)| Couplet::new(f.device, at, state.couplet()));
        engine.ground.load(f.device, f.queue, &state.tiles, state.detailed_ground());
        f.prepare_ui();
        let slot = f.effect_slot(MAP).map(|slot| ([slot.rect[2], slot.rect[3]].map(|v| v.round() as u32), slot.scale));
        if let Some((size, density)) = slot {
            let state = &f.rt.state;
            engine.ground.draw_roads(f.device, f.encoder, state.camera, size, density, state.theme);
        }
        let (device, queue, clear, state) = (f.device, f.queue, f.rt.clear_color(), &f.rt.state);
        let others: Vec<bool> = state.warnings.drawn.iter().map(|d| state.are_others_on_map(&d.event)).collect();
        f.ui.draw_with(f.encoder, f.target, clear, &mut |pass, site| {
            let side = match site.mark {
                MAP => Side::Left,
                MAP_RIGHT => Side::Right,
                _ => return,
            };
            let [left, right] = state.products();
            let product = side.pick(left, right);
            engine.pipelines(device, site.format);
            engine.clouds.pipeline(device, site.format, state.shown_clouds());
            engine.forecasts.pipeline(device, site.format);
            engine.ground.ready(device, site.format);
            let [x, y, w, h] = site.instance.rect;
            let slot = [x - site.origin[0], y - site.origin[1], w, h];
            let encoded = site.srgb_blend as u32 as f32;
            let target_size = site.size.map(|s| s as f32);
            let scene = Scene {
                camera: state.camera,
                site: state.site,
                hovered_site: state.hovered_site,
                selected: state.selected.as_deref(),
                others: &others,
                other: state.chosen_other().map(|w| w.kind),
                fires: state.fires.marked(state.camera).len(),
                fire: state.fires.selected.as_deref(),
                hurricane: state.hurricanes.selected.as_deref(),
                clouds: state.shown_clouds(),
                cloud_opacity: state.layers.cloud_opacity(),
                sweep: state.sweep_in(side).filter(|_| !hidden),
                grid: grid.as_ref(),
                grid_opacity: fade,
                rain: state.rainfall.total().map(|t| &t.grid),
                forecast: state.forecast_picture(side),
                ahead: state.forecast.on,
                sun: state.sun(),
                national: state.national,
                radar: state.layers.radar,
                product,
                unfold: state.unfold,
                motion: state.motion_removed(product),
                here: state.location.at,
                opacity: state.radar_opacity() * (1.0 - fade),
                smooth: state.smooth,
                theme: state.theme,
                density: site.scale,
                place: ground::Place { camera: state.camera, slot, target_size, encoded, density: site.scale, scissor: site.scissor },
            };
            // The centre in two parts, since close up a pixel is less than one can tell apart.
            let center = state.camera.center.local();
            let rest = [state.camera.center.x - ORIGIN.x - center[0] as f64, state.camera.center.y - ORIGIN.y - center[1] as f64].map(|v| v as f32);
            let base = View {
                center,
                e: [rest[0], rest[1], 0.0, 0.0],
                scale: (state.camera.scale() * site.scale as f64) as f32,
                encoded,
                slot,
                target_size,
                ..View::default()
            };
            engine.draw(pass, site.format, &scene, base);
        });
        engine.views.send(queue);
    }

    fn release_gpu(&mut self) {
        self.engine = None;
    }
}

#[cfg(test)]
mod tests {
    /// Rune turns these into Direct3D's language on the PC itself, where a function can't return an array, or share its
    /// name with one that's built in. Nothing here would notice, and the map would be left blank there.
    #[test]
    fn the_shaders_stay_clear_of_what_windows_refuses() {
        const BUILT_IN: &str = " abs acos all any asin atan atan2 ceil clamp clip cos cosh cross ddx ddy degrees determinant distance dot exp exp2 floor fma fmod frac frexp fwidth isinf isnan ldexp length lerp lit log log10 log2 mad max min modf mul noise normalize pow radians rcp reflect refract round rsqrt saturate sign sin sincos sinh smoothstep sqrt step tan tanh transpose trunc ";
        for shader in [include_str!("map.wgsl"), include_str!("ground.wgsl"), include_str!("gpu/clouds.wgsl"), include_str!("gpu/forecast.wgsl")] {
            for function in shader.lines().filter_map(|line| line.strip_prefix("fn ")) {
                let name = function.split('(').next().unwrap();
                assert!(!BUILT_IN.contains(&format!(" {name} ")), "Direct3D has a {name} of its own");
                assert!(!function.contains("-> array<"), "{name} returns an array");
            }
        }
    }
}
