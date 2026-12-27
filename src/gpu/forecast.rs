//! A forecast: each picture is uploaded once, in its model's own cells, and the shader finds the cell under each pixel.

use super::*;
use crate::forecast::field::{COLORS, Field};
use crate::forecast::grid::Shape;
use crate::forecast::isobars::{self, MISSING};
use crate::forecast::picture::Picture;

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
struct GridView {
    center: [f32; 2],
    scale: f32,
    encoded: f32,
    slot: [f32; 4],
    target_size: [f32; 2],
    flags: u32,
    density: f32,
    grid: [f32; 4],
    more: [f32; 4],
    stripes: [f32; 2],
    lines: [f32; 2],
    arrows: [f32; 4],
    ink: [f32; 4],
}

// As in the shader.
const LAMBERT: u32 = 1;
const WRAPS: u32 = 2;
const SMOOTH: u32 = 4;
const MANY: u32 = 8;
const ARROWS: u32 = 16;
const ISOBARS: u32 = 32;
const FREEZING: u32 = 64;
const STEPPED: u32 = 128;
const HEIGHTS: u32 = 256;

struct Uploaded {
    picture: Arc<Picture>,
    group: BindGroup,
}

pub struct Forecasts {
    module: ShaderModule,
    views: Rc<Views>,
    layout: BindGroupLayout,
    pipelines: HashMap<TextureFormat, RenderPipeline>,
    /// The last few on show, newest last.
    uploaded: Vec<Uploaded>,
}

impl Forecasts {
    pub fn new(device: &Device, views: &Rc<Views>) -> Self {
        let source = ShaderSource::Wgsl(include_str!("forecast.wgsl").into());
        let texture = |binding, sample_type| BindGroupLayoutEntry {
            binding,
            visibility: ShaderStages::FRAGMENT,
            ty: BindingType::Texture { sample_type, view_dimension: TextureViewDimension::D2, multisampled: false },
            count: None,
        };
        let entries = [texture(0, TextureSampleType::Uint), texture(1, TextureSampleType::Float { filterable: false }), texture(2, TextureSampleType::Uint), texture(3, TextureSampleType::Float { filterable: false })];
        Self {
            module: device.create_shader_module(ShaderModuleDescriptor { label: Some("forecast"), source }),
            views: views.clone(),
            layout: device.create_bind_group_layout(&BindGroupLayoutDescriptor { label: Some("forecast"), entries: &entries }),
            pipelines: HashMap::new(),
            uploaded: Vec::new(),
        }
    }

    /// Uploads what the halves of the map show, if it isn't yet.
    pub fn prepare(&mut self, device: &Device, queue: &Queue, shown: [Option<&Arc<Picture>>; 2]) {
        const MOST: usize = 4;
        let wanted = |u: &Uploaded| shown.iter().flatten().any(|picture| Arc::ptr_eq(&u.picture, picture));
        if shown.iter().all(Option::is_none) {
            self.uploaded.retain(|u| Arc::strong_count(&u.picture) > 1);
        }
        for picture in shown.into_iter().flatten() {
            if self.uploaded.iter().any(|u| Arc::ptr_eq(&u.picture, picture)) {
                continue;
            }
            if self.uploaded.len() == MOST
                && let Some(oldest) = self.uploaded.iter().position(|u| !wanted(u))
            {
                self.uploaded.remove(oldest);
            }
            self.upload(device, queue, picture);
        }
    }

