//! Hands large blocks of memory straight back to macOS once they're done with.
//!
//! Its own allocator holds on to freed ones in case they're wanted again. Playing a world forecast frees dozens of 26 MB a
//! minute, and left it holding 2 GB until Doppler quit.

use std::alloc::{GlobalAlloc, Layout, System};
use std::ptr::null_mut;

pub struct Memory;

/// Smaller blocks are for the system's allocator, which is quicker at them.
const LARGE: usize = 2 << 20;

/// Whether a block gets pages of its own. They start on a multiple of 4096 bytes at least.
fn is_large(layout: &Layout) -> bool {
    layout.size() >= LARGE && layout.align() <= 4096
}

// SAFETY: a block's layout says who it came from, so it always goes back there. Pages of their own are zero to begin with,
// belong to nobody else and stay put until they're given back.
unsafe impl GlobalAlloc for Memory {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if !is_large(&layout) {
            return unsafe { System.alloc(layout) };
        }
        let pages = unsafe { libc::mmap(null_mut(), layout.size(), libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANON, -1, 0) };
        if pages == libc::MAP_FAILED { null_mut() } else { pages.cast() }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        unsafe { if is_large(&layout) { self.alloc(layout) } else { System.alloc_zeroed(layout) } }
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        if is_large(&layout) {
            unsafe { libc::munmap(block.cast(), layout.size()) };
        } else {
            unsafe { System.dealloc(block, layout) };
        }
    }

    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: the caller sees to it that the new size is a valid one.
        let new = unsafe { Layout::from_size_align_unchecked(size, layout.align()) };
        if !is_large(&layout) && !is_large(&new) {
            return unsafe { System.realloc(block, layout, size) };
        }
        let moved = unsafe { self.alloc(new) };
        if !moved.is_null() {
            unsafe {
                block.copy_to_nonoverlapping(moved, layout.size().min(size));
                self.dealloc(block, layout);
            }
        }
        moved
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_keeps_what_it_holds_as_it_grows_and_shrinks() {
        let mut list: Vec<u32> = Vec::new();
        list.extend(0..3_000_000);
        assert!(list.iter().copied().eq(0..3_000_000));
        list.truncate(1000);
        list.shrink_to_fit();
        assert!(list.iter().copied().eq(0..1000));
        assert!(vec![0u8; 3 * LARGE].iter().all(|byte| *byte == 0));
    }

    #[test]
    fn a_large_block_that_needs_wide_spacing_is_left_to_the_system() {
        let wide = Layout::from_size_align(LARGE, 1 << 16).unwrap();
        assert!(!is_large(&wide) && is_large(&Layout::from_size_align(LARGE, 16).unwrap()));
    }
}
