//! WebAssembly bridge: the browser writes a JSON request into the module's
//! memory, calls `e4c5_call`, and reads the JSON response back.
//! See `web/e4c5.js` for the JavaScript side.

use std::alloc::{alloc, dealloc, Layout};

#[no_mangle]
pub extern "C" fn e4c5_alloc(len: usize) -> *mut u8 {
    unsafe { alloc(Layout::from_size_align(len.max(1), 1).unwrap()) }
}

/// # Safety
/// `ptr` must come from `e4c5_alloc` (or a response) with the same `len`.
#[no_mangle]
pub unsafe extern "C" fn e4c5_free(ptr: *mut u8, len: usize) {
    dealloc(ptr, Layout::from_size_align(len.max(1), 1).unwrap());
}

/// Handles a request; returns (ptr << 32 | len) of the response bytes.
///
/// # Safety
/// `ptr`/`len` must describe a valid UTF-8 buffer allocated with `e4c5_alloc`.
#[no_mangle]
pub unsafe extern "C" fn e4c5_call(ptr: *const u8, len: usize) -> u64 {
    let req = std::str::from_utf8(std::slice::from_raw_parts(ptr, len)).unwrap_or("");
    let resp = crate::api::handle(req).into_bytes();
    let out = e4c5_alloc(resp.len());
    std::ptr::copy_nonoverlapping(resp.as_ptr(), out, resp.len());
    ((out as u64) << 32) | resp.len() as u64
}
