//! Draws the map at its slot in Rune's scene: the ground, the radar sweep, roads, borders and warnings.

mod cells;
mod clouds;
mod fires;
mod forecast;
mod ground;
mod hurricanes;
mod measures;
mod others;
mod pen;
pub mod shaders;
mod sun;
mod uploads;
mod views;
mod warnings;

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable, cast_slice};
use rune::compose::{Compositor, DeviceKey, Frame};
use rune::render::EffectSite;
use rune_gpu::util::DeviceExt;
use rune_gpu::{
    BindGroup, BindGroupDescriptor, BindGroupEntry, BindGroupLayout, BindGroupLayoutDescriptor, BindingResource, BlendState, Buffer, BufferUsages,
    ColorTargetState, ColorWrites, Device, Extent3d, FragmentState, IndexFormat, PipelineLayoutDescriptor, PrimitiveState, PrimitiveTopology, Queue,
    RenderPass, RenderPipeline, RenderPipelineDescriptor, ShaderModule, TexelCopyBufferLayout, TexelCopyTextureInfo, TextureDescriptor, TextureDimension,
    TextureFormat, TextureUsages, TextureView, VertexAttribute, VertexBufferLayout, VertexFormat, VertexState, VertexStepMode,
};

use crate::alerts::{Kind, Warning};
use crate::basemap::{self, Cell, Layer};
use crate::compare::Side;
use crate::geo::{Camera, ORIGIN, Point, RANGE_M, SITES, Site};
use crate::mosaic::{self, Grid, Mosaic, SHEET_TILES, TILE};
use crate::palette::{Moment, Product};
use crate::rainfall;
use crate::satellite::Shown;
use crate::section::STEEPEST;
use crate::sweep::Sweep;
use crate::theme::{Paint, Theme};
use crate::{State, platform};
use measures::{Couplet, Ruler};
use pen::{Pen, Stroke, line, opaque};
use uploads::{Uploads, texture};
use views::Views;
use warnings::{Path, Shapes};

/// The effect slot the map paints, or its left half, and the one for its right half.
pub const MAP: u32 = 1;
pub const MAP_RIGHT: u32 = 2;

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

impl View {
    /// The least and the most of what's in the slot.
    fn bounds(&self) -> [[f32; 2]; 2] {
        let half = [self.slot[2] / self.scale / 2.0, self.slot[3] / self.scale / 2.0];
        [[self.center[0] - half[0], self.center[1] - half[1]], [self.center[0] + half[0], self.center[1] + half[1]]]
    }
}

fn overlap([a_least, a_most]: [[f32; 2]; 2], [b_least, b_most]: [[f32; 2]; 2]) -> bool {
    (0..2).all(|i| a_most[i] >= b_least[i] && a_least[i] <= b_most[i])
}

