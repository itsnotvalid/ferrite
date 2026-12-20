// SPDX-License-Identifier: LicenseRef-MITNC-1.0
// Copyright (c) 2026 James Ng
//
// Zero-dependency POSIX `dlopen` / `dlsym` dynamic loader so `ferrite-linux` compiles
// without requiring `-dev` C header packages at build time and binds directly to runtime
// SONAMEs (`libgtk-4.so.1`, `libgstreamer-1.0.so.0`, `libgstapp-1.0.so.0`, `libcurl.so.4`).

#![cfg(target_os = "linux")]

use std::ffi::{c_char, c_int, c_void, CStr, CString};

const RTLD_NOW: c_int = 2;
const RTLD_GLOBAL: c_int = 0x100;

extern "C" {
    fn dlopen(filename: *const c_char, flags: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> c_int;
    fn dlerror() -> *const c_char;
}

pub struct SharedLib {
    handle: *mut c_void,
    name: String,
}

unsafe impl Send for SharedLib {}
unsafe impl Sync for SharedLib {}

impl SharedLib {
    pub fn open_any(candidates: &[&str]) -> Result<Self, String> {
        let mut last_err = String::new();
        for &soname in candidates {
            let cs = CString::new(soname).unwrap();
            let handle = unsafe { dlopen(cs.as_ptr(), RTLD_NOW | RTLD_GLOBAL) };
            if !handle.is_null() {
                return Ok(Self {
                    handle,
                    name: soname.to_string(),
                });
            }
            unsafe {
                let err_ptr = dlerror();
                if !err_ptr.is_null() {
                    last_err = CStr::from_ptr(err_ptr).to_string_lossy().into_owned();
                }
            }
        }
        Err(format!(
            "Unable to load shared library {:?}: {}",
            candidates, last_err
        ))
    }

    pub unsafe fn sym<T: Copy>(&self, symbol: &str) -> Result<T, String> {
        let cs = CString::new(symbol).unwrap();
        let raw = dlsym(self.handle, cs.as_ptr());
        if raw.is_null() {
            return Err(format!("Missing symbol `{}` in `{}`", symbol, self.name));
        }
        debug_assert_eq!(std::mem::size_of::<T>(), std::mem::size_of::<*mut c_void>());
        Ok(std::mem::transmute_copy(&raw))
    }
}

impl Drop for SharedLib {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                dlclose(self.handle);
            }
        }
    }
}
