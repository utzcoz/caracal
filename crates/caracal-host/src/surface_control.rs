//! Pure-Rust `ASurfaceControl` zero-copy presenter and `AHardwareBuffer` import cache.
//!
//! Imports exported `AHardwareBuffer` handles once per 56-bit token over `caps/gpu.sock`
//! and submits them directly to SurfaceFlinger via `ASurfaceTransaction_setBuffer` for
//! zero-copy Hardware Composer (HWC) scanout on `SurfaceView`-backed windows.

use caracal_proto::{PresentDamage, MAGIC_TRLR};

use crate::broker::ARect;
use crate::upscaler::compute_contain_rect;

/// Clamps an optional partial `PresentDamage` rect to `ARect` inside `src_w x src_h`.
/// Returns `None` for invalid, empty, out-of-bounds, or full-frame damage.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn clamp_damage_to_arect(
    damage: Option<PresentDamage>,
    src_w: u32,
    src_h: u32,
) -> Option<ARect> {
    let d = damage?;
    if d.magic != MAGIC_TRLR || d.width == 0 || d.height == 0 || src_w == 0 || src_h == 0 {
        return None;
    }
    if d.x >= src_w || d.y >= src_h {
        return None;
    }
    let cw = d.width.min(src_w - d.x);
    let ch = d.height.min(src_h - d.y);
    if cw == 0 || ch == 0 || (d.x == 0 && d.y == 0 && cw == src_w && ch == src_h) {
        return None;
    }
    Some(ARect {
        left: d.x as i32,
        top: d.y as i32,
        right: d.x.saturating_add(cw) as i32,
        bottom: d.y.saturating_add(ch) as i32,
    })
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) const AHB_CACHE_CAPACITY: usize = 16;

#[repr(C)]
pub(crate) struct AHardwareBuffer {
    _opaque: [u8; 0],
}

/// Derives `<run_dir>/caps/gpu.sock` from `<run_dir>/session`.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn resolve_gpu_sock_path(session_dir: &str) -> Option<String> {
    let trimmed = session_dir.trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    if let Some(base) = trimmed.strip_suffix("/session") {
        if base.is_empty() {
            return Some(String::from("/caps/gpu.sock"));
        }
        return Some(format!("{base}/caps/gpu.sock"));
    }
    Some(format!("{trimmed}/../caps/gpu.sock"))
}

/// Computes `(source_rect, dest_rect)` for `ASurfaceTransaction_setGeometry`.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn compute_sc_geometry(
    src_w: u32,
    src_h: u32,
    out_w: u32,
    out_h: u32,
) -> (ARect, ARect) {
    let src_rect = ARect {
        left: 0,
        top: 0,
        right: src_w as i32,
        bottom: src_h as i32,
    };
    let (off_x, off_y, fit_w, fit_h) = if out_w > 0 && out_h > 0 {
        compute_contain_rect(src_w, src_h, out_w, out_h)
    } else {
        (0, 0, src_w, src_h)
    };
    let dst_rect = ARect {
        left: off_x as i32,
        top: off_y as i32,
        right: off_x.saturating_add(fit_w) as i32,
        bottom: off_y.saturating_add(fit_h) as i32,
    };
    (src_rect, dst_rect)
}

/// Bounded LRU cache core tested on host without Android NDK handles.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) struct AhbCacheCore<T> {
    entries: Vec<(u64, T)>,
    max_entries: usize,
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
impl<T> AhbCacheCore<T> {
    pub(crate) fn new(max_entries: usize) -> Self {
        Self {
            entries: Vec::new(),
            max_entries: max_entries.max(1),
        }
    }

    pub(crate) fn get(&mut self, token: u64) -> Option<&T> {
        let idx = self.entries.iter().position(|(t, _)| *t == token)?;
        if idx + 1 < self.entries.len() {
            let item = self.entries.remove(idx);
            self.entries.push(item);
        }
        self.entries.last().map(|(_, v)| v)
    }

    /// Inserts `(token, value)` and returns any evicted or replaced value for cleanup.
    pub(crate) fn insert(&mut self, token: u64, value: T) -> Option<T> {
        if let Some(idx) = self.entries.iter().position(|(t, _)| *t == token) {
            let (_, old) = self.entries.remove(idx);
            self.entries.push((token, value));
            return Some(old);
        }
        let evicted = if self.entries.len() >= self.max_entries {
            Some(self.entries.remove(0).1)
        } else {
            None
        };
        self.entries.push((token, value));
        evicted
    }

