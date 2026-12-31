//! Only native voice handlers can enter here. They supply the app-private directory.
use std::ffi::{CStr, CString, c_char};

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
