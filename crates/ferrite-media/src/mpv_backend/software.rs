// SPDX-License-Identifier: LicenseRef-MITNC-1.0
//! Software output for clients that already own a presentation surface.
use super::{MpvRuntimeEngine, load_sym};
use std::{
    ffi::{c_int, c_void},
    ptr,
};

// mpv/render.h. All pointer arguments are borrowed for the duration of the call.
#[repr(C)]
struct Param(c_int, *mut c_void);
const END: Param = Param(0, ptr::null_mut());
type Create = unsafe extern "C" fn(*mut *mut c_void, *mut c_void, *mut Param) -> c_int;
type Update = unsafe extern "C" fn(*mut c_void) -> u64;
type Render = unsafe extern "C" fn(*mut c_void, *mut Param) -> c_int;
type Free = unsafe extern "C" fn(*mut c_void);

pub struct SoftwareRenderer<'a> {
    _engine: &'a MpvRuntimeEngine,
    context: *mut c_void,
    update: Update,
    render: Render,
    free: Free,
}

impl MpvRuntimeEngine {
    /// Create and drop on the rendering thread. Use a different thread for player commands.
    pub fn software_renderer(&self) -> Result<SoftwareRenderer<'_>, String> {
        let symbol = |name: &str| {
            unsafe { load_sym(self.lib_handle, name) }.ok_or_else(|| format!("libmpv lacks {name}"))
        };
        unsafe {
            let create: Create = std::mem::transmute(symbol("mpv_render_context_create")?);
            let update: Update = std::mem::transmute(symbol("mpv_render_context_update")?);
            let render: Render = std::mem::transmute(symbol("mpv_render_context_render")?);
            let free: Free = std::mem::transmute(symbol("mpv_render_context_free")?);
            let mut context = ptr::null_mut();
            let mut params = [Param(1, c"sw".as_ptr().cast_mut().cast()), END];
            if create(&mut context, self.mpv_ctx, params.as_mut_ptr()) < 0 || context.is_null() {
                return Err("Cannot initialize libmpv software rendering.".into());
            }
            Ok(SoftwareRenderer {
                _engine: self,
                context,
                update,
                render,
                free,
            })
        }
    }
}

impl SoftwareRenderer<'_> {
    /// Return an RGB frame with a padding byte per pixel only when the image changed.
    pub fn frame(&mut self, width: i32, height: i32) -> Result<Option<Vec<u8>>, String> {
        if !(1..=4096).contains(&width) || !(1..=4096).contains(&height) {
            return Err("Invalid libmpv surface size.".into());
        }
        if unsafe { (self.update)(self.context) } & 1 == 0 {
            return Ok(None);
        }
        let mut size = [width, height];
        let mut stride = width as usize * 4;
        let mut pixels = vec![0u8; stride * height as usize];
        let mut params = [
            Param(17, size.as_mut_ptr().cast()),
            Param(18, c"rgb0".as_ptr().cast_mut().cast()),
            Param(19, ptr::addr_of_mut!(stride).cast()),
            Param(20, pixels.as_mut_ptr().cast()),
            END,
        ];
        if unsafe { (self.render)(self.context, params.as_mut_ptr()) } < 0 {
            return Err("libmpv frame rendering failed.".into());
        }
        Ok(Some(pixels))
    }
}

impl Drop for SoftwareRenderer<'_> {
    fn drop(&mut self) {
        unsafe { (self.free)(self.context) }
    }
}
