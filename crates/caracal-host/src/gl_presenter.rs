//! Pure-Rust EGL 1.4 / OpenGL ES 3.0 GPU presenter for Android `ANativeWindow` surfaces.
//!
//! Eliminates CPU `ANativeWindow_lock` + full-frame memcpy, performs BGRA/RGBX channel
//! swizzling and Contrast-Adaptive Sharpening (CAS) in a GLSL 300 es fragment shader,
//! and uploads only damaged sub-rectangles when sequential `PresentDamage` trailers
//! are provided by the compositor.

use crate::surface_control::AHardwareBuffer;
use caracal_proto::{PresentDamage, MAGIC_TRLR, PRESENT_FRAME_BGRA, PRESENT_FRAME_OPAQUE};

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) struct PresentParams {
    pub src_map: *const u8,
    pub src_w: u32,
    pub src_h: u32,
    pub src_stride_bytes: usize,
    pub out_w: u32,
    pub out_h: u32,
    pub frame_flags: u16,
    pub damage: Option<PresentDamage>,
    pub upscale_enabled: bool,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) struct UploadRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub is_full: bool,
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
impl UploadRect {
    pub fn is_empty(&self) -> bool {
        self.w == 0 || self.h == 0
    }
}

/// Maps `PresentFrame` format flags to the fragment shader `u_swizzle` mode.
/// `0` = RGBA, `1` = RGBX, `2` = BGRA, `3` = BGRX.
#[inline]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn swizzle_mode_from_flags(frame_flags: u16) -> u32 {
    let bgra = u32::from((frame_flags & PRESENT_FRAME_BGRA) != 0);
    let opaque = u32::from((frame_flags & PRESENT_FRAME_OPAQUE) != 0);
    (bgra << 1) | opaque
}

/// Converts a single little-endian sample pixel according to `PresentFrame` flags to RGBA8888.
#[inline]
pub(crate) fn pixel_to_rgba(raw_px: u32, frame_flags: u16) -> u32 {
    let mut px = raw_px;
    if (frame_flags & PRESENT_FRAME_BGRA) != 0 {
        px = (px & 0xFF00_FF00) | ((px & 0x00FF_0000) >> 16) | ((px & 0x0000_00FF) << 16);
    }
    if (frame_flags & PRESENT_FRAME_OPAQUE) != 0 {
        px |= 0xFF00_0000;
    }
    px
}

/// Converts a top-down Android contain rect `(off_x, off_y, fit_w, fit_h)` to a
/// bottom-left-origin OpenGL viewport `(vx, vy, vw, vh)`.
#[inline]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn compute_gl_viewport(
    off_x: u32,
    off_y: u32,
    fit_w: u32,
    fit_h: u32,
    surf_h: u32,
) -> (i32, i32, i32, i32) {
    let vy = surf_h.saturating_sub(off_y.saturating_add(fit_h));
    (off_x as i32, vy as i32, fit_w as i32, fit_h as i32)
}

#[derive(Copy, Clone, Debug, Default)]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) struct TextureUploadState {
    pub tex_w: u32,
    pub tex_h: u32,
    pub tex_swizzle: u32,
    pub initialized: bool,
    pub last_seq: u32,
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
impl TextureUploadState {
    pub const fn new() -> Self {
        Self {
            tex_w: 0,
            tex_h: 0,
            tex_swizzle: 0,
            initialized: false,
            last_seq: 0,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    pub fn plan_upload(
        &mut self,
        src_w: u32,
        src_h: u32,
        swizzle: u32,
        damage: Option<PresentDamage>,
    ) -> UploadRect {
        let same_tex = self.initialized
            && self.tex_w == src_w
            && self.tex_h == src_h
            && self.tex_swizzle == swizzle;
        if same_tex {
            if let Some(d) = damage {
                let seq_ok =
                    d.magic == MAGIC_TRLR && d.seq != 0 && d.seq == self.last_seq.wrapping_add(1);
                let bounds_ok = d.x.checked_add(d.width).is_some_and(|x1| x1 <= src_w)
                    && d.y.checked_add(d.height).is_some_and(|y1| y1 <= src_h);
                if seq_ok && bounds_ok {
                    self.last_seq = d.seq;
                    let is_full = d.x == 0 && d.y == 0 && d.width == src_w && d.height == src_h;
                    return UploadRect {
                        x: d.x,
                        y: d.y,
                        w: d.width,
                        h: d.height,
                        is_full,
                    };
                }
            }
        }
        self.tex_w = src_w;
        self.tex_h = src_h;
        self.tex_swizzle = swizzle;
        self.initialized = true;
        self.last_seq = damage
            .filter(|d| d.magic == MAGIC_TRLR && d.seq != 0)
            .map_or(0, |d| d.seq);
        UploadRect {
            x: 0,
            y: 0,
            w: src_w,
            h: src_h,
            is_full: true,
        }
    }
}

/// Swizzles a single RGBA/BGRA/RGBX/BGRX pixel row directly into packed RGBA8888 output.
#[inline]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn swizzle_row_to_rgba(srow: &[u8], drow: &mut [u8], bgra: bool, opaque: bool) {
    let (schunks, _) = srow.as_chunks::<4>();
    let (dchunks, _) = drow.as_chunks_mut::<4>();
    for (sp, dp) in schunks.iter().zip(dchunks.iter_mut()) {
        let mut px = u32::from_le_bytes(*sp);
        if bgra {
            px = (px & 0xFF00_FF00) | ((px & 0x00FF_0000) >> 16) | ((px & 0x0000_00FF) << 16);
        }
        if opaque {
            px |= 0xFF00_0000;
        }
        *dp = px.to_le_bytes();
    }
}

/// Converts a buffer in `frame_flags` layout to packed RGBA8888 for CPU/neural upscalers.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn swizzle_buffer_to_rgba(
    src: &[u8],
    src_stride: usize,
    w: u32,
    h: u32,
    frame_flags: u16,
    dst: &mut Vec<u8>,
) -> usize {
    let dst_stride = (w as usize) * 4;
    let needed = dst_stride * (h as usize);
    if dst.len() < needed {
        dst.resize(needed, 0);
    }
    let bgra = (frame_flags & PRESENT_FRAME_BGRA) != 0;
    let opaque = (frame_flags & PRESENT_FRAME_OPAQUE) != 0;
    for y in 0..(h as usize) {
        let srow = &src[y * src_stride..y * src_stride + dst_stride];
        let drow = &mut dst[y * dst_stride..(y + 1) * dst_stride];
        swizzle_row_to_rgba(srow, drow, bgra, opaque);
    }
    dst_stride
}

#[cfg(target_os = "android")]
mod android_gl {
    use std::ffi::{c_char, c_void, CStr};
    use std::os::unix::io::RawFd;
    use std::ptr;
    use std::sync::OnceLock;

    use caracal_proto::{PresentDamage, MAGIC_TRLR, PRESENT_FRAME_BGRA};

    use super::{
        compute_gl_viewport, swizzle_buffer_to_rgba, swizzle_mode_from_flags, PresentParams,
        TextureUploadState,
    };
    use crate::broker::{
        wait_fence_fd, ANativeWindow, ANativeWindow_acquire, ANativeWindow_release,
        ANativeWindow_setBuffersGeometry, FrameUpscaleFn,
    };
    use crate::surface_control::{AhbCacheCore, AHB_CACHE_CAPACITY};
    use crate::upscaler::{compute_contain_rect, compute_upscale_dims};
    use crate::{log_info, log_warn};

    type EGLDisplay = *mut c_void;
    type EGLConfig = *mut c_void;
    type EGLContext = *mut c_void;
    type EGLSurface = *mut c_void;
    type EGLBoolean = u32;
    type EGLint = i32;
    type GLenum = u32;
    type GLint = i32;
    type GLsizei = i32;
    type GLuint = u32;
    type GLfloat = f32;
    type GLbitfield = u32;