    pub(crate) fn drain_all(&mut self) -> Vec<T> {
        self.entries.drain(..).map(|(_, v)| v).collect()
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

#[cfg(target_os = "android")]
mod android_sc {
    use std::ffi::{c_char, c_void, CStr, CString};
    use std::mem::{size_of, zeroed};
    use std::os::unix::io::RawFd;
    use std::ptr;
    use std::sync::atomic::{AtomicI32, Ordering};
    use std::sync::{Arc, OnceLock};

    use caracal_proto::{
        as_bytes, from_bytes_copy, GpuReq, GpuResp, PresentDamage, GPU_OP_EXPORT_AHB,
        GPU_STATUS_OK, MAGIC_GPU, PROTO_VERSION,
    };

    use super::{
        clamp_damage_to_arect, compute_sc_geometry, resolve_gpu_sock_path, AHardwareBuffer,
        AhbCacheCore, AHB_CACHE_CAPACITY,
    };
    use crate::broker::{ANativeWindow, ANativeWindow_acquire, ANativeWindow_release, ARect};
    use crate::{log_info, log_warn};

    #[repr(C)]
    struct ASurfaceControl {
        _opaque: [u8; 0],
    }

    #[repr(C)]
    struct ASurfaceTransaction {
        _opaque: [u8; 0],
    }

    #[repr(C)]
    struct ASurfaceTransactionStats {
        _opaque: [u8; 0],
    }

    const ASURFACE_TRANSACTION_VISIBILITY_HIDE: i8 = 0;
    const ASURFACE_TRANSACTION_VISIBILITY_SHOW: i8 = 1;
    const ASURFACE_TRANSACTION_TRANSPARENCY_TRANSPARENT: i8 = 0;
    const ASURFACE_TRANSACTION_TRANSPARENCY_OPAQUE: i8 = 2;
    const ADATASPACE_SRGB: i32 = 142_671_872;
    const AHARDWAREBUFFER_USAGE_CPU_READ_OFTEN: u64 = 3;

    type OnCompleteFn = unsafe extern "C" fn(*mut c_void, *mut ASurfaceTransactionStats);

    struct ScApi {
        sc_create_from_window:
            unsafe extern "C" fn(*mut ANativeWindow, *const c_char) -> *mut ASurfaceControl,
        sc_acquire: Option<unsafe extern "C" fn(*mut ASurfaceControl)>,
        sc_release: unsafe extern "C" fn(*mut ASurfaceControl),
        tx_create: unsafe extern "C" fn() -> *mut ASurfaceTransaction,
        tx_delete: unsafe extern "C" fn(*mut ASurfaceTransaction),
        tx_apply: unsafe extern "C" fn(*mut ASurfaceTransaction),
        tx_set_on_complete:
            unsafe extern "C" fn(*mut ASurfaceTransaction, *mut c_void, OnCompleteFn),
        tx_reparent: unsafe extern "C" fn(
            *mut ASurfaceTransaction,
            *mut ASurfaceControl,
            *mut ASurfaceControl,
        ),
        stats_get_prev_release_fence_fd:
            unsafe extern "C" fn(*mut ASurfaceTransactionStats, *mut ASurfaceControl) -> i32,
        tx_set_visibility: unsafe extern "C" fn(*mut ASurfaceTransaction, *mut ASurfaceControl, i8),
        tx_set_z_order: unsafe extern "C" fn(*mut ASurfaceTransaction, *mut ASurfaceControl, i32),
        tx_set_buffer: unsafe extern "C" fn(
            *mut ASurfaceTransaction,
            *mut ASurfaceControl,
            *mut AHardwareBuffer,
            i32,
        ),
        tx_set_color: unsafe extern "C" fn(
            *mut ASurfaceTransaction,
            *mut ASurfaceControl,
            f32,
            f32,
            f32,
            f32,
            i32,
        ),
        tx_set_geometry: unsafe extern "C" fn(
            *mut ASurfaceTransaction,
            *mut ASurfaceControl,
            *const ARect,
            *const ARect,
            i32,
        ),
        tx_set_buffer_transparency:
            unsafe extern "C" fn(*mut ASurfaceTransaction, *mut ASurfaceControl, i8),
        tx_set_damage_region: Option<
            unsafe extern "C" fn(*mut ASurfaceTransaction, *mut ASurfaceControl, *const ARect, u32),
        >,
        ahb_lock: unsafe extern "C" fn(
            *mut AHardwareBuffer,
            u64,
            i32,
            *const c_void,
            *mut *mut c_void,
        ) -> i32,
        ahb_unlock: unsafe extern "C" fn(*mut AHardwareBuffer, *mut i32) -> i32,
        ahb_release: unsafe extern "C" fn(*mut AHardwareBuffer),
        ahb_recv_handle: unsafe extern "C" fn(i32, *mut *mut AHardwareBuffer) -> i32,
    }

    unsafe impl Send for ScApi {}
    unsafe impl Sync for ScApi {}

    unsafe fn load_sym<T: Copy>(name: &CStr) -> Option<T> {
        let p = libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr());
        if p.is_null() {
            None
        } else {
            Some(ptr::read_unaligned((&p as *const *mut c_void).cast::<T>()))
        }
    }

    fn init_api() -> Option<ScApi> {
        if std::env::var("CARACAL_DISABLE_SURFACE_CONTROL").is_ok_and(|v| v == "1") {
            log_info("SurfaceControlPresenter: disabled via CARACAL_DISABLE_SURFACE_CONTROL=1");
            return None;
        }
        unsafe {
            let api = ScApi {
                sc_create_from_window: load_sym(c"ASurfaceControl_createFromWindow")?,
                sc_acquire: load_sym(c"ASurfaceControl_acquire"),
                sc_release: load_sym(c"ASurfaceControl_release")?,
                tx_create: load_sym(c"ASurfaceTransaction_create")?,
                tx_delete: load_sym(c"ASurfaceTransaction_delete")?,
                tx_apply: load_sym(c"ASurfaceTransaction_apply")?,
                tx_set_on_complete: load_sym(c"ASurfaceTransaction_setOnComplete")?,
                tx_reparent: load_sym(c"ASurfaceTransaction_reparent")?,
                stats_get_prev_release_fence_fd: load_sym(
                    c"ASurfaceTransactionStats_getPreviousReleaseFenceFd",
                )?,
                tx_set_visibility: load_sym(c"ASurfaceTransaction_setVisibility")?,
                tx_set_z_order: load_sym(c"ASurfaceTransaction_setZOrder")?,
                tx_set_buffer: load_sym(c"ASurfaceTransaction_setBuffer")?,
                tx_set_color: load_sym(c"ASurfaceTransaction_setColor")?,
                tx_set_geometry: load_sym(c"ASurfaceTransaction_setGeometry")?,
                tx_set_buffer_transparency: load_sym(c"ASurfaceTransaction_setBufferTransparency")?,
                tx_set_damage_region: load_sym(c"ASurfaceTransaction_setDamageRegion"),
                ahb_lock: load_sym(c"AHardwareBuffer_lock")?,
                ahb_unlock: load_sym(c"AHardwareBuffer_unlock")?,
                ahb_release: load_sym(c"AHardwareBuffer_release")?,
                ahb_recv_handle: load_sym(c"AHardwareBuffer_recvHandleFromUnixSocket")?,
            };
            log_info("SurfaceControlPresenter: Android NDK symbols loaded");
            Some(api)
        }
    }

    fn api() -> Option<&'static ScApi> {
        static API: OnceLock<Option<ScApi>> = OnceLock::new();
        API.get_or_init(init_api).as_ref()
    }

