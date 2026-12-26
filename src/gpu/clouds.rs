//! Satellite clouds: a picture is uploaded once, as the satellite took it, and the shader lays it on
//! the map.

use super::*;
use crate::satellite::kind::Kind;
use crate::satellite::{Ground, Picture};

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
struct CloudView {
    center: [f32; 2],
    scale: f32,
    encoded: f32,
    slot: [f32; 4],
    target_size: [f32; 2],
    origin: [f32; 2],
    sheets: [[f32; 4]; 2],
    kinds: [f32; 4],
    ink: [f32; 4],
}

struct Uploaded {
    picture: Arc<Picture>,
    codes: [TextureView; 2],
    /// The colours change with the look, and the pixels don't.
    group: (Theme, BindGroup),
}

pub struct Clouds {
    module: ShaderModule,
    layout: BindGroupLayout,
    pipelines: HashMap<TextureFormat, RenderPipeline>,
    /// Those already uploaded, so a loop uploads each of its pictures once.
    uploaded: Vec<Uploaded>,
}

impl Clouds {
    pub fn new(device: &Device) -> Self {
        let source = ShaderSource::Wgsl(include_str!("clouds.wgsl").into());
        let texture = |binding, sample_type| BindGroupLayoutEntry {
            binding,
            visibility: ShaderStages::FRAGMENT,
            ty: BindingType::Texture { sample_type, view_dimension: TextureViewDimension::D2, multisampled: false },
            count: None,
        };
        let entries = [texture(0, TextureSampleType::Uint), texture(1, TextureSampleType::Uint), texture(2, TextureSampleType::Float { filterable: false })];
        Self {
            module: device.create_shader_module(ShaderModuleDescriptor { label: Some("clouds"), source }),
            layout: device.create_bind_group_layout(&BindGroupLayoutDescriptor { label: Some("clouds"), entries: &entries }),
            pipelines: HashMap::new(),
            uploaded: Vec::new(),
        }
    }

    pub fn prepare(&mut self, device: &Device, queue: &Queue, picture: Option<&Arc<Picture>>, theme: Theme) {
        // One nothing else holds has been replaced, or has left the loop.
        self.uploaded.retain(|u| Arc::strong_count(&u.picture) > 1);
        let Some(picture) = picture else { return };
        let kind = picture.plan.kind;
        if let Some(there) = self.uploaded.iter_mut().find(|u| Arc::ptr_eq(&u.picture, picture)) {
            if there.group.0 != theme {
                there.group = (theme, group(device, queue, &self.layout, &there.codes, kind, theme));
            }
            return;
        }
        let codes = [0, 1].map(|i| match picture.sheets.get(i) {
            Some(sheet) => texture(device, queue, TextureFormat::R8Uint, sheet.ground.size(), &sheet.codes),
            None => texture(device, queue, TextureFormat::R8Uint, [1, 1], &[0]),
        });
        let group = (theme, group(device, queue, &self.layout, &codes, kind, theme));
        self.uploaded.push(Uploaded { picture: picture.clone(), codes, group });
    }

    pub fn pipeline(&mut self, device: &Device, format: TextureFormat) {
        self.pipelines.entry(format).or_insert_with(|| {
            let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
                label: Some("clouds"),
                bind_group_layouts: &[Some(&self.layout)],
                immediate_size: size_of::<CloudView>() as u32,
            });
            device.create_render_pipeline(&RenderPipelineDescriptor {
                label: Some("clouds"),
                layout: Some(&layout),
                vertex: VertexState { module: &self.module, entry_point: Some("clouds_vs"), compilation_options: Default::default(), buffers: &[] },
                fragment: Some(FragmentState {
                    module: &self.module,
                    entry_point: Some("clouds_fs"),
                    compilation_options: Default::default(),
                    targets: &[Some(ColorTargetState { format, blend: Some(BlendState::ALPHA_BLENDING), write_mask: ColorWrites::ALL })],
                }),
                primitive: PrimitiveState { topology: PrimitiveTopology::TriangleStrip, ..Default::default() },
                depth_stencil: None,
                multisample: Default::default(),
                multiview_mask: None,
                cache: None,
            })
        });
    }

    pub fn draw(&self, pass: &mut RenderPass<'_>, format: TextureFormat, scene: &Scene<'_>, base: &View) {
        const STRIPES: f64 = 9.0;
        let Some(there) = scene.clouds.and_then(|picture| self.uploaded.iter().find(|u| Arc::ptr_eq(&u.picture, picture))) else { return };
        let center = scene.camera.center;
        let mut view = CloudView {
            center: base.center,
            scale: base.scale,
            encoded: base.encoded,
            slot: base.slot,
            target_size: base.target_size,
            origin: [ORIGIN.lon() as f32, ((0.5 - ORIGIN.y) * std::f64::consts::TAU) as f32],
            ink: opaque(scene.theme.paint().ink),
            ..CloudView::default()
        };
        for (i, sheet) in there.picture.sheets.iter().take(2).enumerate() {
            (view.kinds[i], view.sheets[i]) = match sheet.ground {
                Ground::Sky(w) => {
                    let [x, y] = w.corner();
                    (1.0, [w.bird.lon(), x, y, 1.0 / w.step()].map(|v| v as f32))
                }
                Ground::Map(f) => {
                    let [w, h] = [f.area.max.x - f.area.min.x, f.area.max.y - f.area.min.y];
                    (2.0, [center.x - f.area.min.x, center.y - f.area.min.y, f.cols as f64 / w, f.rows as f64 / h].map(|v| v as f32))
                }
            };
        }
        let apart = STRIPES * scene.density as f64;
        // The stripes stay with the ground as the map moves.
        (view.kinds[2], view.kinds[3]) = (apart as f32, ((center.x + center.y) * base.scale as f64).rem_euclid(apart) as f32);
        pass.set_pipeline(&self.pipelines[&format]);
        pass.set_bind_group(0, &there.group.1, &[]);
        pass.set_immediates(0, bytemuck::bytes_of(&view));
        pass.draw(0..4, 0..1);
    }
}

fn group(device: &Device, queue: &Queue, layout: &BindGroupLayout, codes: &[TextureView; 2], kind: Kind, theme: Theme) -> BindGroup {
    let colors = texture(device, queue, TextureFormat::Rgba8Unorm, [256, 1], cast_slice(&kind.table(theme)));
    let views = [&codes[0], &codes[1], &colors];
    let entries: [BindGroupEntry<'_>; 3] = std::array::from_fn(|i| BindGroupEntry { binding: i as u32, resource: BindingResource::TextureView(views[i]) });
    device.create_bind_group(&BindGroupDescriptor { label: Some("clouds"), layout, entries: &entries })
}

fn texture(device: &Device, queue: &Queue, format: TextureFormat, [width, height]: [usize; 2], bytes: &[u8]) -> TextureView {
    let size = Extent3d { width: width as u32, height: height as u32, depth_or_array_layers: 1 };
    let texture = device.create_texture(&TextureDescriptor {
        label: Some("clouds"),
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