    const WINDOW_FORMAT_RGBA_8888: i32 = 1;
    const EGL_FALSE: EGLBoolean = 0;
    const EGL_TRUE: EGLBoolean = 1;
    const EGL_NO_DISPLAY: EGLDisplay = ptr::null_mut();
    const EGL_NO_CONTEXT: EGLContext = ptr::null_mut();
    const EGL_NO_SURFACE: EGLSurface = ptr::null_mut();
    const EGL_NO_IMAGE_KHR: *mut c_void = ptr::null_mut();
    const EGL_NO_SYNC_KHR: *mut c_void = ptr::null_mut();
    const EGL_DEFAULT_DISPLAY: *mut c_void = ptr::null_mut();
    const EGL_IMAGE_PRESERVED_KHR: EGLint = 0x30D2;
    const EGL_NATIVE_BUFFER_ANDROID: GLenum = 0x3140;
    const EGL_SYNC_NATIVE_FENCE_ANDROID: GLenum = 0x3144;
    const EGL_SYNC_NATIVE_FENCE_FD_ANDROID: EGLint = 0x3145;
    const EGL_NO_NATIVE_FENCE_FD_ANDROID: i32 = -1;
    const FENCE_FALLBACK_TIMEOUT_MS: i32 = 100;
    const EGL_ALPHA_SIZE: EGLint = 0x3021;
    const EGL_BLUE_SIZE: EGLint = 0x3022;
    const EGL_GREEN_SIZE: EGLint = 0x3023;
    const EGL_RED_SIZE: EGLint = 0x3024;
    const EGL_SURFACE_TYPE: EGLint = 0x3033;
    const EGL_WINDOW_BIT: EGLint = 0x0004;
    const EGL_RENDERABLE_TYPE: EGLint = 0x3040;
    const EGL_OPENGL_ES3_BIT: EGLint = 0x0040;
    const EGL_NONE: EGLint = 0x3038;
    const EGL_CONTEXT_CLIENT_VERSION: EGLint = 0x3098;
    const EGL_HEIGHT: EGLint = 0x3056;
    const EGL_WIDTH: EGLint = 0x3057;

    const GL_TRIANGLES: GLenum = 0x0004;
    const GL_TEXTURE_2D: GLenum = 0x0DE1;
    const GL_UNPACK_ROW_LENGTH: GLenum = 0x0CF2;
    const GL_UNPACK_SKIP_ROWS: GLenum = 0x0CF3;
    const GL_UNPACK_SKIP_PIXELS: GLenum = 0x0CF4;
    const GL_UNPACK_ALIGNMENT: GLenum = 0x0CF5;
    const GL_UNSIGNED_BYTE: GLenum = 0x1401;
    const GL_RGBA: GLenum = 0x1908;
    const GL_RGBA8: GLint = 0x8058;
    const GL_COLOR_BUFFER_BIT: GLbitfield = 0x4000;
    const GL_NEAREST: GLint = 0x2600;
    const GL_LINEAR: GLint = 0x2601;
    const GL_TEXTURE_MAG_FILTER: GLenum = 0x2800;
    const GL_TEXTURE_MIN_FILTER: GLenum = 0x2801;
    const GL_TEXTURE_WRAP_S: GLenum = 0x2802;
    const GL_TEXTURE_WRAP_T: GLenum = 0x2803;
    const GL_CLAMP_TO_EDGE: GLint = 0x812F;
    const GL_TEXTURE0: GLenum = 0x84C0;
    const GL_FRAGMENT_SHADER: GLenum = 0x8B30;
    const GL_VERTEX_SHADER: GLenum = 0x8B31;
    const GL_COMPILE_STATUS: GLenum = 0x8B81;
    const GL_LINK_STATUS: GLenum = 0x8B82;

    const VERT_SRC: &str = "#version 300 es\n\
out vec2 v_uv;\n\
void main() {\n\
    vec2 pos;\n\
    vec2 uv;\n\
    if (gl_VertexID == 0) {\n\
        pos = vec2(-1.0, 1.0);\n\
        uv = vec2(0.0, 0.0);\n\
    } else if (gl_VertexID == 1) {\n\
        pos = vec2(-1.0, -3.0);\n\
        uv = vec2(0.0, 2.0);\n\
    } else {\n\
        pos = vec2(3.0, 1.0);\n\
        uv = vec2(2.0, 0.0);\n\
    }\n\
    gl_Position = vec4(pos, 0.0, 1.0);\n\
    v_uv = uv;\n\
}\n\0";

    const FRAG_SRC: &str = "#version 300 es\n\
precision mediump float;\n\
uniform sampler2D u_tex;\n\
uniform int u_swizzle;\n\
uniform int u_cas_enabled;\n\
uniform vec2 u_texel_size;\n\
in vec2 v_uv;\n\
out vec4 frag_color;\n\
vec4 sample_px(vec2 uv) {\n\
    vec4 c = texture(u_tex, uv);\n\
    if (u_swizzle == 1) return vec4(c.rgb, 1.0);\n\
    if (u_swizzle == 2) return c.bgra;\n\
    if (u_swizzle == 3) return vec4(c.bgr, 1.0);\n\
    return c;\n\
}\n\
void main() {\n\
    vec4 c = sample_px(v_uv);\n\
    if (u_cas_enabled == 0) {\n\
        frag_color = c;\n\
        return;\n\
    }\n\
    vec3 l = sample_px(v_uv - vec2(u_texel_size.x, 0.0)).rgb;\n\
    vec3 r = sample_px(v_uv + vec2(u_texel_size.x, 0.0)).rgb;\n\
    vec3 u = sample_px(v_uv - vec2(0.0, u_texel_size.y)).rgb;\n\
    vec3 d = sample_px(v_uv + vec2(0.0, u_texel_size.y)).rgb;\n\
    vec3 mn = min(c.rgb, min(min(l, r), min(u, d)));\n\
    vec3 mx = max(c.rgb, max(max(l, r), max(u, d)));\n\
    vec3 amp = clamp(min(mn, 1.0 - mx) / max(mx, vec3(1.0 / 255.0)), 0.0, 1.0);\n\
    vec3 w = amp * 0.44;\n\
    vec3 sharp = clamp(c.rgb + (4.0 * c.rgb - (l + r + u + d)) * (w * 0.25), mn, mx);\n\
    frag_color = vec4(sharp, c.a);\n\
}\n\0";

    type EglSwapWithDamageFn =
        unsafe extern "C" fn(EGLDisplay, EGLSurface, *const EGLint, EGLint) -> EGLBoolean;
    type EglGetNativeClientBufferAndroidFn = unsafe extern "C" fn(*const c_void) -> *mut c_void;
    type EglCreateImageKhrFn = unsafe extern "C" fn(
        EGLDisplay,
        EGLContext,
        GLenum,
        *mut c_void,
        *const EGLint,
    ) -> *mut c_void;
    type EglDestroyImageKhrFn = unsafe extern "C" fn(EGLDisplay, *mut c_void) -> EGLBoolean;
    type EglCreateSyncKhrFn =
        unsafe extern "C" fn(EGLDisplay, GLenum, *const EGLint) -> *mut c_void;
    type EglDestroySyncKhrFn = unsafe extern "C" fn(EGLDisplay, *mut c_void) -> EGLBoolean;
    type EglWaitSyncKhrFn = unsafe extern "C" fn(EGLDisplay, *mut c_void, EGLint) -> EGLint;
    type EglDupNativeFenceFdAndroidFn = unsafe extern "C" fn(EGLDisplay, *mut c_void) -> i32;
    type GlEglImageTargetTexture2DOesFn = unsafe extern "C" fn(GLenum, *mut c_void);

    struct EglGlesApi {
        dpy: EGLDisplay,
        config: EGLConfig,
        egl_create_context:
            unsafe extern "C" fn(EGLDisplay, EGLConfig, EGLContext, *const EGLint) -> EGLContext,
        egl_destroy_context: unsafe extern "C" fn(EGLDisplay, EGLContext) -> EGLBoolean,
        egl_create_window_surface:
            unsafe extern "C" fn(EGLDisplay, EGLConfig, *mut c_void, *const EGLint) -> EGLSurface,
        egl_destroy_surface: unsafe extern "C" fn(EGLDisplay, EGLSurface) -> EGLBoolean,
        egl_make_current:
            unsafe extern "C" fn(EGLDisplay, EGLSurface, EGLSurface, EGLContext) -> EGLBoolean,
        egl_swap_buffers: unsafe extern "C" fn(EGLDisplay, EGLSurface) -> EGLBoolean,
        egl_swap_interval: unsafe extern "C" fn(EGLDisplay, EGLint) -> EGLBoolean,
        egl_query_surface:
            unsafe extern "C" fn(EGLDisplay, EGLSurface, EGLint, *mut EGLint) -> EGLBoolean,
        egl_get_error: unsafe extern "C" fn() -> EGLint,
        egl_swap_buffers_with_damage: Option<EglSwapWithDamageFn>,
        egl_get_native_client_buffer_android: Option<EglGetNativeClientBufferAndroidFn>,
        egl_create_image_khr: Option<EglCreateImageKhrFn>,
        egl_destroy_image_khr: Option<EglDestroyImageKhrFn>,
        egl_create_sync_khr: Option<EglCreateSyncKhrFn>,
        egl_destroy_sync_khr: Option<EglDestroySyncKhrFn>,
        egl_wait_sync_khr: Option<EglWaitSyncKhrFn>,
        egl_dup_native_fence_fd_android: Option<EglDupNativeFenceFdAndroidFn>,
        gl_egl_image_target_texture_2d_oes: Option<GlEglImageTargetTexture2DOesFn>,