    pub(crate) fn surface_control_available() -> bool {
        api().is_some()
    }

    fn connect_unix(path: &str) -> Option<RawFd> {
        let bytes = path.as_bytes();
        let mut addr: libc::sockaddr_un = unsafe { zeroed() };
        if bytes.is_empty() || bytes.len() >= addr.sun_path.len() {
            return None;
        }
        addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
        let c_path = CString::new(bytes).ok()?;
        unsafe {
            ptr::copy_nonoverlapping(c_path.as_ptr(), addr.sun_path.as_mut_ptr(), bytes.len() + 1);
        }
        let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) };
        if fd < 0 {
            return None;
        }
        let len = (size_of::<libc::sa_family_t>() + bytes.len() + 1) as libc::socklen_t;
        if unsafe { libc::connect(fd, (&addr as *const libc::sockaddr_un).cast(), len) } != 0 {
            unsafe { libc::close(fd) };
            return None;
        }
        Some(fd)
    }

    fn send_all(fd: RawFd, data: &[u8]) -> bool {
        let mut off = 0usize;
        while off < data.len() {
            let n = unsafe {
                libc::send(
                    fd,
                    data[off..].as_ptr().cast(),
                    data.len() - off,
                    libc::MSG_NOSIGNAL,
                )
            };
            if n < 0 {
                if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                return false;
            }
            if n == 0 {
                return false;
            }
            off += n as usize;
        }
        true
    }

    fn recv_exact(fd: RawFd, buf: &mut [u8]) -> bool {
        let mut off = 0usize;
        while off < buf.len() {
            let n = unsafe { libc::recv(fd, buf[off..].as_mut_ptr().cast(), buf.len() - off, 0) };
            if n < 0 {
                if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                return false;
            }
            if n == 0 {
                return false;
            }
            off += n as usize;
        }
        true
    }

    pub(crate) struct AhbImportCache {
        sock_fd: RawFd,
        cache: AhbCacheCore<*mut AHardwareBuffer>,
    }

    impl AhbImportCache {
        pub(crate) fn new() -> Self {
            Self {
                sock_fd: -1,
                cache: AhbCacheCore::new(AHB_CACHE_CAPACITY),
            }
        }

        fn ensure_connected(&mut self, session_dir: &str) -> Option<RawFd> {
            if self.sock_fd >= 0 {
                return Some(self.sock_fd);
            }
            let path = resolve_gpu_sock_path(session_dir)?;
            let fd = connect_unix(&path)?;
            self.sock_fd = fd;
            Some(fd)
        }

        fn close_sock(&mut self) {
            if self.sock_fd >= 0 {
                unsafe { libc::close(self.sock_fd) };
                self.sock_fd = -1;
            }
        }

        fn import_once(&mut self, token: u64, session_dir: &str) -> Option<*mut AHardwareBuffer> {
            let a = api()?;
            let sock = self.ensure_connected(session_dir)?;
            let req = GpuReq {
                magic: MAGIC_GPU,
                version: PROTO_VERSION,
                opcode: GPU_OP_EXPORT_AHB,
                flags: 0,
                payload_len: 0,
                ctx_id: 0,
                res_id: 0,
                arg0: token,
                arg1: 0,
                arg2: 0,
                fence_id: 0,
            };
            if !send_all(sock, as_bytes(&req)) {
                self.close_sock();
                return None;
            }
            // Read strictly 32 bytes before AHardwareBuffer_recvHandleFromUnixSocket.
            let mut rbuf = [0u8; size_of::<GpuResp>()];
            if !recv_exact(sock, &mut rbuf) {
                self.close_sock();
                return None;
            }
            let resp = from_bytes_copy::<GpuResp>(&rbuf)?;
            if resp.magic != MAGIC_GPU || resp.version != PROTO_VERSION {
                self.close_sock();
                return None;
            }
            if resp.status != GPU_STATUS_OK {
                log_warn(&format!(
                    "AhbImportCache: GPU_OP_EXPORT_AHB(token={token}) failed status={}",
                    resp.status
                ));
                return None;
            }
            let mut out: *mut AHardwareBuffer = ptr::null_mut();
            let rc = unsafe { (a.ahb_recv_handle)(sock, &mut out) };
            if rc != 0 || out.is_null() {
                log_warn(&format!(
                    "AhbImportCache: recvHandleFromUnixSocket failed rc={rc} token={token}"
                ));
                self.close_sock();
                return None;
            }
            Some(out)
        }

        pub(crate) fn get_or_import(
            &mut self,
            token: u64,
            session_dir: &str,
        ) -> *mut AHardwareBuffer {
            if token == 0 {
                return ptr::null_mut();
            }
            if let Some(&cached) = self.cache.get(token) {
                return cached;
            }
            let imported = self
                .import_once(token, session_dir)
                .or_else(|| self.import_once(token, session_dir));
            let Some(buf) = imported else {
                return ptr::null_mut();
            };
            if let Some(evicted) = self.cache.insert(token, buf) {
                if let Some(a) = api() {
                    if !evicted.is_null() {
                        unsafe { (a.ahb_release)(evicted) };
                    }
                }
            }
            buf
        }

        /// Reads pixel `(0, 0)` from an `AHardwareBuffer` (used once on frame 0 for telemetry).
        pub(crate) fn sample_pixel00_rgba(buf: *mut AHardwareBuffer) -> Option<u32> {
            let a = api()?;
            if buf.is_null() {
                return None;
            }
            let mut addr: *mut c_void = ptr::null_mut();
            let rc = unsafe {
                (a.ahb_lock)(
                    buf,
                    AHARDWAREBUFFER_USAGE_CPU_READ_OFTEN,
                    -1,
                    ptr::null(),
                    &mut addr,
                )
            };
            if rc != 0 || addr.is_null() {
                return None;
            }
            let mut bytes = [0u8; 4];
            unsafe {
                ptr::copy_nonoverlapping(addr.cast::<u8>(), bytes.as_mut_ptr(), 4);
                (a.ahb_unlock)(buf, ptr::null_mut());
            }
            Some(u32::from_le_bytes(bytes))
        }

        pub(crate) fn clear(&mut self) {
            self.close_sock();
            if let Some(a) = api() {
                for buf in self.cache.drain_all() {
                    if !buf.is_null() {
                        unsafe { (a.ahb_release)(buf) };
                    }
                }
            } else {
                let _ = self.cache.drain_all();
            }
        }
    }

    impl Drop for AhbImportCache {
        fn drop(&mut self) {
            self.clear();
        }
    }

    struct OnCompleteCtx {
        content_sc: *mut ASurfaceControl,
        sc_acquired: bool,
        last_release_fence: Arc<AtomicI32>,
    }

    unsafe extern "C" fn on_tx_complete(
        ctx_raw: *mut c_void,
        stats: *mut ASurfaceTransactionStats,
    ) {
        if ctx_raw.is_null() {
            return;
        }
        let ctx = Box::from_raw(ctx_raw.cast::<OnCompleteCtx>());
        if let Some(a) = api() {
            if !stats.is_null() && !ctx.content_sc.is_null() {
                let fence_fd = (a.stats_get_prev_release_fence_fd)(stats, ctx.content_sc);
                if fence_fd >= 0 {
                    let prev = ctx.last_release_fence.swap(fence_fd, Ordering::AcqRel);
                    if prev >= 0 {
                        libc::close(prev);
                    }
                }
            }
            if ctx.sc_acquired && !ctx.content_sc.is_null() {
                (a.sc_release)(ctx.content_sc);
            }
        }
    }

    #[derive(Copy, Clone, Debug, PartialEq, Eq)]
    struct ScLayerState {
        src_rect: ARect,
        dst_rect: ARect,
        out_w: u32,
        out_h: u32,
        opaque: bool,
        is_letterboxed: bool,
    }

    pub(crate) struct SurfaceControlPresenter {
        content_sc: *mut ASurfaceControl,
        bg_sc: *mut ASurfaceControl,
        bound_win: *mut ANativeWindow,
        failed_win: *mut ANativeWindow,
        last_release_fence: Arc<AtomicI32>,
        last_layer_state: Option<ScLayerState>,
        had_partial_damage: bool,
        logged_active: bool,
    }

    impl SurfaceControlPresenter {
        pub(crate) fn new() -> Self {
            Self {
                content_sc: ptr::null_mut(),
                bg_sc: ptr::null_mut(),
                bound_win: ptr::null_mut(),
                failed_win: ptr::null_mut(),
                last_release_fence: Arc::new(AtomicI32::new(-1)),
                last_layer_state: None,
                had_partial_damage: false,
                logged_active: false,
            }
        }

        pub(crate) fn has_surface(&self) -> bool {
            !self.content_sc.is_null() && !self.bound_win.is_null()
        }

        pub(crate) fn bound_win(&self) -> *mut ANativeWindow {
            self.bound_win
        }

        pub(crate) fn unbind_surface(&mut self) {
            if self.content_sc.is_null() && self.bg_sc.is_null() && self.bound_win.is_null() {
                return;
            }
            if let Some(a) = api() {
                unsafe {
                    if !self.content_sc.is_null() || !self.bg_sc.is_null() {
                        let tx = (a.tx_create)();
                        if !tx.is_null() {
                            if !self.content_sc.is_null() {
                                (a.tx_reparent)(tx, self.content_sc, ptr::null_mut());
                            }
                            if !self.bg_sc.is_null() {
                                (a.tx_reparent)(tx, self.bg_sc, ptr::null_mut());
                            }
                            (a.tx_apply)(tx);
                            (a.tx_delete)(tx);
                        }
                    }
                    if !self.content_sc.is_null() {
                        (a.sc_release)(self.content_sc);
                    }
                    if !self.bg_sc.is_null() {
                        (a.sc_release)(self.bg_sc);
                    }
                }
            }
            self.content_sc = ptr::null_mut();
            self.bg_sc = ptr::null_mut();
            if !self.bound_win.is_null() {
                unsafe { ANativeWindow_release(self.bound_win) };
                self.bound_win = ptr::null_mut();
            }
            let prev = self.last_release_fence.swap(-1, Ordering::AcqRel);
            if prev >= 0 {
                unsafe { libc::close(prev) };
            }
            self.last_layer_state = None;
            self.had_partial_damage = false;
            self.logged_active = false;
        }

        fn ensure_bound(&mut self, a: &ScApi, win: *mut ANativeWindow) -> bool {
            if win == self.bound_win && !self.content_sc.is_null() {
                return true;
            }
            if win == self.failed_win {
                return false;
            }
            self.unbind_surface();
            let content_sc = unsafe { (a.sc_create_from_window)(win, c"caracal-content".as_ptr()) };
            if content_sc.is_null() {
                self.failed_win = win;
                log_info("SurfaceControlPresenter: surface lacks SurfaceControl support (e.g. ImageReader); falling back");
                return false;
            }
            let bg_sc = unsafe { (a.sc_create_from_window)(win, c"caracal-bg".as_ptr()) };
            unsafe { ANativeWindow_acquire(win) };
            self.bound_win = win;
            self.content_sc = content_sc;
            self.bg_sc = bg_sc;
            self.failed_win = ptr::null_mut();
            true
        }

        /// Presents `ahb` directly via SurfaceFlinger.
        ///
        /// On `Ok`, `ASurfaceTransaction_setBuffer` took ownership of `acquire_fence_fd`
        /// (when `>= 0`) and the returned `Option<RawFd>` is the previous release fence.
        /// On `Err`, `acquire_fence_fd` is untouched so the caller can fall back to GL.
        #[allow(clippy::too_many_arguments)]
        pub(crate) unsafe fn present_ahb(
            &mut self,
            win: *mut ANativeWindow,
            ahb: *mut AHardwareBuffer,
            src_w: u32,
            src_h: u32,
            out_w: u32,
            out_h: u32,
            opaque: bool,
            damage: Option<PresentDamage>,
            acquire_fence_fd: RawFd,
        ) -> Result<Option<RawFd>, ()> {
            if win.is_null() || ahb.is_null() || src_w == 0 || src_h == 0 {
                return Err(());
            }
            let Some(a) = api() else {
                return Err(());
            };
            if !self.ensure_bound(a, win) {
                return Err(());
            }
            let tx = (a.tx_create)();
            if tx.is_null() {
                return Err(());
            }

            let (src_rect, dst_rect) = compute_sc_geometry(src_w, src_h, out_w, out_h);
            let is_letterboxed = out_w > 0
                && out_h > 0
                && (dst_rect.left > 0
                    || dst_rect.top > 0
                    || dst_rect.right < out_w as i32
                    || dst_rect.bottom < out_h as i32);
            let new_state = ScLayerState {
                src_rect,
                dst_rect,
                out_w,
                out_h,
                opaque,
                is_letterboxed,
            };
            let layer_changed = self.last_layer_state != Some(new_state);

            if layer_changed {
                if !self.bg_sc.is_null() {
                    if is_letterboxed {
                        let full_dst = ARect {
                            left: 0,
                            top: 0,
                            right: out_w as i32,
                            bottom: out_h as i32,
                        };
                        (a.tx_set_visibility)(tx, self.bg_sc, ASURFACE_TRANSACTION_VISIBILITY_SHOW);
                        (a.tx_set_z_order)(tx, self.bg_sc, -1);
                        (a.tx_set_color)(
                            tx,
                            self.bg_sc,
                            0x14 as f32 / 255.0,
                            0x1A as f32 / 255.0,
                            0x24 as f32 / 255.0,
                            1.0,
                            ADATASPACE_SRGB,
                        );
                        (a.tx_set_geometry)(tx, self.bg_sc, &full_dst, &full_dst, 0);
                    } else {
                        (a.tx_set_visibility)(tx, self.bg_sc, ASURFACE_TRANSACTION_VISIBILITY_HIDE);
                    }
                }

                (a.tx_set_visibility)(tx, self.content_sc, ASURFACE_TRANSACTION_VISIBILITY_SHOW);
                (a.tx_set_z_order)(tx, self.content_sc, 0);
                (a.tx_set_geometry)(tx, self.content_sc, &src_rect, &dst_rect, 0);
                (a.tx_set_buffer_transparency)(
                    tx,
                    self.content_sc,
                    if opaque {
                        ASURFACE_TRANSACTION_TRANSPARENCY_OPAQUE
                    } else {
                        ASURFACE_TRANSACTION_TRANSPARENCY_TRANSPARENT
                    },
                );
            }
            if let Some(set_dmg) = a.tx_set_damage_region {
                let partial = if layer_changed {
                    None
                } else {
                    clamp_damage_to_arect(damage, src_w, src_h)
                };
                if let Some(dmg_rect) = partial {
                    set_dmg(tx, self.content_sc, &dmg_rect, 1);
                    self.had_partial_damage = true;
                } else if self.had_partial_damage || layer_changed {
                    set_dmg(tx, self.content_sc, ptr::null(), 0);
                    self.had_partial_damage = false;
                }
            }
            (a.tx_set_buffer)(tx, self.content_sc, ahb, acquire_fence_fd);

            if let Some(acq) = a.sc_acquire {
                acq(self.content_sc);
                let ctx = Box::new(OnCompleteCtx {
                    content_sc: self.content_sc,
                    sc_acquired: true,
                    last_release_fence: Arc::clone(&self.last_release_fence),
                });
                (a.tx_set_on_complete)(tx, Box::into_raw(ctx).cast(), on_tx_complete);
            }
            (a.tx_apply)(tx);
            (a.tx_delete)(tx);
            self.last_layer_state = Some(new_state);

            if !self.logged_active {
                self.logged_active = true;
                log_info(
                    "SurfaceControlPresenter: direct zero-copy AHardwareBuffer HWC scanout active",
                );
            }
            let prev_rel = self.last_release_fence.swap(-1, Ordering::AcqRel);
            Ok((prev_rel >= 0).then_some(prev_rel))
        }
    }

    impl Drop for SurfaceControlPresenter {
        fn drop(&mut self) {
            self.unbind_surface();
        }
    }
}

