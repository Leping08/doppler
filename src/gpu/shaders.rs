//! The map's shaders, and what each of their pipelines is given. `tools/shaders` reads this as well, to translate them for Windows.

use rune_gpu::{
    BindGroupLayoutEntry, BindingType, BufferBindingType, BufferSize, Device, SamplerBindingType, ShaderModule, ShaderModuleDescriptor, ShaderSource, ShaderStages,
    TextureSampleType, TextureViewDimension,
};

pub struct Shader {
    pub name: &'static str,
    pub source: &'static str,
    /// Everything its pipelines may be given, group by group.
    pub groups: &'static [&'static [BindGroupLayoutEntry]],
    /// Its pipelines, and how many of the groups each is given. One starts at `{name}_vs` and `{name}_fs`, which no other may
    /// share: Direct3D numbers what a shader reads by everything its pipeline is given.
    pub pipelines: &'static [(&'static str, usize)],
}

pub static MAP: Shader = Shader {
    name: "map",
    source: include_str!("../map.wgsl"),
    groups: &[VIEW, RADAR],
    pipelines: &[("fill", 1), ("line", 1), ("radar", 2), ("national", 2), ("rainfall", 2), ("sun", 1)],
};
pub static GROUND: Shader = Shader {
    name: "ground",
    source: include_str!("../ground.wgsl"),
    groups: &[VIEW, PICTURE],
    pipelines: &[("shape", 1), ("line", 1), ("flat", 1), ("photo", 2), ("roads", 2)],
};
/// The clouds between two pictures are given both, and how they moved.
pub static CLOUDS: Shader = Shader {
    name: "clouds",
    source: include_str!("clouds.wgsl"),
    groups: &[VIEW, SHEETS, SHEETS, MOVEMENT],
    pipelines: &[("clouds", 2), ("between", 4)],
};
pub static FORECAST: Shader = Shader { name: "forecast", source: include_str!("forecast.wgsl"), groups: &[VIEW, CELLS], pipelines: &[("forecast", 2)] };

/// The most a drawing is told, in bytes.
pub const MOST_TOLD: u32 = 128;

/// What each drawing is told, which every pipeline is given first.
pub const VIEW: &[BindGroupLayoutEntry] = &[BindGroupLayoutEntry {
    binding: 0,
    visibility: ShaderStages::VERTEX_FRAGMENT,
    ty: BindingType::Buffer { ty: BufferBindingType::Uniform, has_dynamic_offset: true, min_binding_size: BufferSize::new(MOST_TOLD as u64) },
    count: None,
}];
/// Bins, their colours, and their folds or a grid's index.
const RADAR: &[BindGroupLayoutEntry] = &[texture(0, TextureSampleType::Uint), texture(1, EXACT), texture(2, TextureSampleType::Sint)];
/// A photo, or the picture of roads.
const PICTURE: &[BindGroupLayoutEntry] = &[texture(0, TextureSampleType::Float { filterable: true }), entry(1, BindingType::Sampler(SamplerBindingType::Filtering))];
/// Three sheets from each of two satellites, their colours, and where they lie.
const SHEETS: &[BindGroupLayoutEntry] = &[
    texture(0, TextureSampleType::Uint),
    texture(1, TextureSampleType::Uint),
    texture(2, TextureSampleType::Uint),
    texture(3, TextureSampleType::Uint),
    texture(4, TextureSampleType::Uint),
    texture(5, TextureSampleType::Uint),
    texture(6, EXACT),
    uniform(7),
];
/// How far each satellite's clouds went, and where that was measured.
const MOVEMENT: &[BindGroupLayoutEntry] = &[texture(0, EXACT), texture(1, EXACT), uniform(2)];
/// A forecast's cells, their colours, the wind's bearings and the smoothed cells its lines follow.
const CELLS: &[BindGroupLayoutEntry] = &[texture(0, TextureSampleType::Uint), texture(1, EXACT), texture(2, TextureSampleType::Uint), texture(3, EXACT)];

/// Read pixel by pixel, never between them.
const EXACT: TextureSampleType = TextureSampleType::Float { filterable: false };

const fn entry(binding: u32, ty: BindingType) -> BindGroupLayoutEntry {
    BindGroupLayoutEntry { binding, visibility: ShaderStages::FRAGMENT, ty, count: None }
}

const fn texture(binding: u32, sample_type: TextureSampleType) -> BindGroupLayoutEntry {
    entry(binding, BindingType::Texture { sample_type, view_dimension: TextureViewDimension::D2, multisampled: false })
}

const fn uniform(binding: u32) -> BindGroupLayoutEntry {
    entry(binding, BindingType::Buffer { ty: BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None })
}

impl Shader {
    pub fn module(&self, device: &Device) -> ShaderModule {
        device.create_shader_module(ShaderModuleDescriptor { label: Some(self.name), source: ShaderSource::Wgsl(self.source.into()) })
    }

    /// How many of the groups a pipeline is given.
    pub fn given(&self, pipeline: &str) -> usize {
        self.pipelines.iter().find(|(name, _)| *name == pipeline).expect("every pipeline is listed above").1
    }
}
