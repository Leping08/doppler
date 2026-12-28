//! The home screen's widgets, whose other half is `Widgets.kt`. Android runs them without the app and its screen, so nothing here
//! may count on either.

use std::ffi::c_void;
use std::panic::catch_unwind;

use rune_core::android_ffi::{JNIEnv, jbyteArray};
use serde::Deserialize;

/// Where Android keeps the app's files, which comes with every question. With its screen up, Rune asks for that itself.
#[derive(Deserialize)]
struct Folders {
    files: String,
    cache: String,
}

/// Takes a question in JSON and gives the answer's bytes, or none if anything went wrong. [`crate::widgets::answer`] has both.
///
/// # Safety
///
/// Java calls it, with an array of its own.
#[unsafe(no_mangle)]
pub unsafe extern "system" fn Java_dev_doppler_Widgets_ask(env: *mut JNIEnv, _this: *mut c_void, question: jbyteArray) -> jbyteArray {
    let question = unsafe { read(env, question) };
    // Nothing may unwind into Java.
    let answer = catch_unwind(|| {
        let question = question?;
        let folders: Folders = serde_json::from_slice(&question).ok()?;
        rune::android::set_app_dirs(folders.files, folders.cache).then(|| crate::widgets::answer(&question))
    });
    unsafe { write(env, &answer.ok().flatten().unwrap_or_default()) }
}

unsafe fn read(env: *mut JNIEnv, array: jbyteArray) -> Option<Vec<u8>> {
    unsafe {
        let java = &**env;
        let mut bytes = vec![0; usize::try_from(java.GetArrayLength?(env, array)).ok()?];
        java.GetByteArrayRegion?(env, array, 0, bytes.len() as i32, bytes.as_mut_ptr().cast());
        Some(bytes)
    }
}

/// Without room for it Java gets null, and has an error of its own waiting.
unsafe fn write(env: *mut JNIEnv, bytes: &[u8]) -> jbyteArray {
    let made = || unsafe {
        let java = &**env;
        let array = java.NewByteArray?(env, i32::try_from(bytes.len()).ok()?);
        if !array.is_null() {
            java.SetByteArrayRegion?(env, array, 0, bytes.len() as i32, bytes.as_ptr().cast());
        }
        Some(array)
    };
    made().unwrap_or(std::ptr::null_mut())
}
