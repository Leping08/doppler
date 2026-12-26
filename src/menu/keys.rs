//! Keeps the menus from taking keys that have no ⌘.
//!
//! AppKit offers every key to the menus before the window, and an item takes its own even while
//! it's grey. A plain "d" beside an item would then never reach a text field, and would break off
//! an accent being composed. So the menus only show these keys: the window gets them first, and
//! its fields and `on_key` do what they always have.

use crate::command::Command;

#[cfg(target_os = "macos")]
mod platform {
    use std::ffi::c_void;
    use std::ptr::null_mut;

    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2::{Encoding, RefEncode, class, msg_send, sel};

    /// `NSEventMaskKeyDown`.
    const KEY_DOWN: u64 = 1 << 10;
    /// `NSEventModifierFlagCommand` and `NSEventModifierFlagControl`.
    const COMMAND: usize = 1 << 20;
    const CONTROL: usize = 1 << 18;
    /// `NSEventModifierFlagFunction`: the Globe key.
    const FUNCTION: usize = 1 << 23;
    /// Shift, Control, Option and Command.
    const OTHERS: usize = 0b1111 << 17;

    /// An Objective-C block that captures nothing, laid out as the block ABI has it.
    #[repr(C)]
    struct Block {
        isa: *const c_void,
        flags: i32,
        reserved: i32,
        invoke: unsafe extern "C-unwind" fn(*const Block, *mut AnyObject) -> *mut AnyObject,
        descriptor: &'static Descriptor,
    }

    #[repr(C)]
    struct Descriptor {
        reserved: usize,
        size: usize,
    }

    // SAFETY: `Block` has the layout of an Objective-C block.
    unsafe impl RefEncode for Block {
        const ENCODING_REF: Encoding = Encoding::Block;
    }

    // SAFETY: it's never written to, and points only at statics.
    unsafe impl Sync for Block {}

    unsafe extern "C" {
        static _NSConcreteGlobalBlock: [*const c_void; 32];
    }

    static SEND_ON: Block = Block {
        isa: (&raw const _NSConcreteGlobalBlock).cast(),
        // `BLOCK_IS_GLOBAL`: copying and releasing it do nothing.
        flags: 1 << 28,
        reserved: 0,
        invoke: send_on,
        descriptor: &Descriptor { reserved: 0, size: size_of::<Block>() },
    };

    /// The first character of the key pressed.
    unsafe fn key(event: *mut AnyObject) -> Option<u16> {
        // SAFETY: the caller has a live key event, whose text lives as long as it.
        unsafe {
            let text: *mut AnyObject = msg_send![event, charactersIgnoringModifiers];
            if text.is_null() {
                return None;
            }
            let length: usize = msg_send![text, length];
            (length > 0).then(|| msg_send![text, characterAtIndex: 0usize])
        }
    }

    /// Hands a plain key straight to its window, and lets AppKit have any other. Panels, such as
    /// the system's alerts, keep AppKit's own handling.
    unsafe extern "C-unwind" fn send_on(_: *const Block, event: *mut AnyObject) -> *mut AnyObject {
        // SAFETY: AppKit calls this on the main thread with a live key event.
        unsafe {
            let flags: usize = msg_send![event, modifierFlags];
            let window: *mut AnyObject = msg_send![event, window];
            // Our own F would take the system's shortcut for full screen, so this stands in for it.
            if flags & FUNCTION != 0 && flags & OTHERS == 0 && !window.is_null() && key(event).is_some_and(|key| key == u16::from(b'f')) {
                let again: bool = msg_send![event, isARepeat];
                if !again {
                    let () = msg_send![window, performSelector: sel!(toggleFullScreen:), withObject: null_mut::<AnyObject>(), afterDelay: 0.0f64];
                }
                return null_mut();
            }
            if flags & (COMMAND | CONTROL) != 0 || flags & FUNCTION != 0 && key(event).is_some_and(super::is_systems) || window.is_null() {
                return event;
            }
            let panel: bool = msg_send![window, isKindOfClass: class!(NSPanel)];
            if panel {
                return event;
            }
            let () = msg_send![window, sendEvent: event];
        }
        null_mut()
    }

    /// Call on the main thread. Lasts until the app quits.
    pub fn leave_to_window() {
        // SAFETY: the mask and block are what the method takes, and the block is static.
        let monitor: Option<Retained<AnyObject>> =
            unsafe { msg_send![class!(NSEvent), addLocalMonitorForEventsMatchingMask: KEY_DOWN, handler: &SEND_ON] };
        std::mem::forget(monitor);
    }
}

#[cfg(not(target_os = "macos"))]
mod platform {
    pub fn leave_to_window() {}
}

/// Whether a key pressed with the Globe key is for AppKit, such as A for the Dock. Arrows, F1 and the
/// like say Globe is down even when it isn't. A key our menus have would run its item there, so it
/// goes to the window, where a text field can have it.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn is_systems(key: u16) -> bool {
    let ours = || char::from_u32(key.into()).is_some_and(|c| Command::for_key(&c.to_lowercase().to_string()).is_some());
    !(0xf700..=0xf8ff).contains(&key) && !ours()
}

pub use platform::leave_to_window;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globe_shortcuts_are_the_systems_unless_our_menus_would_take_them() {
        for key in [';', '/', '\''] {
            assert!(is_systems(key as u16), "{key}");
        }
        for key in ['n', 'N', 'c', 'B', 'e', 'q', '0', ' '] {
            assert!(!is_systems(key as u16), "{key}");
        }
        // The left arrow, F1 and page up.
        for key in [0xf702, 0xf704, 0xf72c] {
            assert!(!is_systems(key));
        }
    }
}