        gl_create_shader: unsafe extern "C" fn(GLenum) -> GLuint,
        gl_shader_source: unsafe extern "C" fn(GLuint, GLsizei, *const *const c_char, *const GLint),
        gl_compile_shader: unsafe extern "C" fn(GLuint),
        gl_get_shader_iv: unsafe extern "C" fn(GLuint, GLenum, *mut GLint),
        gl_delete_shader: unsafe extern "C" fn(GLuint),
        gl_create_program: unsafe extern "C" fn() -> GLuint,
        gl_attach_shader: unsafe extern "C" fn(GLuint, GLuint),
        gl_link_program: unsafe extern "C" fn(GLuint),
        gl_get_program_iv: unsafe extern "C" fn(GLuint, GLenum, *mut GLint),
        gl_delete_program: unsafe extern "C" fn(GLuint),
        gl_use_program: unsafe extern "C" fn(GLuint),
        gl_get_uniform_location: unsafe extern "C" fn(GLuint, *const c_char) -> GLint,
        gl_uniform1i: unsafe extern "C" fn(GLint, GLint),
        gl_uniform2f: unsafe extern "C" fn(GLint, GLfloat, GLfloat),
        gl_gen_textures: unsafe extern "C" fn(GLsizei, *mut GLuint),
        gl_delete_textures: unsafe extern "C" fn(GLsizei, *const GLuint),
        gl_active_texture: unsafe extern "C" fn(GLenum),
        gl_bind_texture: unsafe extern "C" fn(GLenum, GLuint),
        gl_tex_parameteri: unsafe extern "C" fn(GLenum, GLenum, GLint),
        gl_pixel_storei: unsafe extern "C" fn(GLenum, GLint),
        gl_tex_image_2d: unsafe extern "C" fn(
            GLenum,
            GLint,
            GLint,
            GLsizei,
            GLsizei,
            GLint,
            GLenum,
            GLenum,
            *const c_void,
        ),
        gl_tex_sub_image_2d: unsafe extern "C" fn(
            GLenum,
            GLint,
            GLint,
            GLint,
            GLsizei,
            GLsizei,
            GLenum,
            GLenum,
            *const c_void,
        ),
        gl_viewport: unsafe extern "C" fn(GLint, GLint, GLsizei, GLsizei),
        gl_clear_color: unsafe extern "C" fn(GLfloat, GLfloat, GLfloat, GLfloat),
        gl_clear: unsafe extern "C" fn(GLbitfield),
        gl_draw_arrays: unsafe extern "C" fn(GLenum, GLint, GLsizei),
        gl_flush: unsafe extern "C" fn(),
        gl_get_error: unsafe extern "C" fn() -> GLenum,
    }

    unsafe impl Send for EglGlesApi {}
    unsafe impl Sync for EglGlesApi {}

    unsafe fn load_sym<T: Copy>(lib: *mut c_void, name: &CStr) -> Option<T> {
        let p = libc::dlsym(lib, name.as_ptr());
        if p.is_null() {
            None
        } else {
            Some(ptr::read_unaligned((&p as *const *mut c_void).cast::<T>()))
        }
    }