#[cfg(not(target_os = "android"))]
mod host_stub {
    use std::os::unix::io::RawFd;
    use std::ptr;

    use caracal_proto::PresentDamage;

    use super::AHardwareBuffer;
    use crate::broker::ANativeWindow;

    pub(crate) fn surface_control_available() -> bool {
        false
    }

    pub(crate) struct AhbImportCache;

    impl AhbImportCache {
        pub(crate) fn new() -> Self {
            Self
        }

        pub(crate) fn get_or_import(
            &mut self,
            _token: u64,
            _session_dir: &str,
        ) -> *mut AHardwareBuffer {
            ptr::null_mut()
        }

        pub(crate) fn sample_pixel00_rgba(_buf: *mut AHardwareBuffer) -> Option<u32> {
            None
        }

        pub(crate) fn clear(&mut self) {}
    }

    pub(crate) struct SurfaceControlPresenter;

    impl SurfaceControlPresenter {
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
            _ahb: *mut AHardwareBuffer,
            _src_w: u32,
            _src_h: u32,
            _out_w: u32,
            _out_h: u32,
            _opaque: bool,
            _damage: Option<PresentDamage>,
            _acquire_fence_fd: RawFd,
        ) -> Result<Option<RawFd>, ()> {
            Err(())
        }
    }
}

