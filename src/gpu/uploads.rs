//! What has been uploaded to the graphics card, so that nothing is twice.

use super::*;

/// Pictures of one kind on the graphics card, each beside what it was made from.
pub struct Uploads<T>(Vec<(Arc<T>, BindGroup)>);

impl<T> Default for Uploads<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> Uploads<T> {
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn find(&self, of: &Arc<T>) -> Option<&BindGroup> {
        self.0.iter().find(|(held, _)| Arc::ptr_eq(held, of)).map(|(_, group)| group)
    }

    pub fn has(&self, of: &Arc<T>) -> bool {
        self.find(of).is_some()
    }

    pub fn add(&mut self, of: &Arc<T>, group: BindGroup) {
        self.0.push((of.clone(), group));
    }

    /// One nothing else holds has been replaced, or has left the loop.
    pub fn drop_unheld(&mut self) {
        self.0.retain(|(held, _)| Arc::strong_count(held) > 1);
    }

    /// Makes room by dropping the oldest that isn't one of these.
    pub fn drop_oldest_but(&mut self, wanted: &[Option<&Arc<T>>]) {
        let is_wanted = |held: &Arc<T>| wanted.iter().flatten().any(|of| Arc::ptr_eq(held, of));
        if let Some(oldest) = self.0.iter().position(|(held, _)| !is_wanted(held)) {
            self.0.remove(oldest);
        }
    }
}

/// A texture from its pixels at each level, each half the size of the last.
pub fn texture(device: &Device, queue: &Queue, label: &str, format: TextureFormat, [width, height]: [usize; 2], levels: &[&[u8]]) -> TextureView {
    let size = |level: usize| Extent3d { width: (width >> level).max(1) as u32, height: (height >> level).max(1) as u32, depth_or_array_layers: 1 };
    let texture = device.create_texture(&TextureDescriptor {
        label: Some(label),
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