    fn upload(&mut self, device: &Device, queue: &Queue, picture: &Arc<Picture>) {
        let size = [picture.grid.cols, picture.grid.rows];
        let codes = texture(device, queue, TextureFormat::R16Uint, size, cast_slice(&picture.codes));
        let table = picture.field.table();
        let colors = texture(device, queue, TextureFormat::Rgba8Unorm, [COLORS, table.len() / COLORS], cast_slice(&table));
        let bearings = match &picture.bearings[..] {
            [] => texture(device, queue, TextureFormat::R8Uint, [1, 1], &[0]),
            bearings => texture(device, queue, TextureFormat::R8Uint, size, bearings),
        };
        let smoothed = match &picture.isobars {
            None => texture(device, queue, TextureFormat::R32Float, [1, 1], cast_slice(&[MISSING])),
            Some(isobars) => texture(device, queue, TextureFormat::R32Float, [isobars.cols, isobars.rows], cast_slice(&isobars.smooth)),
        };
        let views = [&codes, &colors, &bearings, &smoothed];
        let entries: [BindGroupEntry<'_>; 4] = std::array::from_fn(|i| BindGroupEntry { binding: i as u32, resource: BindingResource::TextureView(views[i]) });
        let group = device.create_bind_group(&BindGroupDescriptor { label: Some("forecast"), layout: &self.layout, entries: &entries });
        self.uploaded.push(Uploaded { picture: picture.clone(), group });
    }

    pub fn pipeline(&mut self, device: &Device, format: TextureFormat) {
        self.pipelines.entry(format).or_insert_with(|| {
            let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
                label: Some("forecast"),
                bind_group_layouts: &[Some(&self.views.layout), Some(&self.layout)],
                immediate_size: 0,
            });
            timed("forecasts", || device.create_render_pipeline(&RenderPipelineDescriptor {
                label: Some("forecast"),
                layout: Some(&layout),
                vertex: VertexState { module: &self.module, entry_point: Some("forecast_vs"), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(FragmentState {
                    module: &self.module,
                    entry_point: Some("forecast_fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(ColorTargetState { format, blend: Some(BlendState::ALPHA_BLENDING), write_mask: ColorWrites::ALL })],
                }),
                primitive: PrimitiveState { topology: PrimitiveTopology::TriangleStrip, ..Default::default() },
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            }))
        });
    }

    pub fn draw(&self, pass: &mut RenderPass<'_>, format: TextureFormat, scene: &Scene<'_>, base: &View) {
        const STRIPES: f64 = 9.0;
        let Some(there) = scene.forecast.and_then(|picture| self.uploaded.iter().find(|u| Arc::ptr_eq(&u.picture, picture))) else { return };
        let (picture, center) = (&there.picture, scene.camera.center);
        let mut flags = if scene.smooth { SMOOTH } else { 0 };
        // How many cells there are to a pixel, near enough.
        let (grid, more, per_pixel) = match picture.grid.shape {
            Shape::LatLon { lat, lon, lat_step, lon_step, wraps } => {
                flags |= if wraps { WRAPS } else { 0 };
                ([lat, lon, lat_step, lon_step], [0.0; 4], 360.0 / base.scale as f64 / lon_step.abs())
            }
            Shape::Lambert { cone, up_lon, reach, pole } => {
                flags |= LAMBERT;
                let tau = std::f64::consts::TAU;
                let out = (-cone * (0.5 - center.y) * tau).exp();
                ([reach[0], reach[1], pole[0], pole[1]], [cone, up_lon, 0.0, 0.0], cone * reach[0].abs() * out * tau / base.scale as f64)
            }
        };
        flags |= if per_pixel > 0.7 { MANY } else { 0 };
        let apart = STRIPES * scene.density as f64;
        // Stripes and arrows stay with the ground as the map moves.
        let along = |period: f64, at: f64| (at * base.scale as f64).rem_euclid(period) as f32;
        let mut view = GridView {
            center: base.center,
            scale: base.scale,
            encoded: base.encoded,
            slot: base.slot,
            target_size: base.target_size,
            density: scene.density,
            grid: grid.map(|v| v as f32),
            more: more.map(|v| v as f32),
            stripes: [apart as f32, along(apart, center.x + center.y)],
            ink: opaque(scene.theme.paint().ink),
            ..GridView::default()
        };
        // The vertices' origin, as the shader needs it.
        (view.more[2], view.more[3]) = (ORIGIN.lon() as f32, ((0.5 - ORIGIN.y) * std::f64::consts::TAU) as f32);
        if !picture.bearings.is_empty() {
            const LEAST_APART: f64 = 34.0;
            flags |= ARROWS;
            // Spaced by halves of the world, so that zooming only adds arrows between those there.
            let points = LEAST_APART * scene.density as f64 / base.scale as f64;
            let spacing = points.log2().ceil().exp2() * base.scale as f64;
            view.arrows = [spacing as f32, along(spacing, center.x), along(spacing, center.y), 0.0];
        }
        if let Some(isobars) = &picture.isobars {
            flags |= if isobars.steps == isobars::HEIGHT { ISOBARS | HEIGHTS } else { ISOBARS };
            view.lines = [isobars::finer(scene.camera.zoom).iter().sum(), isobars.every as f32];
        }
        if matches!(picture.field, Field::Temperature | Field::TemperatureAloft) {
            flags |= FREEZING;
            let (least, most) = picture.field.ends();
            // Over mountains it's everywhere, so from far out it's fainter.
            view.lines = [-least / (most - least), if per_pixel > 0.7 { 0.45 } else { 0.8 }];
        }
        if !picture.field.steps().is_empty() {
            flags |= STEPPED;
            view.lines = [picture.field.along(0.0), per_pixel as f32];
        }
        view.flags = flags;
        pass.set_pipeline(&self.pipelines[&format]);
        drew("a forecast");
        pass.set_bind_group(1, &there.group, &[]);
        self.views.tell(pass, &view);
        pass.draw(0..4, 0..1);
    }
}

fn texture(device: &Device, queue: &Queue, format: TextureFormat, [width, height]: [usize; 2], bytes: &[u8]) -> TextureView {
    let size = Extent3d { width: width as u32, height: height as u32, depth_or_array_layers: 1 };
    let texture = device.create_texture(&TextureDescriptor {
        label: Some("forecast"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format,
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let layout = TexelCopyBufferLayout { offset: 0, bytes_per_row: Some((bytes.len() / height) as u32), rows_per_image: None };
    queue.write_texture(texture.as_image_copy(), bytes, layout, size);
    texture.create_view(&Default::default())
}