#[cfg(target_os = "android")]
pub(crate) use android_sc::{surface_control_available, AhbImportCache, SurfaceControlPresenter};
#[cfg(not(target_os = "android"))]
pub(crate) use host_stub::{surface_control_available, AhbImportCache, SurfaceControlPresenter};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_gpu_sock_path_handles_session_and_fallback() {
        assert_eq!(
            resolve_gpu_sock_path("/data/user/0/dev.caracal.app/files/run/session"),
            Some(String::from(
                "/data/user/0/dev.caracal.app/files/run/caps/gpu.sock"
            ))
        );
        assert_eq!(
            resolve_gpu_sock_path("/tmp/run/session/"),
            Some(String::from("/tmp/run/caps/gpu.sock"))
        );
        assert_eq!(
            resolve_gpu_sock_path("/session"),
            Some(String::from("/caps/gpu.sock"))
        );
        assert_eq!(resolve_gpu_sock_path(""), None);
    }

    #[test]
    fn compute_sc_geometry_handles_identity_and_letterbox() {
        let (s1, d1) = compute_sc_geometry(640, 480, 0, 0);
        assert_eq!((s1.left, s1.top, s1.right, s1.bottom), (0, 0, 640, 480));
        assert_eq!((d1.left, d1.top, d1.right, d1.bottom), (0, 0, 640, 480));

        let (s2, d2) = compute_sc_geometry(800, 400, 800, 600);
        assert_eq!((s2.left, s2.top, s2.right, s2.bottom), (0, 0, 800, 400));
        assert_eq!((d2.left, d2.top, d2.right, d2.bottom), (0, 100, 800, 500));
    }

    #[test]
    fn ahb_cache_core_lru_eviction_and_replace() {
        let mut cache = AhbCacheCore::new(2);
        assert_eq!(cache.insert(1, "a"), None);
        assert_eq!(cache.insert(2, "b"), None);
        assert_eq!(cache.get(1), Some(&"a"));
        // 2 is now LRU, so inserting 3 evicts "b".
        assert_eq!(cache.insert(3, "c"), Some("b"));
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.get(2), None);
        assert_eq!(cache.get(1), Some(&"a"));
        // Replacing existing token returns old value without growing.
        assert_eq!(cache.insert(1, "a2"), Some("a"));
        assert_eq!(cache.len(), 2);
        let drained = cache.drain_all();
        assert_eq!(drained, vec!["c", "a2"]);
        assert_eq!(cache.len(), 0);
    }

    #[test]
    fn clamp_damage_to_arect_filters_full_oob_and_bad_magic() {
        let partial = PresentDamage {
            magic: MAGIC_TRLR,
            seq: 1,
            x: 10,
            y: 20,
            width: 30,
            height: 40,
            reserved: [0; 2],
        };
        assert_eq!(
            clamp_damage_to_arect(Some(partial), 100, 100),
            Some(ARect {
                left: 10,
                top: 20,
                right: 40,
                bottom: 60
            })
        );
        // Clamps right/bottom edge.
        let clip = PresentDamage {
            x: 80,
            y: 70,
            width: 50,
            height: 50,
            ..partial
        };
        assert_eq!(
            clamp_damage_to_arect(Some(clip), 100, 100),
            Some(ARect {
                left: 80,
                top: 70,
                right: 100,
                bottom: 100
            })
        );
        // Full frame returns None.
        let full = PresentDamage {
            x: 0,
            y: 0,
            width: 100,
            height: 100,
            ..partial
        };
        assert_eq!(clamp_damage_to_arect(Some(full), 100, 100), None);
        // Out of bounds / bad magic / empty return None.
        assert_eq!(
            clamp_damage_to_arect(Some(PresentDamage { x: 100, ..partial }), 100, 100),
            None
        );
        assert_eq!(
            clamp_damage_to_arect(
                Some(PresentDamage {
                    magic: 0,
                    ..partial
                }),
                100,
                100
            ),
            None
        );
        assert_eq!(
            clamp_damage_to_arect(
                Some(PresentDamage {
                    width: 0,
                    ..partial
                }),
                100,
                100
            ),
            None
        );
        assert_eq!(clamp_damage_to_arect(None, 100, 100), None);
    }
}
