//! Only native voice handlers can enter here. They supply the app-private directory.
use std::ffi::{CStr, CString, c_char};

// A single owned WAV per phrase, never a WebView payload. The caller copies
// the buffer or retains it until playback ends and then releases it once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cmb_voice_render(input: *const c_char, directory: *const c_char, len: *mut usize) -> *mut u8 {
    if len.is_null() { return std::ptr::null_mut(); }
    unsafe { *len = 0; }
    if input.is_null() || directory.is_null() { return std::ptr::null_mut(); }
    #[cfg(all(feature = "speech-packs", cmb_tts))]
    {
        let result = std::panic::catch_unwind(|| {
            let data = unsafe { CStr::from_ptr(input) }.to_bytes();
            let path = unsafe { CStr::from_ptr(directory) }.to_str().ok()?;
            if data.len() > 4096 || path.len() > 4096 || !path.starts_with('/') { return None; }
            let request = serde_json::from_slice(data).ok()?;
            super::voice_packs::audio(request, std::path::Path::new(path)).ok()
        });
        if let Ok(Some(bytes)) = result {
            unsafe { *len = bytes.len(); }
            return Box::into_raw(bytes.into_boxed_slice()).cast();
        }
    }
    std::ptr::null_mut()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn cmb_voice_free(bytes: *mut u8, len: usize) {
    if !bytes.is_null() {
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(bytes, len)) });
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn cmb_voice_call(input: *const c_char, directory: *const c_char) -> *mut c_char {
    let result = std::panic::catch_unwind(|| {
        if input.is_null() || directory.is_null() {
            return None;
        }
        let data = unsafe { CStr::from_ptr(input) }.to_bytes();
        let path = unsafe { CStr::from_ptr(directory) }.to_str().ok()?;
        if data.len() > 2_561_024 || path.len() > 4096 || !path.starts_with('/') {
            return None;
        }
        #[cfg(feature = "speech-packs")]
        if let Ok(command) = serde_json::from_slice::<super::voice_packs::Request>(data) {
            return Some(super::voice_packs::call(command, std::path::Path::new(path)));
        }
        Some(serde_json::json!({"state":"unavailable"}))
    });
    let json = result.ok().flatten().unwrap_or_else(|| serde_json::json!({"state":"error"}));
    CString::new(json.to_string()).unwrap().into_raw()
}