    fn init_api() -> Option<EglGlesApi> {
        if std::env::var("CARACAL_DISABLE_GL_PRESENT").is_ok_and(|v| v == "1") {
            log_info("GlPresenter: disabled via CARACAL_DISABLE_GL_PRESENT=1");
            return None;
        }
        unsafe {
            let egl = libc::dlopen(c"libEGL.so".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
            let gles = libc::dlopen(c"libGLESv2.so".as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL);
            if egl.is_null() || gles.is_null() {
                log_warn("GlPresenter: failed to dlopen libEGL.so/libGLESv2.so");
                return None;
            }
            let egl_get_display: unsafe extern "C" fn(*mut c_void) -> EGLDisplay =
                load_sym(egl, c"eglGetDisplay")?;
            let egl_initialize: unsafe extern "C" fn(
                EGLDisplay,
                *mut EGLint,
                *mut EGLint,
            ) -> EGLBoolean = load_sym(egl, c"eglInitialize")?;
            let egl_choose_config: unsafe extern "C" fn(
                EGLDisplay,
                *const EGLint,
                *mut EGLConfig,
                EGLint,
                *mut EGLint,
            ) -> EGLBoolean = load_sym(egl, c"eglChooseConfig")?;
            let egl_create_context = load_sym(egl, c"eglCreateContext")?;
            let egl_destroy_context = load_sym(egl, c"eglDestroyContext")?;
            let egl_create_window_surface = load_sym(egl, c"eglCreateWindowSurface")?;
            let egl_destroy_surface = load_sym(egl, c"eglDestroySurface")?;
            let egl_make_current = load_sym(egl, c"eglMakeCurrent")?;
            let egl_swap_buffers = load_sym(egl, c"eglSwapBuffers")?;
            let egl_swap_interval = load_sym(egl, c"eglSwapInterval")?;
            let egl_query_surface = load_sym(egl, c"eglQuerySurface")?;
            let egl_get_error: unsafe extern "C" fn() -> EGLint = load_sym(egl, c"eglGetError")?;
            let egl_get_proc_address: Option<unsafe extern "C" fn(*const c_char) -> *mut c_void> =
                load_sym(egl, c"eglGetProcAddress");
            let egl_swap_buffers_with_damage = egl_get_proc_address.and_then(|gpa| {
                let p = gpa(c"eglSwapBuffersWithDamageKHR".as_ptr());
                if p.is_null() {
                    None
                } else {
                    Some(ptr::read_unaligned(
                        (&p as *const *mut c_void).cast::<EglSwapWithDamageFn>(),
                    ))
                }
            });
            let load_ext = |name: &CStr, lib: *mut c_void| -> *mut c_void {
                if let Some(gpa) = egl_get_proc_address {
                    let p = gpa(name.as_ptr());
                    if !p.is_null() {
                        return p;
                    }
                }
                libc::dlsym(lib, name.as_ptr())
            };
            let p_get_ncb = load_ext(c"eglGetNativeClientBufferANDROID", egl);
            let egl_get_native_client_buffer_android = (!p_get_ncb.is_null()).then(|| {
                ptr::read_unaligned(
                    (&p_get_ncb as *const *mut c_void).cast::<EglGetNativeClientBufferAndroidFn>(),
                )
            });
            let p_create_img = load_ext(c"eglCreateImageKHR", egl);
            let egl_create_image_khr = (!p_create_img.is_null()).then(|| {
                ptr::read_unaligned(
                    (&p_create_img as *const *mut c_void).cast::<EglCreateImageKhrFn>(),
                )
            });
            let p_destroy_img = load_ext(c"eglDestroyImageKHR", egl);
            let egl_destroy_image_khr = (!p_destroy_img.is_null()).then(|| {
                ptr::read_unaligned(
                    (&p_destroy_img as *const *mut c_void).cast::<EglDestroyImageKhrFn>(),
                )
            });
            let p_img_tex = load_ext(c"glEGLImageTargetTexture2DOES", gles);
            let gl_egl_image_target_texture_2d_oes = (!p_img_tex.is_null()).then(|| {
                ptr::read_unaligned(
                    (&p_img_tex as *const *mut c_void).cast::<GlEglImageTargetTexture2DOesFn>(),
                )
            });
            let p_create_sync = load_ext(c"eglCreateSyncKHR", egl);
            let egl_create_sync_khr = (!p_create_sync.is_null()).then(|| {
                ptr::read_unaligned(
                    (&p_create_sync as *const *mut c_void).cast::<EglCreateSyncKhrFn>(),
                )
            });
            let p_destroy_sync = load_ext(c"eglDestroySyncKHR", egl);
            let egl_destroy_sync_khr = (!p_destroy_sync.is_null()).then(|| {
                ptr::read_unaligned(
                    (&p_destroy_sync as *const *mut c_void).cast::<EglDestroySyncKhrFn>(),
                )
            });
            let p_wait_sync = load_ext(c"eglWaitSyncKHR", egl);
            let egl_wait_sync_khr = (!p_wait_sync.is_null()).then(|| {
                ptr::read_unaligned((&p_wait_sync as *const *mut c_void).cast::<EglWaitSyncKhrFn>())
            });
            let p_dup_fence = load_ext(c"eglDupNativeFenceFDANDROID", egl);
            let egl_dup_native_fence_fd_android = (!p_dup_fence.is_null()).then(|| {
                ptr::read_unaligned(
                    (&p_dup_fence as *const *mut c_void).cast::<EglDupNativeFenceFdAndroidFn>(),
                )
            });

            let gl_create_shader = load_sym(gles, c"glCreateShader")?;
            let gl_shader_source = load_sym(gles, c"glShaderSource")?;
            let gl_compile_shader = load_sym(gles, c"glCompileShader")?;
            let gl_get_shader_iv = load_sym(gles, c"glGetShaderiv")?;
            let gl_delete_shader = load_sym(gles, c"glDeleteShader")?;
            let gl_create_program = load_sym(gles, c"glCreateProgram")?;
            let gl_attach_shader = load_sym(gles, c"glAttachShader")?;
            let gl_link_program = load_sym(gles, c"glLinkProgram")?;
            let gl_get_program_iv = load_sym(gles, c"glGetProgramiv")?;
            let gl_delete_program = load_sym(gles, c"glDeleteProgram")?;
            let gl_use_program = load_sym(gles, c"glUseProgram")?;
            let gl_get_uniform_location = load_sym(gles, c"glGetUniformLocation")?;
            let gl_uniform1i = load_sym(gles, c"glUniform1i")?;
            let gl_uniform2f = load_sym(gles, c"glUniform2f")?;
            let gl_gen_textures = load_sym(gles, c"glGenTextures")?;
            let gl_delete_textures = load_sym(gles, c"glDeleteTextures")?;
            let gl_active_texture = load_sym(gles, c"glActiveTexture")?;
            let gl_bind_texture = load_sym(gles, c"glBindTexture")?;
            let gl_tex_parameteri = load_sym(gles, c"glTexParameteri")?;
            let gl_pixel_storei = load_sym(gles, c"glPixelStorei")?;
            let gl_tex_image_2d = load_sym(gles, c"glTexImage2D")?;
            let gl_tex_sub_image_2d = load_sym(gles, c"glTexSubImage2D")?;
            let gl_viewport = load_sym(gles, c"glViewport")?;
            let gl_clear_color = load_sym(gles, c"glClearColor")?;
            let gl_clear = load_sym(gles, c"glClear")?;
            let gl_draw_arrays = load_sym(gles, c"glDrawArrays")?;
            let gl_flush = load_sym(gles, c"glFlush")?;
            let gl_get_error = load_sym(gles, c"glGetError")?;

            // Never call eglTerminate: EGL_DEFAULT_DISPLAY is shared process-wide with HWUI.
            let dpy = egl_get_display(EGL_DEFAULT_DISPLAY);
            if dpy == EGL_NO_DISPLAY {
                log_warn("GlPresenter: eglGetDisplay returned EGL_NO_DISPLAY");
                return None;
            }
            let mut major = 0;
            let mut minor = 0;
            if egl_initialize(dpy, &mut major, &mut minor) == EGL_FALSE {
                log_warn(&format!(
                    "GlPresenter: eglInitialize failed err=0x{:x}",
                    egl_get_error()
                ));
                return None;
            }

            let attribs = [
                EGL_SURFACE_TYPE,
                EGL_WINDOW_BIT,
                EGL_RENDERABLE_TYPE,
                EGL_OPENGL_ES3_BIT,
                EGL_RED_SIZE,
                8,
                EGL_GREEN_SIZE,
                8,
                EGL_BLUE_SIZE,
                8,
                EGL_ALPHA_SIZE,
                8,
                EGL_NONE,
            ];
            let mut config: EGLConfig = ptr::null_mut();
            let mut num_cfg = 0;
            if egl_choose_config(dpy, attribs.as_ptr(), &mut config, 1, &mut num_cfg) == EGL_FALSE
                || num_cfg < 1
                || config.is_null()
            {
                log_warn(&format!(
                    "GlPresenter: eglChooseConfig failed err=0x{:x} count={num_cfg}",
                    egl_get_error()
                ));
                return None;
            }

            let ahb_import = egl_get_native_client_buffer_android.is_some()
                && egl_create_image_khr.is_some()
                && egl_destroy_image_khr.is_some()
                && gl_egl_image_target_texture_2d_oes.is_some();
            let native_fence = egl_create_sync_khr.is_some()
                && egl_destroy_sync_khr.is_some()
                && egl_dup_native_fence_fd_android.is_some();
            log_info(&format!(
                "GlPresenter: EGL {major}.{minor} GLES 3.0 ready (damage_ext={}, ahb_image_ext={ahb_import}, native_fence={native_fence})",
                egl_swap_buffers_with_damage.is_some()
            ));
            Some(EglGlesApi {
                dpy,
                config,
                egl_create_context,
                egl_destroy_context,
                egl_create_window_surface,
                egl_destroy_surface,
                egl_make_current,
                egl_swap_buffers,
                egl_swap_interval,
                egl_query_surface,
                egl_get_error,
                egl_swap_buffers_with_damage,
                egl_get_native_client_buffer_android,
                egl_create_image_khr,
                egl_destroy_image_khr,
                egl_create_sync_khr,
                egl_destroy_sync_khr,
                egl_wait_sync_khr,
                egl_dup_native_fence_fd_android,
                gl_egl_image_target_texture_2d_oes,
                gl_create_shader,
                gl_shader_source,
                gl_compile_shader,
                gl_get_shader_iv,
                gl_delete_shader,
                gl_create_program,
                gl_attach_shader,
                gl_link_program,
                gl_get_program_iv,
                gl_delete_program,
                gl_use_program,
                gl_get_uniform_location,
                gl_uniform1i,
                gl_uniform2f,
                gl_gen_textures,
                gl_delete_textures,
                gl_active_texture,
                gl_bind_texture,
                gl_tex_parameteri,
                gl_pixel_storei,
                gl_tex_image_2d,
                gl_tex_sub_image_2d,
                gl_viewport,
                gl_clear_color,
                gl_clear,
                gl_draw_arrays,
                gl_flush,
                gl_get_error,
            })
        }
    }

    fn api() -> Option<&'static EglGlesApi> {
        static API: OnceLock<Option<EglGlesApi>> = OnceLock::new();
        API.get_or_init(init_api).as_ref()
    }

    pub(crate) fn gl_present_available() -> bool {
        api().is_some()
    }

    pub(crate) fn gl_ahb_import_available() -> bool {
        api().is_some_and(|a| {
            a.egl_get_native_client_buffer_android.is_some()
                && a.egl_create_image_khr.is_some()
                && a.egl_destroy_image_khr.is_some()
                && a.gl_egl_image_target_texture_2d_oes.is_some()
        })
    }

    struct CachedEglImage {
        ahb_ptr: usize,
        image: *mut c_void,
        tex: GLuint,
    }

    pub(crate) struct GlPresenter {
        ctx: EGLContext,
        surface: EGLSurface,
        bound_win: *mut ANativeWindow,
        bound_geom: (u32, u32, bool),
        program: GLuint,
        tex: GLuint,
        ahb_images: AhbCacheCore<CachedEglImage>,
        u_tex: GLint,
        u_swizzle: GLint,
        u_cas_enabled: GLint,
        u_texel_size: GLint,
        upload_state: TextureUploadState,
        last_viewport: (i32, i32, i32, i32),
        swizzle_scratch: Vec<u8>,
        check_gl_err_next: bool,
        failed: bool,
        logged_ahb_active: bool,
    }

