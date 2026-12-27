//! Satellite clouds: a picture is uploaded once, as the satellite took it, and the shader lays it on
//! the map. On the way from one picture to the next it carries both along with the clouds' movement.

use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use super::*;
use crate::satellite::kind::{COLORS, Kind, ROWS};
use crate::satellite::{Codes, Drift, Ground, Layer, Onward, Picture, Sheet, Shown};

const LAYERS: [Layer; 3] = [Layer::Main, Layer::Tops, Layer::Tint];
/// Each layer from each of two satellites.
const SHEETS: usize = LAYERS.len() * 2;

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
struct CloudView {
    center: [f32; 2],
    scale: f32,
    encoded: f32,
    slot: [f32; 4],
    target_size: [f32; 2],
    origin: [f32; 2],
    /// How far apart the stripes are over dark ground, and how far along them the slot's centre is.
    stripes: [f32; 2],
    /// How far along the way to the next picture it is.
    share: f32,
    /// How solid the clouds are, up to 1.
    solid: f32,
    ink: [f32; 4],
}

/// Where a picture's sheets lie, which stays the same as the map moves.
#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
struct Placed {
    places: [[f32; 4]; SHEETS],
    /// What each satellite's sheets are, how the kind is drawn, and nothing.
    kinds: [f32; 4],
    sun: [f32; 4],
}

/// Where the movement of each satellite's part lies, as [`Placed`] has it.
#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
struct Flowing {
    places: [[f32; 4]; 2],
    /// Its ground's pixels across and down.
    sizes: [[f32; 4]; 2],
}

struct Moved {
    drift: Arc<Drift>,
    group: BindGroup,
}

struct Uploaded {
    picture: Arc<Picture>,
    codes: [TextureView; SHEETS],
    placed: Buffer,
    /// The colours change with the look, and the pixels don't.
    group: (Theme, BindGroup),
}

pub struct Clouds {
    module: ShaderModule,
    views: Rc<Views>,
    layout: BindGroupLayout,
    moved_layout: BindGroupLayout,
    /// For one picture, and for one on its way to the next, which takes Windows longer to get ready.
    pipelines: HashMap<(TextureFormat, bool), RenderPipeline>,
    /// Those being made on a thread of their own.
    coming: HashMap<TextureFormat, Receiver<RenderPipeline>>,
    waited: bool,
    /// Those already uploaded, so a loop uploads each of its pictures once.
    uploaded: Vec<Uploaded>,
    moved: Vec<Moved>,
}

