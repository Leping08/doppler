//! What each drawing is told, such as where the camera is and which colour to use. It's all written into small buffers
//! that every shader reads its own part of.
//!
//! Immediates would do without the buffers, but Rune doesn't offer them on Android.

use std::cell::RefCell;
use std::rc::Rc;

use rune_gpu::{BufferBinding, BufferDescriptor, BufferSize};

use super::*;

/// Where every shader finds what it's told. Its pictures come in the groups after.
pub const GROUP: u32 = 0;
/// The most a drawing is told, in bytes.
pub const MOST: u32 = 128;
/// How many drawings a buffer has room for.
const DRAWINGS: u32 = 256;

pub struct Views {
    device: Device,
    pub layout: BindGroupLayout,
    /// From one drawing's part to the next. Some phones only read from every 256th byte.
    step: u32,
    written: RefCell<Written>,
}

#[derive(Default)]
struct Written {
    /// Everything told this frame, a step for each drawing.
    bytes: Vec<u8>,
    /// Kept from one frame to the next, and added to when a frame needs more.
    buffers: Vec<(Buffer, BindGroup)>,
}

impl Views {
    pub fn new(device: &Device) -> Rc<Self> {
        let layout = device.create_bind_group_layout(&BindGroupLayoutDescriptor {
            label: Some("view"),
            entries: &[BindGroupLayoutEntry {
                binding: 0,
                visibility: ShaderStages::VERTEX_FRAGMENT,
                ty: BindingType::Buffer { ty: BufferBindingType::Uniform, has_dynamic_offset: true, min_binding_size: BufferSize::new(MOST as u64) },
                count: None,
            }],
        });
        Rc::new(Self { device: device.clone(), layout, step: step(device.limits().min_uniform_buffer_offset_alignment), written: Default::default() })
    }

    /// Tells the next drawings `view`, in place of what the last were told.
    pub fn tell<T: Pod>(&self, pass: &mut RenderPass<'_>, view: &T) {
        const { assert!(size_of::<T>() <= MOST as usize) };
        let written = &mut *self.written.borrow_mut();
        let (buffer, offset) = place(written.bytes.len(), self.step);
        written.bytes.extend_from_slice(bytemuck::bytes_of(view));
        written.bytes.resize(written.bytes.len().next_multiple_of(self.step as usize), 0);
        if buffer == written.buffers.len() {
            written.buffers.push(self.another());
        }
        pass.set_bind_group(GROUP, &written.buffers[buffer].1, &[offset]);
    }

    /// Hands over everything told since the last time. The graphics card has it before it draws any of it.
    pub fn send(&self, queue: &Queue) {
        let written = &mut *self.written.borrow_mut();
        for (part, (buffer, _)) in written.bytes.chunks((self.step * DRAWINGS) as usize).zip(&written.buffers) {
            queue.write_buffer(buffer, 0, part);
        }
        written.bytes.clear();
    }

    fn another(&self) -> (Buffer, BindGroup) {
        let descriptor = BufferDescriptor { label: Some("view"), size: (self.step * DRAWINGS) as u64, usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST, mapped_at_creation: false };
        let buffer = self.device.create_buffer(&descriptor);
        let part = BufferBinding { buffer: &buffer, offset: 0, size: BufferSize::new(MOST as u64) };
        let entries = [BindGroupEntry { binding: 0, resource: BindingResource::Buffer(part) }];
        let group = self.device.create_bind_group(&BindGroupDescriptor { label: Some("view"), layout: &self.layout, entries: &entries });
        (buffer, group)
    }
}

fn step(alignment: u32) -> u32 {
    MOST.next_multiple_of(alignment.max(1))
}

/// Which buffer comes after so many bytes, and where in it.
fn place(bytes: usize, step: u32) -> (usize, u32) {
    let whole = (step * DRAWINGS) as usize;
    (bytes / whole, (bytes % whole) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_drawing_starts_where_the_weakest_phone_can_read() {
        for alignment in [1, 16, 64, 128, 256] {
            let step = step(alignment);
            assert!(step >= MOST && step.is_multiple_of(alignment), "{alignment}");
        }
    }

    #[test]
    fn a_full_buffer_is_followed_by_another() {
        let step = step(256);
        assert_eq!(place(0, step), (0, 0));
        assert_eq!(place((step * (DRAWINGS - 1)) as usize, step), (0, step * (DRAWINGS - 1)));
        assert_eq!(place((step * DRAWINGS) as usize, step), (1, 0));
    }
}