    impl GlPresenter {
        pub(crate) fn new() -> Self {
            Self {
                ctx: EGL_NO_CONTEXT,
                surface: EGL_NO_SURFACE,
                bound_win: ptr::null_mut(),
                bound_geom: (0, 0, false),
                program: 0,
                tex: 0,
                ahb_images: AhbCacheCore::new(AHB_CACHE_CAPACITY),
                u_tex: -1,
                u_swizzle: -1,
                u_cas_enabled: -1,
                u_texel_size: -1,
                upload_state: TextureUploadState::new(),
                last_viewport: (0, 0, 0, 0),
                swizzle_scratch: Vec::new(),
                check_gl_err_next: true,
                failed: false,
                logged_ahb_active: false,
            }
        }

        pub(crate) fn has_surface(&self) -> bool {
            self.surface != EGL_NO_SURFACE && !self.bound_win.is_null()
        }

        pub(crate) fn bound_win(&self) -> *mut ANativeWindow {
            self.bound_win
        }

        unsafe fn ensure_gl_objects(&mut self, a: &EglGlesApi) -> bool {
            if self.program != 0 && self.tex != 0 {
                return true;
            }
            let compile = |kind: GLenum, src: &str| -> GLuint {
                let sh = (a.gl_create_shader)(kind);
                if sh == 0 {
                    return 0;
                }
                let ptr = src.as_ptr().cast::<c_char>();
                (a.gl_shader_source)(sh, 1, &ptr, ptr::null());
                (a.gl_compile_shader)(sh);
                let mut ok = 0;
                (a.gl_get_shader_iv)(sh, GL_COMPILE_STATUS, &mut ok);
                if ok == 0 {
                    (a.gl_delete_shader)(sh);
                    0
                } else {
                    sh
                }
            };
            let vs = compile(GL_VERTEX_SHADER, VERT_SRC);
            let fs = compile(GL_FRAGMENT_SHADER, FRAG_SRC);
            if vs == 0 || fs == 0 {
                if vs != 0 {
                    (a.gl_delete_shader)(vs);
                }
                if fs != 0 {
                    (a.gl_delete_shader)(fs);
                }
                log_warn("GlPresenter: GLSL 300 es shader compile failed");
                return false;
            }
            let prog = (a.gl_create_program)();
            (a.gl_attach_shader)(prog, vs);
            (a.gl_attach_shader)(prog, fs);
            (a.gl_link_program)(prog);
            (a.gl_delete_shader)(vs);
            (a.gl_delete_shader)(fs);
            let mut linked = 0;
            (a.gl_get_program_iv)(prog, GL_LINK_STATUS, &mut linked);
            if linked == 0 {
                (a.gl_delete_program)(prog);
                log_warn("GlPresenter: GLSL program link failed");
                return false;
            }

            let mut tex = 0u32;
            (a.gl_gen_textures)(1, &mut tex);
            (a.gl_active_texture)(GL_TEXTURE0);
            (a.gl_bind_texture)(GL_TEXTURE_2D, tex);
            (a.gl_tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
            (a.gl_tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
            (a.gl_tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_LINEAR);
            (a.gl_tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_LINEAR);

            self.program = prog;
            self.tex = tex;
            self.u_tex = (a.gl_get_uniform_location)(prog, c"u_tex".as_ptr());
            self.u_swizzle = (a.gl_get_uniform_location)(prog, c"u_swizzle".as_ptr());
            self.u_cas_enabled = (a.gl_get_uniform_location)(prog, c"u_cas_enabled".as_ptr());
            self.u_texel_size = (a.gl_get_uniform_location)(prog, c"u_texel_size".as_ptr());
            true
        }

        unsafe fn clear_ahb_images(&mut self, a: &EglGlesApi) {
            for entry in self.ahb_images.drain_all() {
                if entry.tex != 0 {
                    (a.gl_delete_textures)(1, &entry.tex);
                }
                if entry.image != EGL_NO_IMAGE_KHR {
                    if let Some(destroy_img) = a.egl_destroy_image_khr {
                        let _ = destroy_img(a.dpy, entry.image);
                    }
                }
            }
        }

        unsafe fn get_or_bind_ahb_tex(
            &mut self,
            a: &EglGlesApi,
            token: u64,
            ahb: *mut super::AHardwareBuffer,
        ) -> Option<GLuint> {
            let ahb_addr = ahb as usize;
            if let Some(entry) = self.ahb_images.get(token) {
                if entry.ahb_ptr == ahb_addr && entry.tex != 0 {
                    return Some(entry.tex);
                }
            }
            let (Some(get_ncb), Some(create_img), Some(destroy_img), Some(img_tex)) = (
                a.egl_get_native_client_buffer_android,
                a.egl_create_image_khr,
                a.egl_destroy_image_khr,
                a.gl_egl_image_target_texture_2d_oes,
            ) else {
                return None;
            };
            let client_buf = get_ncb(ahb.cast());
            if client_buf.is_null() {
                log_warn("GlPresenter: eglGetNativeClientBufferANDROID returned null");
                return None;
            }
            let img_attribs = [EGL_IMAGE_PRESERVED_KHR, EGL_TRUE as EGLint, EGL_NONE];
            let image = create_img(
                a.dpy,
                EGL_NO_CONTEXT,
                EGL_NATIVE_BUFFER_ANDROID,
                client_buf,
                img_attribs.as_ptr(),
            );
            if image == EGL_NO_IMAGE_KHR {
                log_warn(&format!(
                    "GlPresenter: eglCreateImageKHR failed err=0x{:x}",
                    (a.egl_get_error)()
                ));
                return None;
            }
            let mut tex = 0u32;
            (a.gl_gen_textures)(1, &mut tex);
            (a.gl_active_texture)(GL_TEXTURE0);
            (a.gl_bind_texture)(GL_TEXTURE_2D, tex);
            (a.gl_tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
            (a.gl_tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
            img_tex(GL_TEXTURE_2D, image);
            if let Some(evicted) = self.ahb_images.insert(
                token,
                CachedEglImage {
                    ahb_ptr: ahb_addr,
                    image,
                    tex,
                },
            ) {
                if evicted.tex != 0 {
                    (a.gl_delete_textures)(1, &evicted.tex);
                }
                if evicted.image != EGL_NO_IMAGE_KHR {
                    let _ = destroy_img(a.dpy, evicted.image);
                }
            }
            self.check_gl_err_next = true;
            Some(tex)
        }

        pub(crate) fn unbind_surface(&mut self) {
            if self.surface == EGL_NO_SURFACE && self.bound_win.is_null() {
                return;
            }
            if let Some(a) = api() {
                unsafe {
                    if self.surface != EGL_NO_SURFACE {
                        // Destroy cached EGLImages and GL textures while context is current.
                        self.clear_ahb_images(a);
                        let _ = (a.egl_make_current)(
                            a.dpy,
                            EGL_NO_SURFACE,
                            EGL_NO_SURFACE,
                            EGL_NO_CONTEXT,
                        );
                        let _ = (a.egl_destroy_surface)(a.dpy, self.surface);
                    }
                }
            } else {
                let _ = self.ahb_images.drain_all();
            }
            self.surface = EGL_NO_SURFACE;
            if !self.bound_win.is_null() {
                unsafe {
                    ANativeWindow_release(self.bound_win);
                }
                self.bound_win = ptr::null_mut();
            }
            self.bound_geom = (0, 0, false);
            self.last_viewport = (0, 0, 0, 0);
            self.check_gl_err_next = true;
        }

        unsafe fn bind_surface(
            &mut self,
            a: &EglGlesApi,
            win: *mut ANativeWindow,
            target_w: u32,
            target_h: u32,
            use_native_out: bool,
        ) -> bool {
            let need_recreate = win != self.bound_win
                || (!use_native_out && self.bound_geom != (target_w, target_h, false));
            if need_recreate {
                self.unbind_surface();
                if self.ctx == EGL_NO_CONTEXT {
                    let ctx_attribs = [EGL_CONTEXT_CLIENT_VERSION, 3, EGL_NONE];
                    let ctx = (a.egl_create_context)(
                        a.dpy,
                        a.config,
                        EGL_NO_CONTEXT,
                        ctx_attribs.as_ptr(),
                    );
                    if ctx == EGL_NO_CONTEXT {
                        log_warn(&format!(
                            "GlPresenter: eglCreateContext failed err=0x{:x}",
                            (a.egl_get_error)()
                        ));
                        self.failed = true;
                        return false;
                    }
                    self.ctx = ctx;
                }
                if !use_native_out {
                    let _ = ANativeWindow_setBuffersGeometry(
                        win,
                        target_w as i32,
                        target_h as i32,
                        WINDOW_FORMAT_RGBA_8888,
                    );
                }
                let surf = (a.egl_create_window_surface)(a.dpy, a.config, win.cast(), ptr::null());
                if surf == EGL_NO_SURFACE {
                    log_warn(&format!(
                        "GlPresenter: eglCreateWindowSurface failed err=0x{:x}",
                        (a.egl_get_error)()
                    ));
                    self.failed = true;
                    return false;
                }
                ANativeWindow_acquire(win);
                self.bound_win = win;
                self.surface = surf;
                self.bound_geom = (target_w, target_h, use_native_out);
                self.last_viewport = (0, 0, 0, 0);
                if (a.egl_make_current)(a.dpy, surf, surf, self.ctx) == EGL_FALSE {
                    log_warn(&format!(
                        "GlPresenter: eglMakeCurrent failed err=0x{:x}",
                        (a.egl_get_error)()
                    ));
                    self.unbind_surface();
                    self.failed = true;
                    return false;
                }
                let _ = (a.egl_swap_interval)(a.dpy, 0);
                if !self.ensure_gl_objects(a) {
                    self.unbind_surface();
                    self.failed = true;
                    return false;
                }
                self.check_gl_err_next = true;
            }
            true
        }

        /// Zero-copy binds an imported `AHardwareBuffer` via cached `EGLImageKHR` textures.
        ///
        /// On `Ok`, returns an optional release sync fence fd. If `acquire_fence_fd` is
        /// consumed by `eglWaitSyncKHR`, it is set to `-1`.
        #[allow(clippy::too_many_arguments)]
        pub(crate) unsafe fn present_ahb(
            &mut self,
            win: *mut ANativeWindow,
            ahb_token: u64,
            ahb: *mut super::AHardwareBuffer,
            src_w: u32,
            src_h: u32,
            out_w: u32,
            out_h: u32,
            frame_flags: u16,
            damage: Option<PresentDamage>,
            upscale_enabled: bool,
            acquire_fence_fd: &mut RawFd,
        ) -> Result<Option<RawFd>, ()> {
            if self.failed || win.is_null() || ahb.is_null() || src_w == 0 || src_h == 0 {
                return Err(());
            }
            let Some(a) = api() else {
                return Err(());
            };
            let use_native_out = out_w > 0 && out_h > 0;
            let (target_w, target_h) = if use_native_out {
                (out_w, out_h)
            } else {
                (src_w, src_h)
            };
            if !self.bind_surface(a, win, target_w, target_h, use_native_out) {
                return Err(());
            }

            if *acquire_fence_fd >= 0 {
                let mut waited_gpu = false;
                if let (Some(create_sync), Some(wait_sync), Some(destroy_sync)) = (
                    a.egl_create_sync_khr,
                    a.egl_wait_sync_khr,
                    a.egl_destroy_sync_khr,
                ) {
                    let sync_attribs = [
                        EGL_SYNC_NATIVE_FENCE_FD_ANDROID,
                        *acquire_fence_fd,
                        EGL_NONE,
                    ];
                    let sync =
                        create_sync(a.dpy, EGL_SYNC_NATIVE_FENCE_ANDROID, sync_attribs.as_ptr());
                    if sync != EGL_NO_SYNC_KHR {
                        // EGL took ownership of *acquire_fence_fd.
                        *acquire_fence_fd = -1;
                        let _ = wait_sync(a.dpy, sync, 0);
                        let _ = destroy_sync(a.dpy, sync);
                        waited_gpu = true;
                    }
                }
                if !waited_gpu {
                    wait_fence_fd(*acquire_fence_fd, FENCE_FALLBACK_TIMEOUT_MS);
                }
            }

            let Some(tex) = self.get_or_bind_ahb_tex(a, ahb_token, ahb) else {
                return Err(());
            };

            let mut qw = 0;
            let mut qh = 0;
            let _ = (a.egl_query_surface)(a.dpy, self.surface, EGL_WIDTH, &mut qw);
            let _ = (a.egl_query_surface)(a.dpy, self.surface, EGL_HEIGHT, &mut qh);
            let surf_w = if qw > 0 { qw as u32 } else { target_w };
            let surf_h = if qh > 0 { qh as u32 } else { target_h };
            let (off_x, off_y, fit_w, fit_h) = if use_native_out {
                compute_contain_rect(src_w, src_h, surf_w, surf_h)
            } else {
                (0, 0, src_w.min(surf_w), src_h.min(surf_h))
            };
            let use_cas = upscale_enabled
                && fit_w > src_w
                && fit_h > src_h
                && compute_upscale_dims(src_w, src_h, fit_w, fit_h) == Some((fit_w, fit_h));

            (a.gl_active_texture)(GL_TEXTURE0);
            (a.gl_bind_texture)(GL_TEXTURE_2D, tex);
            let filter = if fit_w == src_w && fit_h == src_h {
                GL_NEAREST
            } else {
                GL_LINEAR
            };
            (a.gl_tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, filter);
            (a.gl_tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, filter);

            (a.gl_viewport)(0, 0, surf_w as GLsizei, surf_h as GLsizei);
            (a.gl_clear_color)(
                0x14 as GLfloat / 255.0,
                0x1A as GLfloat / 255.0,
                0x24 as GLfloat / 255.0,
                1.0,
            );
            (a.gl_clear)(GL_COLOR_BUFFER_BIT);

            let vp = compute_gl_viewport(off_x, off_y, fit_w, fit_h, surf_h);
            let vp_unchanged = vp == self.last_viewport;
            self.last_viewport = vp;
            (a.gl_viewport)(vp.0, vp.1, vp.2, vp.3);

            (a.gl_use_program)(self.program);
            (a.gl_uniform1i)(self.u_tex, 0);
            (a.gl_uniform1i)(
                self.u_swizzle,
                swizzle_mode_from_flags(frame_flags) as GLint,
            );
            (a.gl_uniform1i)(self.u_cas_enabled, i32::from(use_cas));
            (a.gl_uniform2f)(
                self.u_texel_size,
                1.0 / (src_w as GLfloat),
                1.0 / (src_h as GLfloat),
            );
            (a.gl_draw_arrays)(GL_TRIANGLES, 0, 3);

            let mut release_fence_opt: Option<RawFd> = None;
            if let (Some(create_sync), Some(dup_fence), Some(destroy_sync)) = (
                a.egl_create_sync_khr,
                a.egl_dup_native_fence_fd_android,
                a.egl_destroy_sync_khr,
            ) {
                let sync_attribs = [EGL_NONE];
                let sync = create_sync(a.dpy, EGL_SYNC_NATIVE_FENCE_ANDROID, sync_attribs.as_ptr());
                if sync != EGL_NO_SYNC_KHR {
                    (a.gl_flush)();
                    let fd = dup_fence(a.dpy, sync);
                    if fd >= 0 && fd != EGL_NO_NATIVE_FENCE_FD_ANDROID {
                        release_fence_opt = Some(fd);
                    }
                    let _ = destroy_sync(a.dpy, sync);
                }
            }

            let partial_dmg = damage.filter(|d| {
                d.magic == MAGIC_TRLR
                    && d.width > 0
                    && d.height > 0
                    && d.x.checked_add(d.width).is_some_and(|x1| x1 <= src_w)
                    && d.y.checked_add(d.height).is_some_and(|y1| y1 <= src_h)
                    && !(d.x == 0 && d.y == 0 && d.width == src_w && d.height == src_h)
            });
            let swap_ok = if let (Some(d), true, true, Some(swap_dmg)) = (
                partial_dmg,
                fit_w == src_w && fit_h == src_h,
                vp_unchanged,
                a.egl_swap_buffers_with_damage,
            ) {
                let dmg_rect = [
                    vp.0 + (d.x as i32),
                    vp.1 + (fit_h.saturating_sub(d.y.saturating_add(d.height)) as i32),
                    d.width as i32,
                    d.height as i32,
                ];
                swap_dmg(a.dpy, self.surface, dmg_rect.as_ptr(), 1) != EGL_FALSE
            } else {
                (a.egl_swap_buffers)(a.dpy, self.surface) != EGL_FALSE
            };

            let gl_err = if !swap_ok || self.check_gl_err_next {
                self.check_gl_err_next = false;
                (a.gl_get_error)()
            } else {
                0
            };
            if !swap_ok || gl_err != 0 {
                if let Some(fd) = release_fence_opt.take() {
                    libc::close(fd);
                }
                log_warn(&format!(
                    "GlPresenter: present_ahb failed swap_ok={swap_ok} gl_err=0x{gl_err:x} egl_err=0x{:x}",
                    (a.egl_get_error)()
                ));
                self.unbind_surface();
                self.failed = true;
                return Err(());
            }
            if !self.logged_ahb_active {
                self.logged_ahb_active = true;
                log_info("GlPresenter: zero-copy EGLImageKHR AHardwareBuffer presentation active");
            }
            Ok(release_fence_opt)
        }

        #[allow(clippy::too_many_arguments)]
        pub(crate) unsafe fn present(
            &mut self,
            win: *mut ANativeWindow,
            params: &PresentParams,
            neural_upscaler: Option<FrameUpscaleFn>,
            packed_scratch: &mut Vec<u8>,
        ) -> bool {
            if self.failed || win.is_null() || params.src_map.is_null() {
                return false;
            }
            if params.src_w == 0 || params.src_h == 0 || !params.src_stride_bytes.is_multiple_of(4)
            {
                return false;
            }
            let Some(a) = api() else {
                return false;
            };

            let use_native_out = params.out_w > 0 && params.out_h > 0;
            let (target_w, target_h) = if use_native_out {
                (params.out_w, params.out_h)
            } else {
                (params.src_w, params.src_h)
            };
            if !self.bind_surface(a, win, target_w, target_h, use_native_out) {
                return false;
            }

            let mut qw = 0;
            let mut qh = 0;
            let _ = (a.egl_query_surface)(a.dpy, self.surface, EGL_WIDTH, &mut qw);
            let _ = (a.egl_query_surface)(a.dpy, self.surface, EGL_HEIGHT, &mut qh);
            let surf_w = if qw > 0 { qw as u32 } else { target_w };
            let surf_h = if qh > 0 { qh as u32 } else { target_h };
            let (off_x, off_y, fit_w, fit_h) = if use_native_out {
                compute_contain_rect(params.src_w, params.src_h, surf_w, surf_h)
            } else {
                (0, 0, params.src_w.min(surf_w), params.src_h.min(surf_h))
            };

            let want_upscale = params.upscale_enabled
                && fit_w > params.src_w
                && fit_h > params.src_h
                && compute_upscale_dims(params.src_w, params.src_h, fit_w, fit_h)
                    == Some((fit_w, fit_h));

            let mut upload_ptr = params.src_map;
            let mut upload_w = params.src_w;
            let mut upload_h = params.src_h;
            let mut upload_stride = params.src_stride_bytes;
            let mut swizzle = swizzle_mode_from_flags(params.frame_flags);
            let mut use_cas = want_upscale;
            let mut damage = params.damage;

            if want_upscale {
                if let Some(cb) = neural_upscaler {
                    let packed_stride = (fit_w as usize) * 4;
                    let packed_len = packed_stride.saturating_mul(fit_h as usize);
                    if packed_scratch.len() < packed_len {
                        packed_scratch.resize(packed_len, 0);
                    }
                    let (cb_src_ptr, cb_src_stride) = if params.frame_flags != 0 {
                        let src_len = params
                            .src_stride_bytes
                            .saturating_mul(params.src_h as usize);
                        let src_slice = std::slice::from_raw_parts(params.src_map, src_len);
                        let st = swizzle_buffer_to_rgba(
                            src_slice,
                            params.src_stride_bytes,
                            params.src_w,
                            params.src_h,
                            params.frame_flags,
                            &mut self.swizzle_scratch,
                        );
                        (self.swizzle_scratch.as_ptr(), st)
                    } else {
                        (params.src_map, params.src_stride_bytes)
                    };
                    if cb(
                        cb_src_ptr,
                        params.src_w,
                        params.src_h,
                        cb_src_stride,
                        packed_scratch.as_mut_ptr(),
                        fit_w,
                        fit_h,
                        packed_stride,
                    ) {
                        upload_ptr = packed_scratch.as_ptr();
                        upload_w = fit_w;
                        upload_h = fit_h;
                        upload_stride = packed_stride;
                        swizzle = 0;
                        use_cas = false;
                        damage = None;
                    }
                }
            }

            let tex_realloc = !self.upload_state.initialized
                || self.upload_state.tex_w != upload_w
                || self.upload_state.tex_h != upload_h;
            if tex_realloc {
                self.check_gl_err_next = true;
            }
            let rect = self
                .upload_state
                .plan_upload(upload_w, upload_h, swizzle, damage);

            (a.gl_active_texture)(GL_TEXTURE0);
            (a.gl_bind_texture)(GL_TEXTURE_2D, self.tex);
            if tex_realloc {
                (a.gl_tex_image_2d)(
                    GL_TEXTURE_2D,
                    0,
                    GL_RGBA8,
                    upload_w as GLsizei,
                    upload_h as GLsizei,
                    0,
                    GL_RGBA,
                    GL_UNSIGNED_BYTE,
                    ptr::null(),
                );
            }
            if !rect.is_empty() {
                (a.gl_pixel_storei)(GL_UNPACK_ALIGNMENT, 4);
                (a.gl_pixel_storei)(GL_UNPACK_ROW_LENGTH, (upload_stride / 4) as GLint);
                (a.gl_pixel_storei)(GL_UNPACK_SKIP_PIXELS, rect.x as GLint);
                (a.gl_pixel_storei)(GL_UNPACK_SKIP_ROWS, rect.y as GLint);
                (a.gl_tex_sub_image_2d)(
                    GL_TEXTURE_2D,
                    0,
                    rect.x as GLint,
                    rect.y as GLint,
                    rect.w as GLsizei,
                    rect.h as GLsizei,
                    GL_RGBA,
                    GL_UNSIGNED_BYTE,
                    upload_ptr.cast(),
                );
                (a.gl_pixel_storei)(GL_UNPACK_ROW_LENGTH, 0);
                (a.gl_pixel_storei)(GL_UNPACK_SKIP_PIXELS, 0);
                (a.gl_pixel_storei)(GL_UNPACK_SKIP_ROWS, 0);
            }

            let filter = if fit_w == upload_w && fit_h == upload_h {
                GL_NEAREST
            } else {
                GL_LINEAR
            };
            (a.gl_tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, filter);
            (a.gl_tex_parameteri)(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, filter);

            // Full clear doubles as TBDR load-avoidance and letterbox fill.
            (a.gl_viewport)(0, 0, surf_w as GLsizei, surf_h as GLsizei);
            (a.gl_clear_color)(
                0x14 as GLfloat / 255.0,
                0x1A as GLfloat / 255.0,
                0x24 as GLfloat / 255.0,
                1.0,
            );
            (a.gl_clear)(GL_COLOR_BUFFER_BIT);

            let vp = compute_gl_viewport(off_x, off_y, fit_w, fit_h, surf_h);
            let vp_unchanged = vp == self.last_viewport;
            self.last_viewport = vp;
            (a.gl_viewport)(vp.0, vp.1, vp.2, vp.3);

            (a.gl_use_program)(self.program);
            (a.gl_uniform1i)(self.u_tex, 0);
            (a.gl_uniform1i)(self.u_swizzle, swizzle as GLint);
            (a.gl_uniform1i)(self.u_cas_enabled, i32::from(use_cas));
            (a.gl_uniform2f)(
                self.u_texel_size,
                1.0 / (upload_w as GLfloat),
                1.0 / (upload_h as GLfloat),
            );
            (a.gl_draw_arrays)(GL_TRIANGLES, 0, 3);

            let swap_ok = if let (false, true, true, Some(swap_dmg)) = (
                rect.is_full,
                fit_w == upload_w && fit_h == upload_h,
                vp_unchanged,
                a.egl_swap_buffers_with_damage,
            ) {
                let dmg_rect = [
                    vp.0 + (rect.x as i32),
                    vp.1 + (fit_h.saturating_sub(rect.y.saturating_add(rect.h)) as i32),
                    rect.w as i32,
                    rect.h as i32,
                ];
                swap_dmg(a.dpy, self.surface, dmg_rect.as_ptr(), 1) != EGL_FALSE
            } else {
                (a.egl_swap_buffers)(a.dpy, self.surface) != EGL_FALSE
            };

            let gl_err = if !swap_ok || self.check_gl_err_next {
                self.check_gl_err_next = false;
                (a.gl_get_error)()
            } else {
                0
            };
            if !swap_ok || gl_err != 0 {
                log_warn(&format!(
                    "GlPresenter: present failed swap_ok={swap_ok} gl_err=0x{gl_err:x} egl_err=0x{:x} bgra={}",
                    (a.egl_get_error)(),
                    (params.frame_flags & PRESENT_FRAME_BGRA) != 0
                ));
                self.unbind_surface();
                self.failed = true;
                return false;
            }
            true
        }
    }

    impl Drop for GlPresenter {
        fn drop(&mut self) {
            self.unbind_surface();
            if self.ctx != EGL_NO_CONTEXT {
                if let Some(a) = api() {
                    unsafe {
                        if self.tex != 0 || self.program != 0 {
                            let _ = (a.egl_make_current)(
                                a.dpy,
                                EGL_NO_SURFACE,
                                EGL_NO_SURFACE,
                                self.ctx,
                            );
                            self.clear_ahb_images(a);
                            if self.tex != 0 {
                                (a.gl_delete_textures)(1, &self.tex);
                                self.tex = 0;
                            }
                            if self.program != 0 {
                                (a.gl_delete_program)(self.program);
                                self.program = 0;
                            }
                            let _ = (a.egl_make_current)(
                                a.dpy,
                                EGL_NO_SURFACE,
                                EGL_NO_SURFACE,
                                EGL_NO_CONTEXT,
                            );
                        }
                        let _ = (a.egl_destroy_context)(a.dpy, self.ctx);
                        self.ctx = EGL_NO_CONTEXT;
                    }
                }
            }
            self.upload_state.reset();
        }
    }
}

#[cfg(not(target_os = "android"))]
mod host_stub {
    use std::os::unix::io::RawFd;
    use std::ptr;

    use caracal_proto::PresentDamage;

    use super::PresentParams;
    use crate::broker::{ANativeWindow, FrameUpscaleFn};

    pub(crate) fn gl_present_available() -> bool {
        false
    }

    pub(crate) fn gl_ahb_import_available() -> bool {
        false
    }

    pub(crate) struct GlPresenter;

    impl GlPresenter {
        pub(crate) fn new() -> Self {
            Self
        }

        pub(crate) fn has_surface(&self) -> bool {
            false
        }

        pub(crate) fn bound_win(&self) -> *mut ANativeWindow {
            ptr::null_mut()
        }

        pub(crate) fn unbind_surface(&mut self) {}

        #[allow(clippy::too_many_arguments)]
        pub(crate) unsafe fn present_ahb(
            &mut self,
            _win: *mut ANativeWindow,
            _ahb_token: u64,
            _ahb: *mut super::AHardwareBuffer,
            _src_w: u32,
            _src_h: u32,
            _out_w: u32,
            _out_h: u32,
            _frame_flags: u16,
            _damage: Option<PresentDamage>,
            _upscale_enabled: bool,
            _acquire_fence_fd: &mut RawFd,
        ) -> Result<Option<RawFd>, ()> {
            Err(())
        }

        #[allow(clippy::too_many_arguments)]
        pub(crate) unsafe fn present(
            &mut self,
            _win: *mut ANativeWindow,
            _params: &PresentParams,
            _neural_upscaler: Option<FrameUpscaleFn>,
            _packed_scratch: &mut Vec<u8>,
        ) -> bool {
            false
        }
    }
}

#[cfg(target_os = "android")]
pub(crate) use android_gl::{gl_ahb_import_available, gl_present_available, GlPresenter};
#[cfg(not(target_os = "android"))]
pub(crate) use host_stub::{gl_ahb_import_available, gl_present_available, GlPresenter};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swizzle_mode_and_pixel_to_rgba_mapping() {
        assert_eq!(swizzle_mode_from_flags(0), 0);
        assert_eq!(swizzle_mode_from_flags(PRESENT_FRAME_OPAQUE), 1);
        assert_eq!(swizzle_mode_from_flags(PRESENT_FRAME_BGRA), 2);
        assert_eq!(
            swizzle_mode_from_flags(PRESENT_FRAME_BGRA | PRESENT_FRAME_OPAQUE),
            3
        );

        let bgra_px = u32::from_le_bytes([0x11, 0x22, 0x33, 0x44]);
        assert_eq!(
            pixel_to_rgba(bgra_px, PRESENT_FRAME_BGRA).to_le_bytes(),
            [0x33, 0x22, 0x11, 0x44]
        );
        assert_eq!(
            pixel_to_rgba(bgra_px, PRESENT_FRAME_BGRA | PRESENT_FRAME_OPAQUE).to_le_bytes(),
            [0x33, 0x22, 0x11, 0xFF]
        );
        assert_eq!(
            pixel_to_rgba(bgra_px, PRESENT_FRAME_OPAQUE).to_le_bytes(),
            [0x11, 0x22, 0x33, 0xFF]
        );
    }

    #[test]
    fn compute_gl_viewport_flips_y_origin() {
        assert_eq!(compute_gl_viewport(0, 0, 800, 600, 600), (0, 0, 800, 600));
        // Letterboxed 800x400 centered at y=100 in 800x600 surface -> GL y=100.
        assert_eq!(
            compute_gl_viewport(0, 100, 800, 400, 600),
            (0, 100, 800, 400)
        );
        // Top-aligned 800x200 at y=50 in 800x600 surface -> GL y=350.
        assert_eq!(
            compute_gl_viewport(0, 50, 800, 200, 600),
            (0, 350, 800, 200)
        );
    }

    #[test]
    fn texture_upload_state_plans_partial_and_full_correctly() {
        let mut st = TextureUploadState::new();
        let d1 = PresentDamage {
            magic: MAGIC_TRLR,
            seq: 1,
            x: 10,
            y: 20,
            width: 30,
            height: 40,
            reserved: [0; 2],
        };
        // First frame always uploads full.
        let r1 = st.plan_upload(640, 480, 0, Some(d1));
        assert!(r1.is_full);
        assert_eq!((r1.x, r1.y, r1.w, r1.h), (0, 0, 640, 480));

        // Consecutive seq uploads partial rect.
        let d2 = PresentDamage { seq: 2, ..d1 };
        let r2 = st.plan_upload(640, 480, 0, Some(d2));
        assert!(!r2.is_full);
        assert_eq!((r2.x, r2.y, r2.w, r2.h), (10, 20, 30, 40));

        // Skipped sequence forces full upload.
        let d4 = PresentDamage { seq: 4, ..d1 };
        assert!(st.plan_upload(640, 480, 0, Some(d4)).is_full);

        // Format switch forces full upload even with sequential seq.
        let d5 = PresentDamage { seq: 5, ..d1 };
        assert!(st.plan_upload(640, 480, 2, Some(d5)).is_full);

        // Out-of-bounds damage falls back to full upload.
        let oob = PresentDamage {
            magic: MAGIC_TRLR,
            seq: 6,
            x: 630,
            y: 0,
            width: 20,
            height: 10,
            reserved: [0; 2],
        };
        assert!(st.plan_upload(640, 480, 2, Some(oob)).is_full);
    }

    #[test]
    fn swizzle_buffer_to_rgba_converts_bgra_and_opaque() {
        let src = [10u8, 20, 30, 40, 50, 60, 70, 80, 0xEE, 0xEE, 0xEE, 0xEE];
        let mut dst = Vec::new();
        let stride = swizzle_buffer_to_rgba(
            &src,
            12,
            2,
            1,
            PRESENT_FRAME_BGRA | PRESENT_FRAME_OPAQUE,
            &mut dst,
        );
        assert_eq!(stride, 8);
        assert_eq!(&dst[..8], &[30, 20, 10, 255, 70, 60, 50, 255]);
    }
}