impl Clouds {
    pub fn new(device: &Device, views: &Rc<Views>) -> Self {
        let source = ShaderSource::Wgsl(include_str!("clouds.wgsl").into());
        let texture = |binding, sample_type| BindGroupLayoutEntry {
            binding,
            visibility: ShaderStages::FRAGMENT,
            ty: BindingType::Texture { sample_type, view_dimension: TextureViewDimension::D2, multisampled: false },
            count: None,
        };
        let mut entries: Vec<_> = (0..SHEETS as u32).map(|i| texture(i, TextureSampleType::Uint)).collect();
        entries.push(texture(SHEETS as u32, TextureSampleType::Float { filterable: false }));
        let uniform = |binding| BindGroupLayoutEntry {
            binding,
            visibility: ShaderStages::FRAGMENT,
            ty: BindingType::Buffer { ty: BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        entries.push(uniform(SHEETS as u32 + 1));
        let moved = [0, 1].map(|i| texture(i, TextureSampleType::Float { filterable: false }));
        Self {
            module: device.create_shader_module(ShaderModuleDescriptor { label: Some("clouds"), source }),
            views: views.clone(),
            layout: device.create_bind_group_layout(&BindGroupLayoutDescriptor { label: Some("clouds"), entries: &entries }),
            moved_layout: device.create_bind_group_layout(&BindGroupLayoutDescriptor { label: Some("cloud movement"), entries: &[moved[0], moved[1], uniform(2)] }),
            pipelines: HashMap::new(),
            coming: HashMap::new(),
            waited: false,
            uploaded: Vec::new(),
            moved: Vec::new(),
        }
    }

    pub fn prepare(&mut self, device: &Device, queue: &Queue, shown: Option<Shown<'_>>, theme: Theme) {
        // One nothing else holds has been replaced, or has left the loop.
        self.uploaded.retain(|u| Arc::strong_count(&u.picture) > 1);
        self.moved.retain(|m| Arc::strong_count(&m.drift) > 1);
        let Some(shown) = shown else { return };
        self.hold(device, queue, shown.picture, theme);
        let Some(Onward { to, drift, .. }) = shown.onward else { return };
        self.hold(device, queue, to, theme);
        if !self.moved.iter().any(|m| Arc::ptr_eq(&m.drift, drift)) {
            let group = movement(device, queue, &self.moved_layout, drift);
            self.moved.push(Moved { drift: drift.clone(), group });
        }
    }

    /// Uploads a picture that isn't there yet.
    fn hold(&mut self, device: &Device, queue: &Queue, picture: &Arc<Picture>, theme: Theme) {
        let kind = picture.plan.kind;
        if let Some(there) = self.uploaded.iter_mut().find(|u| Arc::ptr_eq(&u.picture, picture)) {
            if there.group.0 != theme {
                there.group = (theme, group(device, queue, &self.layout, &there.codes, &there.placed, kind, theme));
            }
            return;
        }
        let (sheets, placed) = arrange(picture);
        let codes = sheets.map(|sheet| match sheet {
            Some(sheet) => upload(device, queue, sheet),
            None => texture(device, queue, TextureFormat::R8Uint, [1, 1], &[&[0]]),
        });
        let placed = device.create_buffer_init(&rune_gpu::util::BufferInitDescriptor { label: Some("clouds"), contents: bytemuck::bytes_of(&placed), usage: BufferUsages::UNIFORM });
        let group = (theme, group(device, queue, &self.layout, &codes, &placed, kind, theme));
        self.uploaded.push(Uploaded { picture: picture.clone(), codes, placed, group });
    }

    pub fn pipeline(&mut self, device: &Device, format: TextureFormat, shown: Option<Shown<'_>>) {
        let Some(shown) = shown else { return };
        let (view, one) = (Some(&self.views.layout), Some(&self.layout));
        self.pipelines.entry((format, false)).or_insert_with(|| timed("clouds", || build(device, &self.module, format, "clouds_fs", &[view, one])));
        if shown.onward.is_some() && !self.pipelines.contains_key(&(format, true)) {
            // A phone can take seconds, and would freeze meanwhile. Until it's done the clouds go from picture to picture.
            let coming = self.coming.entry(format).or_insert_with(|| {
                let (tell, made) = mpsc::channel();
                let (device, module) = (device.clone(), self.module.clone());
                let layouts = [&self.views.layout, &self.layout, &self.layout, &self.moved_layout].map(Clone::clone);
                std::thread::spawn(move || {
                    let layouts = layouts.each_ref().map(Some);
                    tell.send(timed("moving clouds", || build(&device, &module, format, "between_fs", &layouts))).ok();
                });
                made
            });
            // Most computers are done at once, and a picture made without a window has to have it.
            let patience = Duration::from_millis(if rune::is_headless() { 60_000 } else if self.waited { 0 } else { 100 });
            self.waited = true;
            if let Ok(made) = coming.recv_timeout(patience) {
                self.pipelines.insert((format, true), made);
                self.coming.remove(&format);
            }
        }
    }

    pub fn draw(&self, pass: &mut RenderPass<'_>, format: TextureFormat, scene: &Scene<'_>, base: &View) {
        const STRIPES: f64 = 9.0;
        let group = |picture: &Arc<Picture>| self.uploaded.iter().find(|u| Arc::ptr_eq(&u.picture, picture)).map(|u| &u.group.1);
        let Some(shown) = scene.clouds else { return };
        let Some(first) = group(shown.picture) else { return };
        let onward = shown.onward.filter(|_| self.pipelines.contains_key(&(format, true)));
        let next = onward.and_then(|on| Some((group(on.to)?, &self.moved.iter().find(|m| Arc::ptr_eq(&m.drift, on.drift))?.group, on.share)));
        let center = scene.camera.center;
        let mut view = CloudView {
            center: base.center,
            scale: base.scale,
            encoded: base.encoded,
            slot: base.slot,
            target_size: base.target_size,
            origin: [ORIGIN.lon() as f32, ((0.5 - ORIGIN.y) * std::f64::consts::TAU) as f32],
            solid: scene.cloud_opacity,
            ink: opaque(scene.theme.paint().ink),
            ..CloudView::default()
        };
        let apart = STRIPES * scene.density as f64;
        // The stripes stay with the ground as the map moves.
        view.stripes = [apart as f32, ((center.x + center.y) * base.scale as f64).rem_euclid(apart) as f32];
        pass.set_pipeline(&self.pipelines[&(format, next.is_some())]);
        drew("clouds");
        pass.set_bind_group(1, first, &[]);
        if let Some((second, moved, share)) = next {
            view.share = share;
            pass.set_bind_group(2, second, &[]);
            pass.set_bind_group(3, moved, &[]);
        }
        self.views.tell(pass, &view);
        pass.draw(0..4, 0..1);
    }
}

fn build(device: &Device, module: &ShaderModule, format: TextureFormat, name: &str, layouts: &[Option<&BindGroupLayout>]) -> RenderPipeline {
    let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor { label: Some("clouds"), bind_group_layouts: layouts, immediate_size: 0 });
    device.create_render_pipeline(&RenderPipelineDescriptor {
        label: Some("clouds"),
        layout: Some(&layout),
        vertex: VertexState { module, entry_point: Some("clouds_vs"), compilation_options: Default::default(), buffers: &[] },
        fragment: Some(FragmentState {
            module,
            entry_point: Some(name),
            compilation_options: Default::default(),
            targets: &[Some(ColorTargetState { format, blend: Some(BlendState::ALPHA_BLENDING), write_mask: ColorWrites::ALL })],
        }),
        primitive: PrimitiveState { topology: PrimitiveTopology::TriangleStrip, ..Default::default() },
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// Each satellite's layers in the order the shader has them, and where they lie.
fn arrange(picture: &Picture) -> ([Option<&Sheet>; SHEETS], Placed) {
    let (mut sheets, mut placed) = ([None; SHEETS], Placed::default());
    for (l, layer) in LAYERS.into_iter().enumerate() {
        for (bird, sheet) in picture.sheets.iter().filter(|s| s.layer == layer).take(2).enumerate() {
            let i = bird * LAYERS.len() + l;
            sheets[i] = Some(sheet);
            (placed.kinds[bird], placed.places[i]) = place(sheet.ground);
        }
    }
    placed.kinds[2] = match picture.plan.kind {
        Kind::Infrared | Kind::WaterVapor => 0.0,
        Kind::Visible => 1.0,
        Kind::StormTops => 2.0,
        Kind::TrueColor => 3.0,
    };
    let [x, y, z] = picture.sun().map(|v| v as f32);
    placed.sun = [x, y, z, 0.0];
    (sheets, placed)
}

/// What kind of ground it is to the shader, and where it lies.
fn place(ground: Ground) -> (f32, [f32; 4]) {
    match ground {
        Ground::Sky(w) => {
            let [x, y] = w.corner();
            (1.0, [w.bird.lon(), x, y, 1.0 / w.step()].map(|v| v as f32))
        }
        Ground::Map(f) => {
            let ([x, y], [w, h]) = (f.area.min.local(), [f.area.max.x - f.area.min.x, f.area.max.y - f.area.min.y]);
            (2.0, [x, y, (f.cols as f64 / w) as f32, (f.rows as f64 / h) as f32])
        }
    }
}

fn movement(device: &Device, queue: &Queue, layout: &BindGroupLayout, drift: &Drift) -> BindGroup {
    let mut flowing = Flowing::default();
    for (i, flow) in drift.flows.iter().take(2).enumerate() {
        let [cols, rows] = flow.ground.size().map(|s| s as f32);
        (flowing.places[i], flowing.sizes[i]) = (place(flow.ground).1, [cols, rows, 0.0, 0.0]);
    }
    let moves = [0, 1].map(|i| match drift.flows.get(i) {
        Some(flow) => texture(device, queue, TextureFormat::Rg32Float, [flow.cols, flow.rows], &[cast_slice(&flow.moves)]),
        None => texture(device, queue, TextureFormat::Rg32Float, [1, 1], &[&[0; 8]]),
    });
    let flowing = device.create_buffer_init(&rune_gpu::util::BufferInitDescriptor { label: Some("cloud movement"), contents: bytemuck::bytes_of(&flowing), usage: BufferUsages::UNIFORM });
    let entries = [BindingResource::TextureView(&moves[0]), BindingResource::TextureView(&moves[1]), flowing.as_entire_binding()];
    let entries: Vec<_> = entries.into_iter().enumerate().map(|(i, resource)| BindGroupEntry { binding: i as u32, resource }).collect();
    device.create_bind_group(&BindGroupDescriptor { label: Some("cloud movement"), layout, entries: &entries })
}

fn group(device: &Device, queue: &Queue, layout: &BindGroupLayout, codes: &[TextureView; SHEETS], placed: &Buffer, kind: Kind, theme: Theme) -> BindGroup {
    let colors = texture(device, queue, TextureFormat::Rgba8Unorm, [COLORS, ROWS], &[cast_slice(&kind.table(theme))]);
    let views = codes.iter().chain([&colors]).map(BindingResource::TextureView).chain([placed.as_entire_binding()]);
    let entries: Vec<_> = views.enumerate().map(|(i, resource)| BindGroupEntry { binding: i as u32, resource }).collect();
    device.create_bind_group(&BindGroupDescriptor { label: Some("clouds"), layout, entries: &entries })
}

fn upload(device: &Device, queue: &Queue, sheet: &Sheet) -> TextureView {
    let bytes = |codes: &'_ Codes| -> (TextureFormat, Vec<u8>) {
        match codes {
            Codes::Bytes(codes) => (TextureFormat::R8Uint, codes.clone()),
            Codes::Deep(codes) => (TextureFormat::R16Uint, cast_slice(codes).to_vec()),
            Codes::Pairs(codes) => (TextureFormat::Rg8Uint, cast_slice(codes).to_vec()),
        }
    };
    let size = sheet.ground.size();
    let levels = std::iter::once(&sheet.codes).chain(&sheet.smaller).map(bytes);
    // One too small to halve has fewer.
    let levels: Vec<_> = levels.take(size[0].max(size[1]).ilog2() as usize + 1).collect();
    texture(device, queue, levels[0].0, size, &levels.iter().map(|l| &l.1[..]).collect::<Vec<_>>())
}

/// A texture from its pixels at each level, each half the size of the last.
fn texture(device: &Device, queue: &Queue, format: TextureFormat, [width, height]: [usize; 2], levels: &[&[u8]]) -> TextureView {
    let size = |level: usize| Extent3d { width: (width >> level).max(1) as u32, height: (height >> level).max(1) as u32, depth_or_array_layers: 1 };
    let texture = device.create_texture(&TextureDescriptor {
        label: Some("clouds"),
        size: size(0),
        mip_level_count: levels.len() as u32,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format,
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (level, bytes) in levels.iter().enumerate() {
        let size = size(level);
        let layout = TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bytes.len() as u32 / size.height), rows_per_image: None };
        queue.write_texture(TexelCopyTextureInfo { mip_level: level as u32, ..texture.as_image_copy() }, bytes, layout, size);
    }
    texture.create_view(&Default::default())
}