struct Pipelines {
    fill: RenderPipeline,
    line: RenderPipeline,
    radar: RenderPipeline,
    national: RenderPipeline,
    rainfall: RenderPipeline,
    sun: RenderPipeline,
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
    sweeps: Uploads<Sweep>,
    grids: Uploads<Grid>,
    clouds: clouds::Clouds,
    forecasts: forecast::Forecasts,
    /// The rainfall on show, and the one before it.
    totals: Uploads<Grid>,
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

/// Makes what draws something. Windows compiles any shader that didn't come compiled, which can take a PC many seconds, so its
/// log says how long.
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
        platform::ready_shaders();
        rune::gpu::register_wgsl_compiler();
        let radar_layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor { label: Some("radar"), entries: shaders::MAP.groups[1] });
        let map = basemap::parts();
        let sites: Vec<[f32; 4]> = SITES.iter().map(|s| s.at.local()).map(|[x, y]| [x, y, x, y]).collect();
        let views = Views::new(device);
        Self {
            module: shaders::MAP.module(device),
            radar_layout,
            pipelines: HashMap::new(),
            land: buffer(device, map.vertices, BufferUsages::VERTEX),
            land_indices: buffer(device, map.indices, BufferUsages::INDEX),
            land_count: map.index_count as u32,
            segments: buffer(device, map.segments, BufferUsages::VERTEX),
            cells: map.cells,
            sites: buffer(device, cast_slice(&sites), BufferUsages::VERTEX),
            sweeps: Uploads::default(),
            grids: Uploads::default(),
            clouds: clouds::Clouds::new(device, &views),
            forecasts: forecast::Forecasts::new(device, &views),
            totals: Uploads::default(),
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

    /// Uploads what's newly on show, and makes again whatever is drawn from what has changed.
    fn prepare(&mut self, device: &Device, queue: &Queue, state: &State, grid: Option<&Arc<Grid>>) {
        let scale = state.camera.scale();
        self.clouds.prepare(device, queue, state.shown_clouds(), state.theme);
        self.forecasts.prepare(device, queue, Side::BOTH.map(|side| state.forecast_picture(side)));
        self.prepare_sweeps(device, queue, Side::BOTH.map(|side| shown_sweep(state, side)));
        self.prepare_grids(device, queue, grid, state.rainfall.total().map(|total| &total.grid));
        self.shapes = Some(Shapes::prepare(self.shapes.take(), device, &state.warnings.list));
        self.ruler = state.measured().map(|(from, to)| Ruler::new(device, from, to, scale));
        self.tracks = cells::Tracks::new(device, state.shown_cells(), state.cells.selected.as_deref(), scale);
        self.fires = fires::Fires::prepare(self.fires.take(), device, state.layers.fires.then_some(&state.fires));
        let hurricanes = (!state.shown_hurricanes().is_empty()).then_some(&state.hurricanes.list);
        self.hurricanes = hurricanes::Hurricanes::prepare(self.hurricanes.take(), device, hurricanes);
        self.others = others::Others::prepare(self.others.take(), device, &state.warnings.drawn, state.chosen_other().map(|w| &w.area));
        // It says where a storm will be in the next hour, which a forecast further ahead would seem to agree or argue with.
        let selected = state.selected_warning().filter(|_| !state.forecast.on);
        self.path = selected.and_then(|w| Some(Path::new(device, w.track.as_ref()?, w.expires, scale)));
        self.couplet = state.rotation_report().map(|(at, _)| Couplet::new(device, at, state.couplet()));
        self.ground.load(device, queue, &state.tiles, state.detailed_ground());
    }

    fn prepare_sweeps(&mut self, device: &Device, queue: &Queue, sweeps: [Option<&Arc<Sweep>>; 2]) {
        self.sweeps.drop_unheld();
        for sweep in sweeps.into_iter().flatten() {
            // Both velocities come from one sweep.
            if self.sweeps.has(sweep) {
                continue;
            }
            let gates = sweep.format.gates;
            let codes = texture(device, queue, "codes", TextureFormat::R8Uint, [gates, sweep.codes.len() / gates], &[&sweep.codes]);
            let folds: (usize, &[i8]) = if sweep.folds.is_empty() { (1, &[0]) } else { (gates, &sweep.folds) };
            let folds = texture(device, queue, "folds", TextureFormat::R8Sint, [folds.0, folds.1.len() / folds.0], &[cast_slice(folds.1)]);
            let group = self.radar_group(device, queue, &Product::table_of(sweep.moment), &codes, &folds);
            self.sweeps.add(sweep, group);
        }
    }

    fn prepare_grids(&mut self, device: &Device, queue: &Queue, national: Option<&Arc<Grid>>, rain: Option<&Arc<Grid>>) {
        self.grids.drop_unheld();
        if let Some(grid) = national.filter(|grid| !self.grids.has(grid)) {
            let group = self.grid_group(device, queue, &Product::table_of(Moment::Reflectivity), grid);
            self.grids.add(grid, group);
        }
        self.totals.drop_unheld();
        if let Some(grid) = rain.filter(|grid| !self.totals.has(grid)) {
            let group = self.grid_group(device, queue, &rainfall::table(), grid);
            self.totals.add(grid, group);
        }
    }

    fn grid_group(&self, device: &Device, queue: &Queue, colors: &[[u8; 4]; 256], grid: &Grid) -> BindGroup {
        const SHEET: usize = SHEET_TILES * TILE;
        let across = grid.cols.div_ceil(TILE);
        let codes = texture(device, queue, "codes", TextureFormat::R8Uint, [SHEET, grid.sheet.len() / SHEET], &[&grid.sheet]);
        let index = texture(device, queue, "folds", TextureFormat::R16Sint, [across, grid.index.len() / across], &[cast_slice(&grid.index)]);
        self.radar_group(device, queue, colors, &codes, &index)
    }

    /// Bins and what the shader needs to colour them: codes, and their folds or a grid's index.
    fn radar_group(&self, device: &Device, queue: &Queue, colors: &[[u8; 4]; 256], codes: &TextureView, folds: &TextureView) -> BindGroup {
        let colors = texture(device, queue, "colors", TextureFormat::Rgba8Unorm, [256, 1], &[cast_slice(colors)]);
        device.create_bind_group(&BindGroupDescriptor {
            label: Some("radar"),
            layout: &self.radar_layout,
            entries: &[
                BindGroupEntry { binding: 0, resource: BindingResource::TextureView(codes) },
                BindGroupEntry { binding: 1, resource: BindingResource::TextureView(&colors) },
                BindGroupEntry { binding: 2, resource: BindingResource::TextureView(folds) },
            ],
        })
    }

    /// Makes whatever pipelines this kind of target needs and doesn't have yet.
    fn ready(&mut self, device: &Device, format: TextureFormat, clouds: Option<Shown<'_>>) {
        self.ready_map(device, format);
        self.clouds.ready(device, format, clouds);
        self.forecasts.ready(device, format);
        self.ground.ready(device, format);
    }

    fn ready_map(&mut self, device: &Device, format: TextureFormat) {
        if self.pipelines.contains_key(&format) {
            return;
        }
        let groups = [Some(&self.views.layout), Some(&self.radar_layout)];
        let build = |name: &str, topology, buffers: &[Option<VertexBufferLayout<'_>>]| {
            let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
                label: Some(name),
                bind_group_layouts: &groups[..shaders::MAP.given(name)],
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
        let pipelines = timed("the map", || Pipelines {
            fill: build("fill", PrimitiveTopology::TriangleList, &[Some(points)]),
            line: build("line", PrimitiveTopology::TriangleStrip, &[Some(segments)]),
            radar: build("radar", PrimitiveTopology::TriangleStrip, &[]),
            national: build("national", PrimitiveTopology::TriangleStrip, &[]),
            rainfall: build("rainfall", PrimitiveTopology::TriangleStrip, &[]),
            sun: build("sun", PrimitiveTopology::TriangleStrip, &[]),
        });
        self.pipelines.insert(format, pipelines);
    }

    /// Everything on the map, from the ground up.
    fn draw(&self, pass: &mut RenderPass<'_>, format: TextureFormat, scene: &Scene<'_>) {
        let pen = Pen { pipelines: &self.pipelines[&format], views: &self.views, base: scene.base, density: scene.density };
        let paint = scene.theme.paint();
        self.draw_ground(pass, format, &pen, scene, &paint);
        self.draw_under_echoes(pass, format, &pen, scene, &paint);
        self.draw_echoes(pass, format, &pen, scene);
        self.draw_lines(pass, format, &pen, scene, &paint);
        self.draw_weather(pass, &pen, scene, &paint);
        self.draw_sites(pass, &pen, scene, &paint);
        if let Some(here) = scene.here {
            draw_here(pass, &pen, here);
        }
        if let Some(ruler) = &self.ruler {
            ruler.draw(pass, &pen, paint.measure, paint.halo, &self.sites);
        }
        if let Some(couplet) = &self.couplet {
            couplet.draw(pass, &pen, paint.rotation, paint.halo, &self.sites);
        }
    }

    fn draw_ground(&self, pass: &mut RenderPass<'_>, format: TextureFormat, pen: &Pen<'_>, scene: &Scene<'_>, paint: &Paint) {
        pen.fill(pass, opaque(paint.land));
        pass.set_vertex_buffer(0, self.land.slice(..));
        pass.set_index_buffer(self.land_indices.slice(..), IndexFormat::Uint32);
        pass.draw_indexed(0..self.land_count, 0, 0..1);
        self.ground.draw_ground(pass, format, &scene.place, scene.theme);
        self.ground.lay_roads(pass, format, &scene.place, scene.theme.streets().under * self.roads_opacity(scene));
    }

    fn roads_opacity(&self, scene: &Scene<'_>) -> f32 {
        let (zoom, streets) = (scene.camera.zoom, self.ground.streets_opacity(scene.camera.zoom));
        // Close up, a photo shows the road itself.
        if scene.theme.has_photos() { streets * (1.0 - 0.5 * fade(zoom, 22.5, 24.5)) } else { streets }
    }

    /// Clouds, night and tinted ground: under every echo, so that none changes colour.
    fn draw_under_echoes(&self, pass: &mut RenderPass<'_>, format: TextureFormat, pen: &Pen<'_>, scene: &Scene<'_>, paint: &Paint) {
        self.clouds.draw(pass, format, scene);
        if let Some(sun) = scene.sun {
            sun::draw(pass, &pen.pipelines.sun, &self.views, sun, scene);
        }
        // Only an outline over a forecast, which may cover some of it.
        if let Some(hurricanes) = self.hurricanes.as_ref().filter(|_| !scene.ahead) {
            hurricanes.draw_cones(pass, pen, paint.ink);
        }
        if let Some(fires) = &self.fires {
            fires.draw_ground(pass, pen, paint);
        }
        if let Some(others) = self.others.as_ref().filter(|_| !scene.ahead) {
            others.draw_ground(pass, pen, scene);
        }
    }

    /// The radar, or the rainfall or forecast in its place.
    fn draw_echoes(&self, pass: &mut RenderPass<'_>, format: TextureFormat, pen: &Pen<'_>, scene: &Scene<'_>) {
        if let Some((grid, group)) = scene.grid.and_then(|grid| Some((grid, self.grids.find(grid)?))) {
            self.draw_national(pass, grid, group, pen, scene);
        }
        if let Some((sweep, group)) = scene.sweep.filter(|_| scene.opacity > 0.0).and_then(|sweep| Some((sweep, self.sweeps.find(sweep)?))) {
            self.draw_radar(pass, sweep, group, pen, scene);
        }
        if let Some((grid, group)) = scene.rain.and_then(|grid| Some((grid, self.totals.find(grid)?))) {
            self.draw_rainfall(pass, grid, group, pen, scene);
        }
        self.forecasts.draw(pass, format, scene);
    }

    /// Roads, shores and borders, which have to hold up over echoes.
    fn draw_lines(&self, pass: &mut RenderPass<'_>, format: TextureFormat, pen: &Pen<'_>, scene: &Scene<'_>, paint: &Paint) {
        self.ground.lay_roads(pass, format, &scene.place, scene.theme.streets().over * self.roads_opacity(scene));
        let (zoom, ink, halo) = (scene.camera.zoom, paint.ink, paint.halo);
        let (streets, borders) = (self.ground.streets_opacity(zoom), self.ground.borders_opacity(zoom));
        let bounds = pen.base.bounds();
        let visible: Vec<&Cell> = self.cells.iter().filter(|cell| overlap([cell.min, cell.max], bounds)).collect();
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
        let (counties, roads) = (fade(zoom, 14.2, 15.4), fade(zoom, 13.4, 14.8));
        if counties > 0.0 {
            // Up close, echoes often cover the whole view: the lines need to hold up over them.
            let close = fade(zoom, 16.0, 17.5);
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
    }

    /// Warnings, hurricanes, fires and storms, the most urgent on top.
    fn draw_weather(&self, pass: &mut RenderPass<'_>, pen: &Pen<'_>, scene: &Scene<'_>, paint: &Paint) {
        if let Some(others) = &self.others {
            others.draw_edges(pass, pen, scene, paint.halo);
        }
        // The urgent warnings go over them: those are for the next minutes, not days.
        if let Some(hurricanes) = &self.hurricanes {
            hurricanes.draw(pass, pen, paint, scene.hurricane);
        }
        if let Some(fires) = &self.fires {
            fires.draw_marks(pass, pen, paint, scene.fires, scene.fire);
        }
        if let Some(shapes) = &self.shapes {
            shapes.draw(pass, pen, scene);
        }
        // Over the warnings' shapes and under the selected storm's path.
        if let Some(tracks) = &self.tracks {
            tracks.draw(pass, pen, paint, &self.sites);
        }
        if let Some(path) = &self.path {
            path.draw(pass, pen, paint.ink, paint.halo, &self.sites);
        }
    }

    /// A dot for each radar. Leaves their buffer bound.
    fn draw_sites(&self, pass: &mut RenderPass<'_>, pen: &Pen<'_>, scene: &Scene<'_>, paint: &Paint) {
        pass.set_vertex_buffer(0, self.sites.slice(..));
        let index_of = |site: &Site| SITES.iter().position(|s| std::ptr::eq(s, site)).map(|i| i as u32);
        let current = index_of(scene.site).unwrap_or(0);
        let (halo, dot) = (line(0.0, paint.halo, 0.8).color, line(0.0, paint.site, 0.9).color);
        let mut dots = |width, color, range: Range<u32>| {
            pen.pick(pass, &Stroke { width, color, round: true });
            pass.draw(0..4, range);
        };
        // The airports' come last. They'd crowd the whole country. A forecast isn't any radar's, and in the satellite's
        // view there's none to choose between.
        let dotted = scene.radar && !scene.ahead;
        let count = if dotted { SITES.partition_point(|s| !s.is_airport()) as u32 } else { 0 };
        if !scene.national && dotted {
            let airports = count..SITES.len() as u32;
            dots(5.5, halo, airports.clone());
            dots(3.0, dot, airports);
        }
        dots(6.5, halo, 0..count);
        dots(4.0, dot, 0..count);
        if let Some(i) = scene.hovered_site.and_then(index_of) {
            dots(9.0, opaque(paint.current_site), i..i + 1);
        }
        if !scene.national && dotted {
            dots(12.0, line(0.0, paint.halo, 0.85).color, current..current + 1);
            dots(8.0, opaque(paint.current_site), current..current + 1);
        }
    }

    // ---- echoes

    fn draw_national(&self, pass: &mut RenderPass<'_>, grid: &Grid, group: &BindGroup, pen: &Pen<'_>, scene: &Scene<'_>) {
        let (lo, hi) = Product::Reflectivity.table_range();
        let steps = 255.0 / (hi - lo);
        let per_code = steps / mosaic::SCALE;
        let view = View {
            a: [scene.grid_opacity, if scene.smooth { ANY_STEP } else { 0.0 }],
            e: [per_code, -mosaic::OFFSET * per_code - lo * steps, 0.0, 0.0],
            ..over_grid(grid, pen.base)
        };
        drew("the country's rain");
        self.lay(pass, &pen.pipelines.national, group, &view);
    }

    fn draw_rainfall(&self, pass: &mut RenderPass<'_>, grid: &Grid, group: &BindGroup, pen: &Pen<'_>, scene: &Scene<'_>) {
        let over = over_grid(grid, pen.base);
        let [apart, along] = scene.stripes();
        let view = View {
            a: [1.0, if scene.smooth { ANY_STEP } else { 0.0 }],
            d: [over.d[0], apart, along, 0.0],
            e: [1.0, 0.0, 0.0, 0.0],
            ink: opaque(scene.theme.paint().ink),
            ..over
        };
        drew("rainfall");
        self.lay(pass, &pen.pipelines.rainfall, group, &view);
    }

    fn draw_radar(&self, pass: &mut RenderPass<'_>, sweep: &Sweep, group: &BindGroup, pen: &Pen<'_>, scene: &Scene<'_>) {
        let (site, camera) = (scene.site, scene.camera);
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
            d: [
                (1.0 / (pen.base.scale as f64 * camera.center.per_metre())) as f32,
                RANGE_M as f32,
                if scene.unfold || !sweep.wraps() { f.interval } else { 0.0 },
                sweep.moment.range_folds() as u32 as f32,
            ],
            e: [per_code, -f.offset * per_code - lo * 255.0 / (hi - lo), east, north],
            ink: opaque(scene.theme.paint().ink),
            ..pen.base
        };
        drew("radar");
        self.lay(pass, &pen.pipelines.radar, group, &view);
    }

    /// Lays a picture over the whole map.
    fn lay(&self, pass: &mut RenderPass<'_>, pipeline: &RenderPipeline, group: &BindGroup, view: &View) {
        pass.set_pipeline(pipeline);
        pass.set_bind_group(1, group, &[]);
        self.views.tell(pass, view);
        pass.draw(0..4, 0..1);
    }
}

/// Where the user is. The sites' buffer is already bound.
fn draw_here(pass: &mut RenderPass<'_>, pen: &Pen<'_>, here: Point) {
    let (at, anchor) = (here.local(), SITES[0].at.local());
    pen.dot(pass, at, anchor, 19.0, [0.25, 0.56, 1.0, 0.25]);
    pen.dot(pass, at, anchor, 13.0, [1.0, 1.0, 1.0, 1.0]);
    pen.dot(pass, at, anchor, 9.0, [0.16, 0.5, 1.0, 1.0]);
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

/// A buffer holding `bytes`; an empty one still gets some room, since the GPU needs it.
fn buffer(device: &Device, bytes: &[u8], usage: BufferUsages) -> Buffer {
    let contents = if bytes.is_empty() { &[0; SEGMENT as usize] } else { bytes };
    device.create_buffer_init(&rune_gpu::util::BufferInitDescriptor { label: None, contents, usage })
}

/// A line from one point to another, as the line pipeline takes it.
fn join([ax, ay]: [f32; 2], [bx, by]: [f32; 2]) -> [f32; 4] {
    [ax, ay, bx, by]
}

/// A colour of 0..=255 as the shaders take it.
fn unit<const N: usize>(color: [u8; N]) -> [f32; N] {
    color.map(|c| c as f32 / 255.0)
}

/// How far something has come in between two zooms.
fn fade(zoom: f64, from: f64, to: f64) -> f32 {
    ((zoom - from) / (to - from)).clamp(0.0, 1.0) as f32
}

/// What the map shows this frame.
struct Scene<'a> {
    camera: Camera,
    site: &'static Site,
    hovered_site: Option<&'static Site>,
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
    /// What every drawing is told of where the map is.
    base: View,
}

impl<'a> Scene<'a> {
    /// `grid` is the national picture on show, and `others` says which of the other warnings are on the map.
    fn new(state: &'a State, side: Side, site: &EffectSite<'_>, grid: Option<&'a Arc<Grid>>, others: &'a [bool]) -> Self {
        let [left, right] = state.products();
        let product = side.pick(left, right);
        let national_opacity = state.national_opacity();
        let place = place(state.camera, site);
        Self {
            camera: state.camera,
            site: state.site,
            hovered_site: state.hovered_site,
            selected: state.selected.as_deref(),
            others,
            other: state.chosen_other().map(|w| w.kind),
            fires: state.fires.marked(state.camera).len(),
            fire: state.fires.selected.as_deref(),
            hurricane: state.hurricanes.selected.as_deref(),
            clouds: state.shown_clouds(),
            cloud_opacity: state.layers.cloud_opacity(),
            sweep: shown_sweep(state, side),
            grid,
            grid_opacity: national_opacity,
            rain: state.rainfall.total().map(|total| &total.grid),
            forecast: state.forecast_picture(side),
            ahead: state.forecast.on,
            sun: state.sun(),
            national: state.national,
            radar: state.layers.radar,
            product,
            unfold: state.unfold,
            motion: state.motion_removed(product),
            here: state.location.at,
            opacity: state.radar_opacity() * (1.0 - national_opacity),
            smooth: state.smooth,
            theme: state.theme,
            density: site.scale,
            base: base(&place),
            place,
        }
    }

    /// How far apart the stripes are where there's no data, and how far along them the slot's centre is, both in pixels. They
    /// stay with the ground as the map moves.
    fn stripes(&self) -> [f32; 2] {
        const APART: f64 = 9.0;
        let (apart, center) = (APART * self.density as f64, self.camera.center);
        [apart as f32, ((center.x + center.y) * self.base.scale as f64).rem_euclid(apart) as f32]
    }
}

fn place(camera: Camera, site: &EffectSite<'_>) -> ground::Place {
    let [x, y, w, h] = site.instance.rect;
    ground::Place {
        camera,
        slot: [x - site.origin[0], y - site.origin[1], w, h],
        target_size: site.size.map(|s| s as f32),
        encoded: site.srgb_blend as u32 as f32,
        density: site.scale,
        scissor: site.scissor,
    }
}

fn base(place: &ground::Place) -> View {
    // The centre in two parts, since close up a pixel is less than one can tell apart.
    let at = place.camera.center;
    let center = at.local();
    let rest = [at.x - ORIGIN.x - center[0] as f64, at.y - ORIGIN.y - center[1] as f64].map(|v| v as f32);
    View {
        center,
        e: [rest[0], rest[1], 0.0, 0.0],
        scale: (place.camera.scale() * place.density as f64) as f32,
        encoded: place.encoded,
        slot: place.slot,
        target_size: place.target_size,
        ..View::default()
    }
}

/// The sweep in a half of the map, unless something hides the radar.
fn shown_sweep(state: &State, side: Side) -> Option<&Arc<Sweep>> {
    state.sweep_in(side).filter(|_| !state.is_radar_hidden())
}

/// The national picture on show, in the detail its scale needs.
fn shown_grid(state: &State) -> Option<Arc<Grid>> {
    let mosaic = state.mosaic().filter(|_| state.national_opacity() > 0.0 && !state.is_radar_hidden())?;
    Some(detail(mosaic, (state.camera.scale() * DENSITY) as f32).clone())
}

#[derive(Default)]
pub struct Map {
    engine: Option<(DeviceKey, Engine)>,
}

impl Map {
    /// The engine for this graphics card, made again if it's another one.
    fn engine_for(&mut self, f: &Frame<'_, State>) -> &mut Engine {
        let key = f.device_key();
        if self.engine.as_ref().is_none_or(|(made_for, _)| *made_for != key) {
            self.engine = Some((key, Engine::new(f.device)));
        }
        &mut self.engine.as_mut().expect("made above").1
    }
}

impl Compositor<State> for Map {
    fn render(&mut self, f: &mut Frame<'_, State>) {
        let engine = self.engine_for(f);
        let grid = shown_grid(&f.rt.state);
        engine.prepare(f.device, f.queue, &f.rt.state, grid.as_ref());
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
            engine.ready(device, site.format, state.shown_clouds());
            engine.draw(pass, site.format, &Scene::new(state, side, site, grid.as_ref(), &others));
        });
        engine.views.send(queue);
    }

    fn release_gpu(&mut self) {
        self.engine = None;
    }
}

#[cfg(test)]
mod tests {
    use super::shaders;

    /// Rune turns these into Direct3D's language on the PC itself, where a function can't return an array, or share its
    /// name with one that's built in. Nothing here would notice, and the map would be left blank there.
    #[test]
    fn the_shaders_stay_clear_of_what_windows_refuses() {
        const BUILT_IN: &str = " abs acos all any asin atan atan2 ceil clamp clip cos cosh cross ddx ddy degrees determinant distance dot exp exp2 floor fma fmod frac frexp fwidth isinf isnan ldexp length lerp lit log log10 log2 mad max min modf mul noise normalize pow radians rcp reflect refract round rsqrt saturate sign sin sincos sinh smoothstep sqrt step tan tanh transpose trunc ";
        for shader in [&shaders::MAP, &shaders::GROUND, &shaders::CLOUDS, &shaders::FORECAST] {
            for function in shader.source.lines().filter_map(|line| line.strip_prefix("fn ")) {
                let name = function.split('(').next().unwrap();
                assert!(!BUILT_IN.contains(&format!(" {name} ")), "Direct3D has a {name} of its own");
                assert!(!function.contains("-> array<"), "{name} returns an array");
            }
        }
    }
}
