use core::mem::{size_of, zeroed};
use core::ptr;
use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::CString;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::io::RawFd;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use caracal_proto::{
    as_bytes, check_peercred, from_bytes_copy, recv_with_fds, send_with_fds, validate_cr3d_batch,
    Cr3dBatchHdr, Cr3dBlitCmd, Cr3dClearCmd, Cr3dCmdHdr, Cr3dCreateShaderCmd, Cr3dDestroyShaderCmd,
    Cr3dDispatchCmd, Cr3dDrawCmd, GpuReq, GpuResp, CARACAL_DMABUF_TOKEN_MASK, CR3D_OP_BLIT,
    CR3D_OP_CLEAR, CR3D_OP_CREATE_SHADER, CR3D_OP_DESTROY_SHADER, CR3D_OP_DISPATCH_COMPUTE,
    CR3D_OP_DRAW, CR3D_STAGE_COMPUTE, CR3D_STAGE_FRAGMENT, CR3D_STAGE_VERTEX,
    GPU_EXEC_CAP_AHB_SYNC, GPU_EXEC_CAP_VENUS_VTEST, GPU_EXEC_CAP_VK_BLIT, GPU_EXEC_CAP_VK_CLEAR,
    GPU_EXEC_CAP_VK_COMPUTE, GPU_EXEC_CAP_VK_GRAPHICS, GPU_FLAG_DAMAGE_RECT, GPU_FLAG_EXPORT_TOKEN,
    GPU_FLAG_RELEASE_TOKEN, GPU_FLAG_RETURN_FENCE, GPU_MAX_PAYLOAD, GPU_OP_CONTEXT_INIT,
    GPU_OP_EXECBUFFER, GPU_OP_EXPORT_AHB, GPU_OP_EXPORT_BLOB, GPU_OP_GET_CAPS, GPU_OP_GET_PARAM,
    GPU_OP_IMPORT_AHB, GPU_OP_IMPORT_FD, GPU_OP_PING, GPU_OP_RESOURCE_CREATE_3D,
    GPU_OP_RESOURCE_CREATE_BLOB, GPU_OP_RESOURCE_INFO, GPU_OP_RESOURCE_UNREF,
    GPU_OP_TRANSFER_FROM_HOST, GPU_OP_TRANSFER_TO_HOST, GPU_OP_WAIT, GPU_PARAM_AHB_SUPPORTED,
    GPU_PARAM_EXECBUFFER_CAPS, GPU_PARAM_MAX_CONTEXTS, GPU_PARAM_MAX_RESOURCES,
    GPU_PARAM_VULKAN_API, GPU_RESP_FLAG_HAS_FENCE, GPU_STATUS_ERR_INVALID, GPU_STATUS_ERR_NOMEM,
    GPU_STATUS_ERR_UNSUPPORTED, GPU_STATUS_OK, MAGIC_CR3D, MAGIC_GPU, PROTO_VERSION,
};

use crate::venus_vtest::VenusVtestBridge;
use crate::vk_exec::VkExecutor;
use crate::vulkan_probe::{probe_vulkan, VulkanInfo};

pub const MAX_CONTEXTS: usize = 64;
pub const MAX_RESOURCES: usize = 512;
const MAX_SHADERS_PER_CLIENT: usize = 128;
const MAX_EXPORTED_AHBS: usize = 128;
const ACCEPT_POLL_MS: i32 = 100;
const CLIENT_POLL_MS: i32 = 200;
const LISTEN_BACKLOG: i32 = 16;
const MAX_FENCE_HISTORY: usize = 4096;
const GPU_MAX_PAYLOAD_USIZE: usize = GPU_MAX_PAYLOAD as usize;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct DamageBox {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

fn unpack_damage_rect(arg0: u64, arg1: u64, width: u32, height: u32) -> DamageBox {
    let x = arg0 as u32;
    let y = (arg0 >> 32) as u32;
    let w = arg1 as u32;
    let h = (arg1 >> 32) as u32;
    if x >= width || y >= height || w == 0 || h == 0 {
        return DamageBox {
            x: 0,
            y: 0,
            w: 0,
            h: 0,
        };
    }
    let cw = w.min(width - x);
    let ch = h.min(height - y);
    DamageBox { x, y, w: cw, h: ch }
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn byte_range_to_rows(lo: usize, hi: usize, width: u32, height: u32) -> Option<DamageBox> {
    if lo >= hi || width == 0 || height == 0 {
        return None;
    }
    let row_bytes = (width as usize).checked_mul(4)?;
    if row_bytes == 0 {
        return None;
    }
    let y0 = lo / row_bytes;
    let y1 = hi.div_ceil(row_bytes).min(height as usize);
    if y0 >= height as usize || y0 >= y1 {
        return None;
    }
    Some(DamageBox {
        x: 0,
        y: y0 as u32,
        w: width,
        h: (y1 - y0) as u32,
    })
}

fn merge_dirty_range(cur: Option<(usize, usize)>, lo: usize, hi: usize) -> Option<(usize, usize)> {
    if lo >= hi {
        return cur;
    }
    Some(match cur {
        Some((prev_lo, prev_hi)) => (prev_lo.min(lo), prev_hi.max(hi)),
        None => (lo, hi),
    })
}

#[cfg(target_os = "android")]
mod ahb {
    use core::ffi::c_void;
    use core::ptr;
    use std::os::unix::io::RawFd;

    use super::DamageBox;

    #[repr(C)]
    #[derive(Copy, Clone, Debug)]
    pub struct ARect {
        pub left: i32,
        pub top: i32,
        pub right: i32,
        pub bottom: i32,
    }

    pub const AHARDWAREBUFFER_FORMAT_R8G8B8A8_UNORM: u32 = 1;
    pub const AHARDWAREBUFFER_FORMAT_BLOB: u32 = 0x21;
    pub const AHARDWAREBUFFER_USAGE_CPU_READ_OFTEN: u64 = 3;
    pub const AHARDWAREBUFFER_USAGE_CPU_WRITE_OFTEN: u64 = 3 << 4;
    pub const AHARDWAREBUFFER_USAGE_GPU_SAMPLED_IMAGE: u64 = 1 << 8;
    pub const AHARDWAREBUFFER_USAGE_GPU_COLOR_OUTPUT: u64 = 1 << 9;
    pub const AHARDWAREBUFFER_USAGE_COMPOSER_OVERLAY: u64 = 1 << 11;

    #[repr(C)]
    pub struct AHardwareBuffer {
        _opaque: [u8; 0],
    }

    #[repr(C)]
    #[derive(Copy, Clone, Debug, Default)]
    pub struct AHardwareBufferDesc {
        pub width: u32,
        pub height: u32,
        pub layers: u32,
        pub format: u32,
        pub usage: u64,
        pub stride: u32,
        pub rfu0: u32,
        pub rfu1: u64,
    }

    #[link(name = "android")]
    extern "C" {
        fn AHardwareBuffer_allocate(
            desc: *const AHardwareBufferDesc,
            out_buffer: *mut *mut AHardwareBuffer,
        ) -> i32;
        fn AHardwareBuffer_acquire(buffer: *mut AHardwareBuffer);
        fn AHardwareBuffer_describe(
            buffer: *const AHardwareBuffer,
            out_desc: *mut AHardwareBufferDesc,
        );
        fn AHardwareBuffer_lock(
            buffer: *mut AHardwareBuffer,
            usage: u64,
            fence: i32,
            rect: *const c_void,
            out_virtual_address: *mut *mut c_void,
        ) -> i32;
        fn AHardwareBuffer_unlock(buffer: *mut AHardwareBuffer, fence: *mut i32) -> i32;
        fn AHardwareBuffer_release(buffer: *mut AHardwareBuffer);
        fn AHardwareBuffer_sendHandleToUnixSocket(
            buffer: *const AHardwareBuffer,
            socket_fd: i32,
        ) -> i32;
        fn AHardwareBuffer_recvHandleFromUnixSocket(
            socket_fd: i32,
            out_buffer: *mut *mut AHardwareBuffer,
        ) -> i32;
    }

    pub fn try_alloc(width: u32, height: u32, size: usize, is_3d: bool) -> *mut AHardwareBuffer {
        let base_3d_usage = AHARDWAREBUFFER_USAGE_CPU_READ_OFTEN
            | AHARDWAREBUFFER_USAGE_CPU_WRITE_OFTEN
            | AHARDWAREBUFFER_USAGE_GPU_SAMPLED_IMAGE
            | AHARDWAREBUFFER_USAGE_GPU_COLOR_OUTPUT;
        let (desc_w, desc_h, format, usage) = if is_3d && width > 0 && height > 0 {
            (
                width,
                height,
                AHARDWAREBUFFER_FORMAT_R8G8B8A8_UNORM,
                base_3d_usage | AHARDWAREBUFFER_USAGE_COMPOSER_OVERLAY,
            )
        } else {
            let blob_len = u32::try_from(size.max(1)).unwrap_or(u32::MAX);
            (
                blob_len,
                1,
                AHARDWAREBUFFER_FORMAT_BLOB,
                AHARDWAREBUFFER_USAGE_CPU_READ_OFTEN | AHARDWAREBUFFER_USAGE_CPU_WRITE_OFTEN,
            )
        };

        let mut desc = AHardwareBufferDesc {
            width: desc_w,
            height: desc_h,
            layers: 1,
            format,
            usage,
            stride: 0,
            rfu0: 0,
            rfu1: 0,
        };
        let mut out: *mut AHardwareBuffer = ptr::null_mut();
        let mut rc = unsafe { AHardwareBuffer_allocate(&desc, &mut out) };
        if rc != 0 && is_3d && width > 0 && height > 0 {
            // Fallback without COMPOSER_OVERLAY on emulators / drivers that disallow it.
            desc.usage = base_3d_usage;
            out = ptr::null_mut();
            rc = unsafe { AHardwareBuffer_allocate(&desc, &mut out) };
        }
        if rc == 0 {
            out
        } else {
            ptr::null_mut()
        }
    }

    pub fn acquire(buf: *mut AHardwareBuffer) {
        if !buf.is_null() {
            unsafe { AHardwareBuffer_acquire(buf) };
        }
    }

    pub fn describe(buf: *const AHardwareBuffer) -> Option<AHardwareBufferDesc> {
        if buf.is_null() {
            return None;
        }
        let mut desc = AHardwareBufferDesc::default();
        unsafe { AHardwareBuffer_describe(buf, &mut desc) };
        Some(desc)
    }

    pub fn send_to_socket(buf: *const AHardwareBuffer, sock_fd: i32) -> Result<(), i32> {
        if buf.is_null() || sock_fd < 0 {
            return Err(-libc::EINVAL);
        }
        let rc = unsafe { AHardwareBuffer_sendHandleToUnixSocket(buf, sock_fd) };
        if rc == 0 {
            Ok(())
        } else {
            Err(rc)
        }
    }

    pub fn recv_from_socket(sock_fd: i32) -> Result<*mut AHardwareBuffer, i32> {
        if sock_fd < 0 {
            return Err(-libc::EINVAL);
        }
        let mut out: *mut AHardwareBuffer = ptr::null_mut();
        let rc = unsafe { AHardwareBuffer_recvHandleFromUnixSocket(sock_fd, &mut out) };
        if rc == 0 && !out.is_null() {
            Ok(out)
        } else {
            Err(if rc != 0 { rc } else { -libc::EIO })
        }
    }

    pub fn write_bytes_range(
        buf: *mut AHardwareBuffer,
        offset: usize,
        data: &[u8],
        want_fence: bool,
    ) -> Option<RawFd> {
        if buf.is_null() || data.is_empty() {
            return None;
        }
        let mut addr: *mut c_void = ptr::null_mut();
        let rc = unsafe {
            AHardwareBuffer_lock(
                buf,
                AHARDWAREBUFFER_USAGE_CPU_WRITE_OFTEN,
                -1,
                ptr::null(),
                &mut addr,
            )
        };
        if rc != 0 || addr.is_null() {
            return None;
        }
        let mut fence: i32 = -1;
        let fence_ptr: *mut i32 = if want_fence {
            &mut fence
        } else {
            ptr::null_mut()
        };
        unsafe {
            ptr::copy_nonoverlapping(data.as_ptr(), addr.cast::<u8>().add(offset), data.len());
            AHardwareBuffer_unlock(buf, fence_ptr);
        }
        (want_fence && fence >= 0).then_some(fence)
    }

    pub fn write_rgba_rect(
        buf: *mut AHardwareBuffer,
        width: u32,
        height: u32,
        stride_px: u32,
        data: &[u8],
        rect: DamageBox,
        want_fence: bool,
    ) -> Option<RawFd> {
        if buf.is_null() || width == 0 || height == 0 || data.is_empty() {
            return None;
        }
        if rect.x >= width || rect.y >= height || rect.w == 0 || rect.h == 0 {
            return None;
        }
        let rw = rect.w.min(width - rect.x);
        let rh = rect.h.min(height - rect.y);
        let is_full = rect.x == 0 && rect.y == 0 && rw == width && rh == height;
        let row_bytes = (width as usize).saturating_mul(4);
        let eff_stride_px = if stride_px >= width { stride_px } else { width };
        let dst_stride = (eff_stride_px as usize).saturating_mul(4);

        let a_rect = ARect {
            left: rect.x as i32,
            top: rect.y as i32,
            right: (rect.x + rw) as i32,
            bottom: (rect.y + rh) as i32,
        };
        let lock_rect: *const c_void = if is_full {
            ptr::null()
        } else {
            (&a_rect as *const ARect).cast()
        };

        let mut addr: *mut c_void = ptr::null_mut();
        let rc = unsafe {
            AHardwareBuffer_lock(
                buf,
                AHARDWAREBUFFER_USAGE_CPU_WRITE_OFTEN,
                -1,
                lock_rect,
                &mut addr,
            )
        };
        if rc != 0 || addr.is_null() {
            return None;
        }
        // AHardwareBuffer_lock always returns addr pointing to pixel (0, 0).
        let dst = addr.cast::<u8>();
        if rect.x == 0 && rw == width && dst_stride == row_bytes {
            let start = (rect.y as usize).saturating_mul(row_bytes);
            if start < data.len() {
                let copy_bytes = row_bytes
                    .saturating_mul(rh as usize)
                    .min(data.len() - start);
                unsafe {
                    ptr::copy_nonoverlapping(data.as_ptr().add(start), dst.add(start), copy_bytes);
                }
            }
        } else {
            let x_byte = (rect.x as usize).saturating_mul(4);
            let copy_row = (rw as usize).saturating_mul(4);
            let y_end = (rect.y as usize).saturating_add(rh as usize);
            for y in (rect.y as usize)..y_end {
                let src_off = y.saturating_mul(row_bytes).saturating_add(x_byte);
                if src_off >= data.len() {
                    break;
                }
                let n = copy_row.min(data.len() - src_off);
                let dst_off = y.saturating_mul(dst_stride).saturating_add(x_byte);
                unsafe {
                    ptr::copy_nonoverlapping(data.as_ptr().add(src_off), dst.add(dst_off), n);
                }
            }
        }
        let mut fence: i32 = -1;
        let fence_ptr: *mut i32 = if want_fence {
            &mut fence
        } else {
            ptr::null_mut()
        };
        unsafe {
            AHardwareBuffer_unlock(buf, fence_ptr);
        }
        (want_fence && fence >= 0).then_some(fence)
    }

    pub fn release(buf: *mut AHardwareBuffer) {
        if !buf.is_null() {
            unsafe { AHardwareBuffer_release(buf) };
        }
    }
}

#[derive(Debug)]
struct GpuResource {
    fd: RawFd,
    size: usize,
    width: u32,
    height: u32,
    map: *mut u8,
    map_len: usize,
    map_writable: bool,
    export_blob_exposed: bool,
    dirty_range: Option<(usize, usize)>,
    #[cfg(target_os = "android")]
    is_3d: bool,
    #[cfg(target_os = "android")]
    use_ahb: bool,
    #[cfg(target_os = "android")]
    ahb: *mut ahb::AHardwareBuffer,
    #[cfg(target_os = "android")]
    ahb_stride: u32,
    #[cfg(target_os = "android")]
    ahb_height: u32,
    #[cfg(target_os = "android")]
    ahb_dirty: bool,
    #[cfg(target_os = "android")]
    ahb_initialized: bool,
}

unsafe impl Send for GpuResource {}

fn try_mmap_fd(fd: RawFd, size: usize) -> (*mut u8, usize, bool) {
    if fd < 0 || size == 0 {
        return (ptr::null_mut(), 0, false);
    }
    let rw = unsafe {
        libc::mmap(
            ptr::null_mut(),
            size,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            fd,
            0,
        )
    };
    if rw != libc::MAP_FAILED {
        return (rw.cast::<u8>(), size, true);
    }
    let ro = unsafe {
        libc::mmap(
            ptr::null_mut(),
            size,
            libc::PROT_READ,
            libc::MAP_SHARED,
            fd,
            0,
        )
    };
    if ro != libc::MAP_FAILED {
        return (ro.cast::<u8>(), size, false);
    }
    (ptr::null_mut(), 0, false)
}

impl GpuResource {
    fn allocate(
        width: u32,
        height: u32,
        size: usize,
        is_3d: bool,
        use_ahb: bool,
    ) -> Result<Self, i32> {
        let fd = create_backing_fd(size)?;
        let (map, map_len, map_writable) = try_mmap_fd(fd, size);
        #[cfg(not(target_os = "android"))]
        let _ = (is_3d, use_ahb);

        Ok(Self {
            fd,
            size,
            width,
            height,
            map,
            map_len,
            map_writable,
            export_blob_exposed: false,
            dirty_range: None,
            #[cfg(target_os = "android")]
            is_3d,
            #[cfg(target_os = "android")]
            use_ahb,
            #[cfg(target_os = "android")]
            ahb: ptr::null_mut(),
            #[cfg(target_os = "android")]
            ahb_stride: width,
            #[cfg(target_os = "android")]
            ahb_height: height,
            #[cfg(target_os = "android")]
            ahb_dirty: false,
            #[cfg(target_os = "android")]
            ahb_initialized: false,
        })
    }

    fn from_imported_fd(fd: RawFd, fallback_size: usize) -> Result<Self, i32> {
        let mut st: libc::stat = unsafe { zeroed() };
        let rc = unsafe { libc::fstat(fd, &mut st) };
        let size = if rc == 0 && st.st_size > 0 {
            (st.st_size as usize).min(GPU_MAX_PAYLOAD_USIZE)
        } else {
            fallback_size.min(GPU_MAX_PAYLOAD_USIZE)
        };
        let (map, map_len, map_writable) = try_mmap_fd(fd, size);
        Ok(Self {
            fd,
            size,
            width: size as u32,
            height: 1,
            map,
            map_len,
            map_writable,
            export_blob_exposed: false,
            dirty_range: None,
            #[cfg(target_os = "android")]
            is_3d: false,
            #[cfg(target_os = "android")]
            use_ahb: false,
            #[cfg(target_os = "android")]
            ahb: ptr::null_mut(),
            #[cfg(target_os = "android")]
            ahb_stride: size as u32,
            #[cfg(target_os = "android")]
            ahb_height: 1,
            #[cfg(target_os = "android")]
            ahb_dirty: false,
            #[cfg(target_os = "android")]
            ahb_initialized: false,
        })
    }

    #[cfg(target_os = "android")]
    fn from_imported_ahb(buf: *mut ahb::AHardwareBuffer) -> Result<Self, i32> {
        let Some(desc) = ahb::describe(buf) else {
            return Err(-libc::EINVAL);
        };
        let is_3d = desc.format != ahb::AHARDWAREBUFFER_FORMAT_BLOB;
        let size = if is_3d {
            (desc.width as usize)
                .saturating_mul(desc.height as usize)
                .saturating_mul(4)
                .min(GPU_MAX_PAYLOAD_USIZE)
        } else {
            (desc.width as usize).min(GPU_MAX_PAYLOAD_USIZE)
        };
        Ok(Self {
            fd: -1,
            size,
            width: desc.width,
            height: desc.height,
            map: ptr::null_mut(),
            map_len: 0,
            map_writable: false,
            export_blob_exposed: false,
            dirty_range: None,
            is_3d,
            use_ahb: true,
            ahb: buf,
            ahb_stride: desc.stride.max(desc.width),
            ahb_height: desc.height,
            ahb_dirty: false,
            ahb_initialized: true,
        })
    }

    #[inline]
    fn as_slice(&self) -> Option<&[u8]> {
        if !self.map.is_null() && self.map_len >= self.size {
            Some(unsafe { core::slice::from_raw_parts(self.map, self.size) })
        } else {
            None
        }
    }

    #[inline]
    fn as_mut_slice(&mut self) -> Option<&mut [u8]> {
        if !self.map.is_null() && self.map_len >= self.size && self.map_writable {
            Some(unsafe { core::slice::from_raw_parts_mut(self.map, self.size) })
        } else {
            None
        }
    }

    #[inline]
    fn record_dirty_range(&mut self, lo: usize, hi: usize) {
        self.dirty_range = merge_dirty_range(self.dirty_range, lo, hi);
        self.mark_ahb_dirty();
    }

    #[inline]
    fn mark_ahb_dirty(&mut self) {
        #[cfg(target_os = "android")]
        {
            self.ahb_dirty = true;
        }
    }

    #[cfg(target_os = "android")]
    fn sync_ahb_region(
        &mut self,
        rect: Option<DamageBox>,
        byte_range: Option<(usize, usize)>,
        want_fence: bool,
    ) -> Option<RawFd> {
        if self.ahb.is_null() || self.fd < 0 {
            return None;
        }
        let copy_h = self.height.min(self.ahb_height.max(self.height));
        let owned;
        let src = if let Some(s) = self.as_slice() {
            s
        } else {
            owned = self.read_at(0, self.size).ok()?;
            &owned
        };
        if self.is_3d {
            let eff_rect = rect.unwrap_or(DamageBox {
                x: 0,
                y: 0,
                w: self.width,
                h: copy_h,
            });
            ahb::write_rgba_rect(
                self.ahb,
                self.width,
                copy_h,
                self.ahb_stride,
                src,
                eff_rect,
                want_fence,
            )
        } else if let Some((lo, hi)) = byte_range {
            let c_hi = hi.min(src.len());
            if lo >= c_hi {
                None
            } else {
                ahb::write_bytes_range(self.ahb, lo, &src[lo..c_hi], want_fence)
            }
        } else {
            ahb::write_bytes_range(self.ahb, 0, src, want_fence)
        }
    }

    #[inline]
    fn sync_ahb_from_backing(
        &mut self,
        damage: Option<DamageBox>,
        want_fence: bool,
    ) -> Option<RawFd> {
        #[cfg(target_os = "android")]
        {
            if self.ahb.is_null() || self.fd < 0 {
                return None;
            }
            if !self.ahb_initialized {
                let fence = self.sync_ahb_region(None, None, want_fence);
                self.ahb_initialized = true;
                self.dirty_range = None;
                self.ahb_dirty = false;
                return fence;
            }
            if let Some(rect) = damage {
                if self.is_3d {
                    let fence = if rect.w > 0 && rect.h > 0 {
                        self.sync_ahb_region(Some(rect), None, want_fence)
                    } else {
                        None
                    };
                    self.dirty_range = None;
                    self.ahb_dirty = false;
                    return fence;
                }
            }
            if !self.export_blob_exposed {
                let Some((lo, hi)) = self.dirty_range.take() else {
                    if !self.ahb_dirty {
                        return None;
                    }
                    self.ahb_dirty = false;
                    return self.sync_ahb_region(None, None, want_fence);
                };
                self.ahb_dirty = false;
                let fence = if self.is_3d {
                    match byte_range_to_rows(lo, hi, self.width, self.height) {
                        Some(rows) => self.sync_ahb_region(Some(rows), None, want_fence),
                        None => None,
                    }
                } else {
                    self.sync_ahb_region(None, Some((lo, hi)), want_fence)
                };
                return fence;
            }
            self.dirty_range = None;
            self.ahb_dirty = false;
            self.sync_ahb_region(None, None, want_fence)
        }
        #[cfg(not(target_os = "android"))]
        {
            let _ = (damage, want_fence);
            None
        }
    }

    #[cfg(target_os = "android")]
    fn ensure_ahb_synced(&mut self) -> *mut ahb::AHardwareBuffer {
        if !self.use_ahb {
            return ptr::null_mut();
        }
        if self.ahb.is_null() {
            self.ahb = ahb::try_alloc(self.width, self.height, self.size, self.is_3d);
            if self.ahb.is_null() {
                return ptr::null_mut();
            }
            if let Some(desc) = ahb::describe(self.ahb) {
                self.ahb_stride = desc.stride.max(self.width);
                self.ahb_height = desc.height.max(1);
            } else {
                self.ahb_stride = self.width;
                self.ahb_height = self.height.max(1);
            }
            self.ahb_initialized = false;
            self.ahb_dirty = true;
        }
        if !self.ahb_initialized || self.ahb_dirty {
            let _ = self.sync_ahb_region(None, None, false);
            self.ahb_initialized = true;
            self.dirty_range = None;
            self.ahb_dirty = false;
        }
        self.ahb
    }

    fn write_at(&mut self, offset: usize, data: &[u8]) -> Result<(), i32> {
        let end = offset.checked_add(data.len()).ok_or(-libc::EINVAL)?;
        if end > self.size {
            return Err(-libc::EINVAL);
        }
        if let Some(dst) = self.as_mut_slice() {
            dst[offset..end].copy_from_slice(data);
        } else {
            pwrite_all(self.fd, data, offset as libc::off_t)?;
        }
        self.record_dirty_range(offset, end);
        Ok(())
    }

    fn read_at(&self, offset: usize, len: usize) -> Result<Vec<u8>, i32> {
        if offset > self.size {
            return Err(-libc::EINVAL);
        }
        let actual = len.min(self.size - offset);
        if let Some(src) = self.as_slice() {
            return Ok(src[offset..offset + actual].to_vec());
        }
        let mut out = vec![0u8; actual];
        pread_all(self.fd, &mut out, offset as libc::off_t)?;
        Ok(out)
    }

    fn dims_packed(&self) -> u64 {
        u64::from(self.width) | (u64::from(self.height) << 32)
    }
}

impl Drop for GpuResource {
    fn drop(&mut self) {
        #[cfg(target_os = "android")]
        if !self.ahb.is_null() {
            ahb::release(self.ahb);
            self.ahb = ptr::null_mut();
        }
        if !self.map.is_null() && self.map_len > 0 {
            unsafe {
                libc::munmap(self.map.cast(), self.map_len);
            }
            self.map = ptr::null_mut();
            self.map_len = 0;
            self.map_writable = false;
        }
        if self.fd >= 0 {
            unsafe {
                libc::close(self.fd);
            }
            self.fd = -1;
        }
    }
}

struct ExportedAhb {
    owner_client: u64,
    #[allow(dead_code)]
    res_id: u64,
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    size: usize,
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    width: u32,
    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    height: u32,
    #[cfg(target_os = "android")]
    ahb: *mut ahb::AHardwareBuffer,
}

unsafe impl Send for ExportedAhb {}

#[cfg(target_os = "android")]
impl ExportedAhb {
    fn dims_packed(&self) -> u64 {
        u64::from(self.width) | (u64::from(self.height) << 32)
    }
}

impl Drop for ExportedAhb {
    fn drop(&mut self) {
        #[cfg(target_os = "android")]
        if !self.ahb.is_null() {
            ahb::release(self.ahb);
            self.ahb = ptr::null_mut();
        }
    }
}

struct ClientState {
    client_id: u64,
    contexts: BTreeSet<u64>,
    resources: BTreeMap<u64, GpuResource>,
    shaders: BTreeMap<u32, (u32, u64)>,
    exported_by_res: BTreeMap<u64, u64>,
    completed_fences: BTreeSet<u64>,
    last_auto_fence: u64,
    next_ctx_id: u64,
    next_res_id: u64,
    next_fence_id: u64,
}

impl ClientState {
    fn new(client_id: u64) -> Self {
        Self {
            client_id,
            contexts: BTreeSet::new(),
            resources: BTreeMap::new(),
            shaders: BTreeMap::new(),
            exported_by_res: BTreeMap::new(),
            completed_fences: BTreeSet::new(),
            last_auto_fence: 0,
            next_ctx_id: 1,
            next_res_id: 1,
            next_fence_id: 1,
        }
    }

    fn record_fence(&mut self, requested: u64) -> u64 {
        let fence = if requested != 0 {
            requested
        } else {
            let f = self.next_fence_id;
            self.next_fence_id = self.next_fence_id.wrapping_add(1).max(1);
            self.last_auto_fence = f;
            f
        };
        if self.completed_fences.len() >= MAX_FENCE_HISTORY {
            if let Some(oldest) = self.completed_fences.iter().next().copied() {
                self.completed_fences.remove(&oldest);
            }
        }
        self.completed_fences.insert(fence);
        fence
    }

    fn is_fence_completed(&self, fence: u64) -> bool {
        fence == 0
            || self.completed_fences.contains(&fence)
            || (self.last_auto_fence > 0 && fence <= self.last_auto_fence)
    }
}

struct SharedState {
    stop_flag: AtomicBool,
    active_clients: AtomicI32,
    request_count: AtomicU64,
    next_client_id: AtomicU64,
    next_export_token: AtomicU64,
    exported_ahbs: Mutex<BTreeMap<u64, ExportedAhb>>,
    expected_uid: u32,
    use_ahb: bool,
    gpu_info: VulkanInfo,
    vk_exec: Option<Arc<VkExecutor>>,
    execbuffer_caps: u64,
    caps_string: String,
    summary: String,
}

impl SharedState {
    fn alloc_export_token(&self) -> u64 {
        loop {
            let raw = self.next_export_token.fetch_add(1, Ordering::Relaxed);
            let token = raw & CARACAL_DMABUF_TOKEN_MASK;
            if token != 0 {
                return token;
            }
        }
    }

    fn release_token_if_owned(&self, token: u64, owner_client: u64) -> Option<u64> {
        let mut map = match self.exported_ahbs.lock() {
            Ok(m) => m,
            Err(e) => e.into_inner(),
        };
        if map
            .get(&token)
            .is_some_and(|e| e.owner_client == owner_client)
        {
            map.remove(&token).map(|e| e.res_id)
        } else {
            None
        }
    }

    fn remove_tokens(&self, tokens: impl IntoIterator<Item = u64>) {
        let mut map = match self.exported_ahbs.lock() {
            Ok(m) => m,
            Err(e) => e.into_inner(),
        };
        for t in tokens {
            map.remove(&t);
        }
    }
}

pub struct GpuServer {
    sock_path: PathBuf,
    shared: Arc<SharedState>,
    accept_thread: Option<JoinHandle<()>>,
    venus_bridge: Option<VenusVtestBridge>,
}

impl GpuServer {
    pub fn start(caps_dir: impl AsRef<Path>, use_ahb: bool) -> Result<Self, i32> {
        let dir = caps_dir.as_ref();
        ensure_dir_0700(dir)?;
        let sock_path = dir.join("gpu.sock");
        let listen_fd = bind_unix_socket(&sock_path)?;

        let gpu_info = probe_vulkan();
        let vk_exec = if gpu_info.vulkan {
            VkExecutor::try_new().map(Arc::new)
        } else {
            None
        };
        let venus_bridge = if gpu_info.vulkan {
            VenusVtestBridge::try_start(dir)
        } else {
            None
        };
        let mut execbuffer_caps = GPU_EXEC_CAP_AHB_SYNC;
        if vk_exec.is_some() {
            execbuffer_caps |= GPU_EXEC_CAP_VK_CLEAR
                | GPU_EXEC_CAP_VK_BLIT
                | GPU_EXEC_CAP_VK_GRAPHICS
                | GPU_EXEC_CAP_VK_COMPUTE;
        }
        if venus_bridge.is_some() {
            execbuffer_caps |= GPU_EXEC_CAP_VENUS_VTEST;
        }
        let effective_ahb = use_ahb && gpu_info.ahb_supported;
        let caps_string = gpu_info.caps_string_with_features(
            effective_ahb,
            vk_exec.is_some(),
            venus_bridge.is_some(),
        );
        let summary = caps_string.clone();

        let shared = Arc::new(SharedState {
            stop_flag: AtomicBool::new(false),
            active_clients: AtomicI32::new(0),
            request_count: AtomicU64::new(0),
            next_client_id: AtomicU64::new(1),
            next_export_token: AtomicU64::new(1),
            exported_ahbs: Mutex::new(BTreeMap::new()),
            expected_uid: unsafe { libc::getuid() },
            use_ahb: effective_ahb,
            gpu_info,
            vk_exec,
            execbuffer_caps,
            caps_string,
            summary,
        });

        let accept_shared = Arc::clone(&shared);
        let accept_sock_path = sock_path.clone();
        let mut venus_holder = venus_bridge;
        let accept_thread = thread::Builder::new()
            .name(String::from("caracal-gpu-accept"))
            .spawn(move || accept_loop(listen_fd, accept_shared, &accept_sock_path))
            .map_err(|_| {
                if let Some(ref mut vb) = venus_holder {
                    vb.stop();
                }
                unsafe {
                    libc::close(listen_fd);
                }
                unlink_quiet(&sock_path);
                -libc::EAGAIN
            })?;

        Ok(Self {
            sock_path,
            shared,
            accept_thread: Some(accept_thread),
            venus_bridge: venus_holder,
        })
    }

    pub fn socket_path(&self) -> &Path {
        &self.sock_path
    }

    pub fn summary(&self) -> &str {
        &self.shared.summary
    }

    pub fn caps_string(&self) -> &str {
        &self.shared.caps_string
    }

    pub fn gpu_info(&self) -> &VulkanInfo {
        &self.shared.gpu_info
    }

    pub fn active_clients(&self) -> i32 {
        self.shared.active_clients.load(Ordering::Relaxed)
    }

    pub fn request_count(&self) -> u64 {
        self.shared.request_count.load(Ordering::Relaxed)
    }

    pub fn stop(&mut self) {
        self.shared.stop_flag.store(true, Ordering::Release);
        if let Some(handle) = self.accept_thread.take() {
            let _ = handle.join();
        }
        if let Some(mut vb) = self.venus_bridge.take() {
            vb.stop();
        }
        unlink_quiet(&self.sock_path);
    }
}

impl Drop for GpuServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn accept_loop(listen_fd: RawFd, shared: Arc<SharedState>, sock_path: &Path) {
    let clients: Arc<Mutex<Vec<JoinHandle<()>>>> = Arc::new(Mutex::new(Vec::new()));
    while !shared.stop_flag.load(Ordering::Acquire) {
        prune_finished_clients(&clients);
        let mut pfd = libc::pollfd {
            fd: listen_fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let prc = unsafe { libc::poll(&mut pfd, 1, ACCEPT_POLL_MS) };
        if prc < 0 {
            if last_errno() == libc::EINTR {
                continue;
            }
            break;
        }
        if prc == 0 || (pfd.revents & libc::POLLIN) == 0 {
            continue;
        }

        let client_fd = unsafe { libc::accept(listen_fd, ptr::null_mut(), ptr::null_mut()) };
        if client_fd < 0 {
            if last_errno() == libc::EINTR || last_errno() == libc::EAGAIN {
                continue;
            }
            break;
        }
        unsafe {
            libc::fcntl(client_fd, libc::F_SETFD, libc::FD_CLOEXEC);
        }
        if check_peercred(client_fd, shared.expected_uid).is_err() {
            unsafe {
                libc::close(client_fd);
            }
            continue;
        }

        let client_shared = Arc::clone(&shared);
        if let Ok(handle) = thread::Builder::new()
            .name(String::from("caracal-gpu-client"))
            .spawn(move || handle_client(client_fd, client_shared))
        {
            if let Ok(mut list) = clients.lock() {
                list.push(handle);
            }
        } else {
            unsafe {
                libc::close(client_fd);
            }
        }
    }

    unsafe {
        libc::close(listen_fd);
    }
    unlink_quiet(sock_path);

    let handles = match clients.lock() {
        Ok(mut list) => core::mem::take(&mut *list),
        Err(e) => core::mem::take(&mut *e.into_inner()),
    };
    for h in handles {
        let _ = h.join();
    }
}

fn prune_finished_clients(clients: &Mutex<Vec<JoinHandle<()>>>) {
    if let Ok(mut list) = clients.lock() {
        let mut i = 0;
        while i < list.len() {
            if list[i].is_finished() {
                let h = list.swap_remove(i);
                let _ = h.join();
            } else {
                i += 1;
            }
        }
    }
}

struct ActiveClientGuard(Arc<SharedState>);

impl ActiveClientGuard {
    fn new(shared: Arc<SharedState>) -> Self {
        shared.active_clients.fetch_add(1, Ordering::Relaxed);
        Self(shared)
    }
}

impl Drop for ActiveClientGuard {
    fn drop(&mut self) {
        self.0.active_clients.fetch_sub(1, Ordering::Relaxed);
    }
}

const RX_SCRATCH_RETAIN_BYTES: usize = 65_536;
const RX_SCRATCH_SHRINK_THRESHOLD: usize = 256 * 1024;

fn handle_client(sock_fd: RawFd, shared: Arc<SharedState>) {
    let _guard = ActiveClientGuard::new(Arc::clone(&shared));
    set_socket_rcvtimeo(sock_fd, CLIENT_POLL_MS);
    let client_id = shared.next_client_id.fetch_add(1, Ordering::Relaxed);
    let mut state = ClientState::new(client_id);
    let mut rx_scratch: Vec<u8> = Vec::new();

    while !shared.stop_flag.load(Ordering::Acquire) {
        let Some((req, mut recvd_fd)) = recv_req_header(sock_fd, &shared.stop_flag) else {
            break;
        };
        shared.request_count.fetch_add(1, Ordering::Relaxed);

        let payload_len = req.payload_len as usize;
        let hdr_valid = req.magic == MAGIC_GPU && req.version == PROTO_VERSION;

        if hdr_valid && req.opcode == GPU_OP_TRANSFER_TO_HOST {
            let offset = usize::try_from(req.arg0).unwrap_or(usize::MAX);
            let end_opt = offset.checked_add(payload_len);
            let resp = match (state.resources.get_mut(&req.res_id), end_opt) {
                (Some(res), Some(end)) if end <= res.size => {
                    if payload_len == 0 {
                        ok_resp(0, 0, 0)
                    } else if let Some(dst) = res.as_mut_slice() {
                        if !recv_exact_no_fds(sock_fd, &mut dst[offset..end], &shared.stop_flag) {
                            close_fd_opt(&mut recvd_fd);
                            break;
                        }
                        res.record_dirty_range(offset, end);
                        ok_resp(payload_len as u64, 0, 0)
                    } else {
                        rx_scratch.resize(payload_len, 0);
                        if !recv_exact_no_fds(
                            sock_fd,
                            &mut rx_scratch[..payload_len],
                            &shared.stop_flag,
                        ) {
                            close_fd_opt(&mut recvd_fd);
                            break;
                        }
                        let write_ok = if res.fd >= 0 {
                            res.write_at(offset, &rx_scratch[..payload_len]).is_ok()
                        } else {
                            #[cfg(target_os = "android")]
                            {
                                if !res.ahb.is_null() {
                                    let _ = ahb::write_bytes_range(
                                        res.ahb,
                                        offset,
                                        &rx_scratch[..payload_len],
                                        false,
                                    );
                                    true
                                } else {
                                    false
                                }
                            }
                            #[cfg(not(target_os = "android"))]
                            {
                                false
                            }
                        };
                        let r = if write_ok {
                            ok_resp(payload_len as u64, 0, 0)
                        } else {
                            err_resp(GPU_STATUS_ERR_INVALID)
                        };
                        if rx_scratch.capacity() > RX_SCRATCH_SHRINK_THRESHOLD {
                            rx_scratch.shrink_to(RX_SCRATCH_RETAIN_BYTES);
                        }
                        r
                    }
                }
                _ => {
                    if payload_len > 0
                        && !drain_payload(sock_fd, payload_len, &shared.stop_flag, &mut recvd_fd)
                    {
                        close_fd_opt(&mut recvd_fd);
                        break;
                    }
                    err_resp(GPU_STATUS_ERR_INVALID)
                }
            };
            close_fd_opt(&mut recvd_fd);
            if write_all(sock_fd, as_bytes(&resp)).is_err() {
                break;
            }
            continue;
        }

        if hdr_valid && req.opcode == GPU_OP_TRANSFER_FROM_HOST {
            if payload_len > 0
                && !drain_payload(sock_fd, payload_len, &shared.stop_flag, &mut recvd_fd)
            {
                close_fd_opt(&mut recvd_fd);
                break;
            }
            close_fd_opt(&mut recvd_fd);
            let req_len = req.arg0.min(u64::from(GPU_MAX_PAYLOAD)) as usize;
            let offset = usize::try_from(req.arg1).unwrap_or(usize::MAX);
            let send_ok = match state.resources.get(&req.res_id) {
                Some(res) if offset <= res.size => {
                    let actual = req_len.min(res.size - offset);
                    let resp = ok_resp(actual as u64, 0, actual);
                    if let Some(src) = res.as_slice() {
                        write_all_vectored(sock_fd, as_bytes(&resp), &src[offset..offset + actual])
                            .is_ok()
                    } else if let Ok(bytes) = res.read_at(offset, actual) {
                        write_all_vectored(sock_fd, as_bytes(&resp), &bytes).is_ok()
                    } else {
                        let e = err_resp(GPU_STATUS_ERR_INVALID);
                        write_all(sock_fd, as_bytes(&e)).is_ok()
                    }
                }
                _ => {
                    let e = err_resp(GPU_STATUS_ERR_INVALID);
                    write_all(sock_fd, as_bytes(&e)).is_ok()
                }
            };
            if !send_ok {
                break;
            }
            continue;
        }

        if hdr_valid && req.opcode == GPU_OP_EXPORT_AHB {
            if payload_len > 0
                && !drain_payload(sock_fd, payload_len, &shared.stop_flag, &mut recvd_fd)
            {
                close_fd_opt(&mut recvd_fd);
                break;
            }
            close_fd_opt(&mut recvd_fd);
            if !handle_export_ahb_socket(sock_fd, &shared, &mut state, &req) {
                break;
            }
            continue;
        }

        if hdr_valid && req.opcode == GPU_OP_IMPORT_AHB {
            if payload_len > 0
                && !drain_payload(sock_fd, payload_len, &shared.stop_flag, &mut recvd_fd)
            {
                close_fd_opt(&mut recvd_fd);
                break;
            }
            close_fd_opt(&mut recvd_fd);
            let resp = handle_import_ahb_socket(sock_fd, &mut state);
            if write_all(sock_fd, as_bytes(&resp)).is_err() {
                break;
            }
            continue;
        }

        if payload_len > 0 {
            rx_scratch.resize(payload_len, 0);
            if !recv_exact_capturing_fd(
                sock_fd,
                &mut rx_scratch[..payload_len],
                &shared.stop_flag,
                &mut recvd_fd,
            ) {
                close_fd_opt(&mut recvd_fd);
                break;
            }
        }
        let payload = if payload_len > 0 {
            &rx_scratch[..payload_len]
        } else {
            &[]
        };

        let (resp, resp_payload, export_fd) =
            dispatch_request(&shared, &mut state, &req, payload, recvd_fd);

        if rx_scratch.capacity() > RX_SCRATCH_SHRINK_THRESHOLD {
            rx_scratch.shrink_to(RX_SCRATCH_RETAIN_BYTES);
        }

        let send_ok = if let Some((efd, close_after_send)) = export_fd {
            let ok = send_with_fds(sock_fd, as_bytes(&resp), &[efd]).is_ok();
            if close_after_send && efd >= 0 {
                unsafe {
                    libc::close(efd);
                }
            }
            ok
        } else {
            write_all_vectored(sock_fd, as_bytes(&resp), &resp_payload).is_ok()
        };
        if !send_ok {
            break;
        }
    }

    if !state.shaders.is_empty() {
        if let Some(ref exec) = shared.vk_exec {
            for (_, (_, module)) in core::mem::take(&mut state.shaders) {
                exec.destroy_shader(module);
            }
        }
    }
    if !state.exported_by_res.is_empty() {
        let tokens: Vec<u64> = state.exported_by_res.values().copied().collect();
        shared.remove_tokens(tokens);
    }
    drop(state);
    unsafe {
        libc::close(sock_fd);
    }
}

fn ok_resp(value0: u64, value1: u64, payload_len: usize) -> GpuResp {
    GpuResp {
        magic: MAGIC_GPU,
        version: PROTO_VERSION,
        status: GPU_STATUS_OK,
        flags: 0,
        payload_len: payload_len as u32,
        value0,
        value1,
    }
}

fn err_resp(status: u16) -> GpuResp {
    GpuResp {
        magic: MAGIC_GPU,
        version: PROTO_VERSION,
        status,
        flags: 0,
        payload_len: 0,
        value0: 0,
        value1: 0,
    }
}

fn close_fd_opt(fd: &mut Option<RawFd>) {
    if let Some(f) = fd.take() {
        if f >= 0 {
            unsafe {
                libc::close(f);
            }
        }
    }
}

fn dispatch_request(
    shared: &SharedState,
    state: &mut ClientState,
    req: &GpuReq,
    payload: &[u8],
    mut recvd_fd: Option<RawFd>,
) -> (GpuResp, Vec<u8>, Option<(RawFd, bool)>) {
    let result = if req.magic != MAGIC_GPU || req.version != PROTO_VERSION {
        (err_resp(GPU_STATUS_ERR_INVALID), Vec::new(), None)
    } else {
        match req.opcode {
            GPU_OP_PING => (ok_resp(req.arg0, 0, 0), Vec::new(), None),
            GPU_OP_GET_PARAM => handle_get_param(shared, req.arg0),
            GPU_OP_GET_CAPS => {
                let bytes = shared.caps_string.as_bytes().to_vec();
                (ok_resp(bytes.len() as u64, 0, bytes.len()), bytes, None)
            }
            GPU_OP_CONTEXT_INIT => handle_context_init(state),
            GPU_OP_RESOURCE_CREATE_3D => handle_create_3d(shared, state, req),
            GPU_OP_RESOURCE_CREATE_BLOB => handle_create_blob(shared, state, req),
            GPU_OP_RESOURCE_UNREF => handle_unref(shared, state, req.res_id),
            GPU_OP_RESOURCE_INFO => handle_info(state, req.res_id),
            GPU_OP_EXPORT_BLOB => handle_export_blob(state, req.res_id),
            GPU_OP_IMPORT_FD => {
                let fd = recvd_fd.take();
                handle_import_fd(state, req.arg0, fd)
            }
            GPU_OP_EXECBUFFER => {
                if payload.len() >= size_of::<Cr3dBatchHdr>()
                    && payload[..4] == MAGIC_CR3D.to_le_bytes()
                {
                    if let Err(status) = execute_cr3d_batch(shared, state, payload) {
                        return (err_resp(status), Vec::new(), None);
                    }
                }
                let want_fence = (req.flags & GPU_FLAG_RETURN_FENCE) != 0;
                let has_damage = (req.flags & GPU_FLAG_DAMAGE_RECT) != 0;
                let fence_fd_opt = if req.res_id != 0 {
                    if let Some(res) = state.resources.get_mut(&req.res_id) {
                        let dmg = has_damage
                            .then(|| unpack_damage_rect(req.arg0, req.arg1, res.width, res.height));
                        res.sync_ahb_from_backing(dmg, want_fence)
                    } else {
                        None
                    }
                } else {
                    None
                };
                let fence = state.record_fence(req.fence_id);
                let mut resp = ok_resp(fence, payload.len() as u64, 0);
                let out_fd = fence_fd_opt.filter(|&f| f >= 0).map(|f| {
                    resp.flags |= GPU_RESP_FLAG_HAS_FENCE;
                    (f, true)
                });
                (resp, Vec::new(), out_fd)
            }
            GPU_OP_TRANSFER_TO_HOST => handle_transfer_to_host(state, req, payload),
            GPU_OP_TRANSFER_FROM_HOST => handle_transfer_from_host(state, req),
            GPU_OP_WAIT => {
                if state.is_fence_completed(req.fence_id) {
                    (ok_resp(req.fence_id, 0, 0), Vec::new(), None)
                } else {
                    (err_resp(GPU_STATUS_ERR_INVALID), Vec::new(), None)
                }
            }
            _ => (err_resp(GPU_STATUS_ERR_UNSUPPORTED), Vec::new(), None),
        }
    };
    close_fd_opt(&mut recvd_fd);
    result
}

fn handle_get_param(shared: &SharedState, key: u64) -> (GpuResp, Vec<u8>, Option<(RawFd, bool)>) {
    let val = match key {
        GPU_PARAM_VULKAN_API => u64::from(shared.gpu_info.api_version),
        GPU_PARAM_AHB_SUPPORTED => u64::from(shared.use_ahb),
        GPU_PARAM_MAX_CONTEXTS => MAX_CONTEXTS as u64,
        GPU_PARAM_MAX_RESOURCES => MAX_RESOURCES as u64,
        GPU_PARAM_EXECBUFFER_CAPS => shared.execbuffer_caps,
        _ => return (err_resp(GPU_STATUS_ERR_UNSUPPORTED), Vec::new(), None),
    };
    (ok_resp(val, 0, 0), Vec::new(), None)
}

fn execute_cr3d_batch(
    shared: &SharedState,
    state: &mut ClientState,
    payload: &[u8],
) -> Result<(), u16> {
    let cmd_count = validate_cr3d_batch(payload).map_err(|_| GPU_STATUS_ERR_INVALID)?;
    let exec = shared.vk_exec.as_ref().ok_or(GPU_STATUS_ERR_UNSUPPORTED)?;
    let hdr_sz = size_of::<Cr3dBatchHdr>();
    let cmd_hdr_sz = size_of::<Cr3dCmdHdr>();
    let mut off = hdr_sz;
    for _ in 0..cmd_count {
        let ch = from_bytes_copy::<Cr3dCmdHdr>(&payload[off..off + cmd_hdr_sz])
            .ok_or(GPU_STATUS_ERR_INVALID)?;
        off += cmd_hdr_sz;
        let p_end = off + ch.payload_len as usize;
        let body = &payload[off..p_end];
        off = p_end;
        exec_cr3d_cmd(exec, state, ch.opcode, body)?;
    }
    Ok(())
}

fn exec_cr3d_cmd(
    exec: &VkExecutor,
    state: &mut ClientState,
    opcode: u16,
    body: &[u8],
) -> Result<(), u16> {
    match opcode {
        CR3D_OP_CLEAR => {
            let cmd = from_bytes_copy::<Cr3dClearCmd>(body).ok_or(GPU_STATUS_ERR_INVALID)?;
            let res = state
                .resources
                .get_mut(&u64::from(cmd.res_id))
                .ok_or(GPU_STATUS_ERR_INVALID)?;
            let mut pixels = res
                .read_at(0, res.size)
                .map_err(|_| GPU_STATUS_ERR_INVALID)?;
            exec.exec_clear(res.width, res.height, &mut pixels, &cmd)?;
            res.write_at(0, &pixels).map_err(|_| GPU_STATUS_ERR_INVALID)
        }
        CR3D_OP_BLIT => {
            let cmd = from_bytes_copy::<Cr3dBlitCmd>(body).ok_or(GPU_STATUS_ERR_INVALID)?;
            let (sw, sh, src_pixels) = {
                let s = state
                    .resources
                    .get(&u64::from(cmd.src_res_id))
                    .ok_or(GPU_STATUS_ERR_INVALID)?;
                (
                    s.width,
                    s.height,
                    s.read_at(0, s.size).map_err(|_| GPU_STATUS_ERR_INVALID)?,
                )
            };
            let dst = state
                .resources
                .get_mut(&u64::from(cmd.dst_res_id))
                .ok_or(GPU_STATUS_ERR_INVALID)?;
            let mut dst_pixels = dst
                .read_at(0, dst.size)
                .map_err(|_| GPU_STATUS_ERR_INVALID)?;
            exec.exec_blit(
                sw,
                sh,
                &src_pixels,
                dst.width,
                dst.height,
                &mut dst_pixels,
                &cmd,
            )?;
            dst.write_at(0, &dst_pixels)
                .map_err(|_| GPU_STATUS_ERR_INVALID)
        }
        CR3D_OP_CREATE_SHADER => {
            if state.shaders.len() >= MAX_SHADERS_PER_CLIENT {
                return Err(GPU_STATUS_ERR_NOMEM);
            }
            let hsz = size_of::<Cr3dCreateShaderCmd>();
            let cmd = from_bytes_copy::<Cr3dCreateShaderCmd>(&body[..hsz])
                .ok_or(GPU_STATUS_ERR_INVALID)?;
            let code = &body[hsz..];
            let module = exec.create_shader(code)?;
            if let Some((_, old)) = state.shaders.insert(cmd.shader_id, (cmd.stage, module)) {
                exec.destroy_shader(old);
            }
            Ok(())
        }
        CR3D_OP_DESTROY_SHADER => {
            let cmd =
                from_bytes_copy::<Cr3dDestroyShaderCmd>(body).ok_or(GPU_STATUS_ERR_INVALID)?;
            if let Some((_, module)) = state.shaders.remove(&cmd.shader_id) {
                exec.destroy_shader(module);
            }
            Ok(())
        }
        CR3D_OP_DRAW => {
            let cmd = from_bytes_copy::<Cr3dDrawCmd>(body).ok_or(GPU_STATUS_ERR_INVALID)?;
            let &(vs_stage, vert_mod) = state
                .shaders
                .get(&cmd.vert_shader_id)
                .ok_or(GPU_STATUS_ERR_INVALID)?;
            let &(fs_stage, frag_mod) = state
                .shaders
                .get(&cmd.frag_shader_id)
                .ok_or(GPU_STATUS_ERR_INVALID)?;
            if vs_stage != CR3D_STAGE_VERTEX || fs_stage != CR3D_STAGE_FRAGMENT {
                return Err(GPU_STATUS_ERR_INVALID);
            }
            let vbo_bytes = if cmd.vbo_res_id != 0 {
                let vb = state
                    .resources
                    .get(&u64::from(cmd.vbo_res_id))
                    .ok_or(GPU_STATUS_ERR_INVALID)?;
                let off = cmd.vbo_offset as usize;
                let need = (cmd.vertex_count as usize)
                    .checked_mul(cmd.vertex_stride as usize)
                    .ok_or(GPU_STATUS_ERR_INVALID)?;
                if off.checked_add(need).is_none_or(|e| e > vb.size) {
                    return Err(GPU_STATUS_ERR_INVALID);
                }
                Some(vb.read_at(off, need).map_err(|_| GPU_STATUS_ERR_INVALID)?)
            } else {
                None
            };
            let dst = state
                .resources
                .get_mut(&u64::from(cmd.target_res_id))
                .ok_or(GPU_STATUS_ERR_INVALID)?;
            let mut pixels = dst
                .read_at(0, dst.size)
                .map_err(|_| GPU_STATUS_ERR_INVALID)?;
            exec.exec_draw(
                dst.width,
                dst.height,
                &mut pixels,
                vbo_bytes.as_deref(),
                vert_mod,
                frag_mod,
                &cmd,
            )?;
            dst.write_at(0, &pixels).map_err(|_| GPU_STATUS_ERR_INVALID)
        }
        CR3D_OP_DISPATCH_COMPUTE => {
            let cmd = from_bytes_copy::<Cr3dDispatchCmd>(body).ok_or(GPU_STATUS_ERR_INVALID)?;
            let &(cs_stage, comp_mod) = state
                .shaders
                .get(&cmd.comp_shader_id)
                .ok_or(GPU_STATUS_ERR_INVALID)?;
            if cs_stage != CR3D_STAGE_COMPUTE {
                return Err(GPU_STATUS_ERR_INVALID);
            }
            let mut s0 = {
                let r0 = state
                    .resources
                    .get(&u64::from(cmd.ssbo0_res_id))
                    .ok_or(GPU_STATUS_ERR_INVALID)?;
                r0.read_at(0, r0.size).map_err(|_| GPU_STATUS_ERR_INVALID)?
            };
            let mut s1 = if cmd.ssbo1_res_id != 0 && cmd.ssbo1_res_id != cmd.ssbo0_res_id {
                let r1 = state
                    .resources
                    .get(&u64::from(cmd.ssbo1_res_id))
                    .ok_or(GPU_STATUS_ERR_INVALID)?;
                Some(r1.read_at(0, r1.size).map_err(|_| GPU_STATUS_ERR_INVALID)?)
            } else {
                None
            };
            exec.exec_compute(comp_mod, &mut s0, s1.as_deref_mut(), &cmd)?;
            let r0 = state
                .resources
                .get_mut(&u64::from(cmd.ssbo0_res_id))
                .ok_or(GPU_STATUS_ERR_INVALID)?;
            r0.write_at(0, &s0).map_err(|_| GPU_STATUS_ERR_INVALID)?;
            if let Some(d1) = s1 {
                let r1 = state
                    .resources
                    .get_mut(&u64::from(cmd.ssbo1_res_id))
                    .ok_or(GPU_STATUS_ERR_INVALID)?;
                r1.write_at(0, &d1).map_err(|_| GPU_STATUS_ERR_INVALID)?;
            }
            Ok(())
        }
        _ => Err(GPU_STATUS_ERR_UNSUPPORTED),
    }
}

fn handle_context_init(state: &mut ClientState) -> (GpuResp, Vec<u8>, Option<(RawFd, bool)>) {
    if state.contexts.len() >= MAX_CONTEXTS {
        return (err_resp(GPU_STATUS_ERR_NOMEM), Vec::new(), None);
    }
    let id = state.next_ctx_id;
    state.next_ctx_id = state.next_ctx_id.wrapping_add(1).max(1);
    state.contexts.insert(id);
    (ok_resp(id, 0, 0), Vec::new(), None)
}

fn handle_create_3d(
    shared: &SharedState,
    state: &mut ClientState,
    req: &GpuReq,
) -> (GpuResp, Vec<u8>, Option<(RawFd, bool)>) {
    if state.resources.len() >= MAX_RESOURCES {
        return (err_resp(GPU_STATUS_ERR_NOMEM), Vec::new(), None);
    }
    let width = u32::try_from(req.arg0).unwrap_or(u32::MAX);
    let height = u32::try_from(req.arg1).unwrap_or(u32::MAX);
    let raw_size = if req.arg2 != 0 {
        req.arg2
    } else {
        u64::from(width)
            .saturating_mul(u64::from(height))
            .saturating_mul(4)
    };
    let size = raw_size.min(u64::from(GPU_MAX_PAYLOAD)) as usize;
    if size == 0 {
        return (err_resp(GPU_STATUS_ERR_INVALID), Vec::new(), None);
    }
    let Ok(res) = GpuResource::allocate(width, height, size, true, shared.use_ahb) else {
        return (err_resp(GPU_STATUS_ERR_NOMEM), Vec::new(), None);
    };
    let id = state.next_res_id;
    state.next_res_id = state.next_res_id.wrapping_add(1).max(1);
    state.resources.insert(id, res);
    (ok_resp(id, size as u64, 0), Vec::new(), None)
}

fn handle_create_blob(
    shared: &SharedState,
    state: &mut ClientState,
    req: &GpuReq,
) -> (GpuResp, Vec<u8>, Option<(RawFd, bool)>) {
    if state.resources.len() >= MAX_RESOURCES {
        return (err_resp(GPU_STATUS_ERR_NOMEM), Vec::new(), None);
    }
    let size = req.arg0.min(u64::from(GPU_MAX_PAYLOAD)) as usize;
    if size == 0 {
        return (err_resp(GPU_STATUS_ERR_INVALID), Vec::new(), None);
    }
    let Ok(res) = GpuResource::allocate(size as u32, 1, size, false, shared.use_ahb) else {
        return (err_resp(GPU_STATUS_ERR_NOMEM), Vec::new(), None);
    };
    let id = state.next_res_id;
    state.next_res_id = state.next_res_id.wrapping_add(1).max(1);
    state.resources.insert(id, res);
    (ok_resp(id, size as u64, 0), Vec::new(), None)
}

fn handle_unref(
    shared: &SharedState,
    state: &mut ClientState,
    res_id: u64,
) -> (GpuResp, Vec<u8>, Option<(RawFd, bool)>) {
    if let Some(token) = state.exported_by_res.remove(&res_id) {
        shared.remove_tokens(core::iter::once(token));
    }
    if state.resources.remove(&res_id).is_some() {
        (ok_resp(0, 0, 0), Vec::new(), None)
    } else {
        (err_resp(GPU_STATUS_ERR_INVALID), Vec::new(), None)
    }
}

fn handle_export_ahb_socket(
    sock_fd: RawFd,
    shared: &SharedState,
    state: &mut ClientState,
    req: &GpuReq,
) -> bool {
    if (req.flags & GPU_FLAG_RELEASE_TOKEN) != 0 {
        let token = req.arg0 & CARACAL_DMABUF_TOKEN_MASK;
        let resp = if token == 0 {
            err_resp(GPU_STATUS_ERR_INVALID)
        } else if let Some(res_id) = shared.release_token_if_owned(token, state.client_id) {
            state.exported_by_res.remove(&res_id);
            ok_resp(token, 0, 0)
        } else {
            err_resp(GPU_STATUS_ERR_INVALID)
        };
        return write_all(sock_fd, as_bytes(&resp)).is_ok();
    }

    if (req.flags & GPU_FLAG_EXPORT_TOKEN) != 0 {
        let resp = handle_export_ahb_token(shared, state, req.res_id);
        return write_all(sock_fd, as_bytes(&resp)).is_ok();
    }

    if req.res_id == 0 && req.arg0 != 0 {
        let token = req.arg0 & CARACAL_DMABUF_TOKEN_MASK;
        return handle_export_ahb_by_token(sock_fd, shared, token);
    }

    if req.res_id != 0 {
        return handle_export_ahb_direct(sock_fd, state, req.res_id);
    }

    write_all(sock_fd, as_bytes(&err_resp(GPU_STATUS_ERR_INVALID))).is_ok()
}

fn handle_export_ahb_token(shared: &SharedState, state: &mut ClientState, res_id: u64) -> GpuResp {
    let Some(res) = state.resources.get_mut(&res_id) else {
        return err_resp(GPU_STATUS_ERR_INVALID);
    };
    #[cfg(target_os = "android")]
    let ahb_ptr = {
        let p = res.ensure_ahb_synced();
        if p.is_null() {
            return err_resp(GPU_STATUS_ERR_UNSUPPORTED);
        }
        p
    };
    let dims = res.dims_packed();
    let size = res.size;
    let width = res.width;
    let height = res.height;

    if let Some(&existing) = state.exported_by_res.get(&res_id) {
        return ok_resp(existing, dims, 0);
    }

    let mut map = match shared.exported_ahbs.lock() {
        Ok(m) => m,
        Err(e) => e.into_inner(),
    };
    if map.len() >= MAX_EXPORTED_AHBS {
        return err_resp(GPU_STATUS_ERR_NOMEM);
    }
    let token = shared.alloc_export_token();
    #[cfg(target_os = "android")]
    ahb::acquire(ahb_ptr);
    map.insert(
        token,
        ExportedAhb {
            owner_client: state.client_id,
            res_id,
            size,
            width,
            height,
            #[cfg(target_os = "android")]
            ahb: ahb_ptr,
        },
    );
    drop(map);
    state.exported_by_res.insert(res_id, token);
    ok_resp(token, dims, 0)
}

fn handle_export_ahb_by_token(sock_fd: RawFd, shared: &SharedState, token: u64) -> bool {
    if token == 0 {
        return write_all(sock_fd, as_bytes(&err_resp(GPU_STATUS_ERR_INVALID))).is_ok();
    }
    #[cfg(target_os = "android")]
    {
        let entry = {
            let map = match shared.exported_ahbs.lock() {
                Ok(m) => m,
                Err(e) => e.into_inner(),
            };
            map.get(&token).map(|e| {
                ahb::acquire(e.ahb);
                (e.ahb, e.size as u64, e.dims_packed())
            })
        };
        let Some((ahb_ptr, size, dims)) = entry else {
            return write_all(sock_fd, as_bytes(&err_resp(GPU_STATUS_ERR_INVALID))).is_ok();
        };
        let resp = ok_resp(size, dims, 0);
        let ok = write_all(sock_fd, as_bytes(&resp)).is_ok()
            && ahb::send_to_socket(ahb_ptr, sock_fd).is_ok();
        ahb::release(ahb_ptr);
        ok
    }
    #[cfg(not(target_os = "android"))]
    {
        let exists = {
            let map = match shared.exported_ahbs.lock() {
                Ok(m) => m,
                Err(e) => e.into_inner(),
            };
            map.contains_key(&token)
        };
        let status = if exists {
            GPU_STATUS_ERR_UNSUPPORTED
        } else {
            GPU_STATUS_ERR_INVALID
        };
        write_all(sock_fd, as_bytes(&err_resp(status))).is_ok()
    }
}

fn handle_export_ahb_direct(sock_fd: RawFd, state: &mut ClientState, res_id: u64) -> bool {
    let Some(res) = state.resources.get_mut(&res_id) else {
        return write_all(sock_fd, as_bytes(&err_resp(GPU_STATUS_ERR_INVALID))).is_ok();
    };
    #[cfg(target_os = "android")]
    {
        let ahb_ptr = res.ensure_ahb_synced();
        if ahb_ptr.is_null() {
            return write_all(sock_fd, as_bytes(&err_resp(GPU_STATUS_ERR_UNSUPPORTED))).is_ok();
        }
        let resp = ok_resp(res.size as u64, res.dims_packed(), 0);
        write_all(sock_fd, as_bytes(&resp)).is_ok() && ahb::send_to_socket(ahb_ptr, sock_fd).is_ok()
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = res;
        write_all(sock_fd, as_bytes(&err_resp(GPU_STATUS_ERR_UNSUPPORTED))).is_ok()
    }
}

fn handle_import_ahb_socket(sock_fd: RawFd, state: &mut ClientState) -> GpuResp {
    #[cfg(target_os = "android")]
    {
        let Ok(ahb_ptr) = ahb::recv_from_socket(sock_fd) else {
            return err_resp(GPU_STATUS_ERR_INVALID);
        };
        if state.resources.len() >= MAX_RESOURCES {
            ahb::release(ahb_ptr);
            return err_resp(GPU_STATUS_ERR_NOMEM);
        }
        let Ok(res) = GpuResource::from_imported_ahb(ahb_ptr) else {
            ahb::release(ahb_ptr);
            return err_resp(GPU_STATUS_ERR_INVALID);
        };
        let size = res.size as u64;
        let id = state.next_res_id;
        state.next_res_id = state.next_res_id.wrapping_add(1).max(1);
        state.resources.insert(id, res);
        ok_resp(id, size, 0)
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (sock_fd, state);
        err_resp(GPU_STATUS_ERR_UNSUPPORTED)
    }
}

fn handle_info(state: &ClientState, res_id: u64) -> (GpuResp, Vec<u8>, Option<(RawFd, bool)>) {
    let Some(res) = state.resources.get(&res_id) else {
        return (err_resp(GPU_STATUS_ERR_INVALID), Vec::new(), None);
    };
    (
        ok_resp(res.size as u64, res.dims_packed(), 0),
        Vec::new(),
        None,
    )
}

fn handle_export_blob(
    state: &mut ClientState,
    res_id: u64,
) -> (GpuResp, Vec<u8>, Option<(RawFd, bool)>) {
    let Some(res) = state.resources.get_mut(&res_id) else {
        return (err_resp(GPU_STATUS_ERR_INVALID), Vec::new(), None);
    };
    res.export_blob_exposed = true;
    (
        ok_resp(res.size as u64, res.dims_packed(), 0),
        Vec::new(),
        Some((res.fd, false)),
    )
}

fn handle_import_fd(
    state: &mut ClientState,
    fallback_size: u64,
    fd_opt: Option<RawFd>,
) -> (GpuResp, Vec<u8>, Option<(RawFd, bool)>) {
    let Some(fd) = fd_opt.filter(|&f| f >= 0) else {
        return (err_resp(GPU_STATUS_ERR_INVALID), Vec::new(), None);
    };
    if state.resources.len() >= MAX_RESOURCES {
        unsafe {
            libc::close(fd);
        }
        return (err_resp(GPU_STATUS_ERR_NOMEM), Vec::new(), None);
    }
    let Ok(res) = GpuResource::from_imported_fd(fd, fallback_size as usize) else {
        unsafe {
            libc::close(fd);
        }
        return (err_resp(GPU_STATUS_ERR_INVALID), Vec::new(), None);
    };
    let size = res.size;
    let id = state.next_res_id;
    state.next_res_id = state.next_res_id.wrapping_add(1).max(1);
    state.resources.insert(id, res);
    (ok_resp(id, size as u64, 0), Vec::new(), None)
}

fn handle_transfer_to_host(
    state: &mut ClientState,
    req: &GpuReq,
    payload: &[u8],
) -> (GpuResp, Vec<u8>, Option<(RawFd, bool)>) {
    let Some(res) = state.resources.get_mut(&req.res_id) else {
        return (err_resp(GPU_STATUS_ERR_INVALID), Vec::new(), None);
    };
    let offset = usize::try_from(req.arg0).unwrap_or(usize::MAX);
    if res.write_at(offset, payload).is_err() {
        return (err_resp(GPU_STATUS_ERR_INVALID), Vec::new(), None);
    }
    (ok_resp(payload.len() as u64, 0, 0), Vec::new(), None)
}

fn handle_transfer_from_host(
    state: &ClientState,
    req: &GpuReq,
) -> (GpuResp, Vec<u8>, Option<(RawFd, bool)>) {
    let Some(res) = state.resources.get(&req.res_id) else {
        return (err_resp(GPU_STATUS_ERR_INVALID), Vec::new(), None);
    };
    let req_len = req.arg0.min(u64::from(GPU_MAX_PAYLOAD)) as usize;
    let offset = usize::try_from(req.arg1).unwrap_or(usize::MAX);
    let Ok(bytes) = res.read_at(offset, req_len) else {
        return (err_resp(GPU_STATUS_ERR_INVALID), Vec::new(), None);
    };
    (ok_resp(bytes.len() as u64, 0, bytes.len()), bytes, None)
}

fn set_socket_rcvtimeo(sock_fd: RawFd, timeout_ms: i32) {
    let tv = libc::timeval {
        tv_sec: (timeout_ms / 1000) as _,
        tv_usec: ((timeout_ms % 1000) * 1000) as _,
    };
    unsafe {
        let _ = libc::setsockopt(
            sock_fd,
            libc::SOL_SOCKET,
            libc::SO_RCVTIMEO,
            (&tv as *const libc::timeval).cast(),
            size_of::<libc::timeval>() as libc::socklen_t,
        );
    }
}

fn recv_exact_no_fds(sock_fd: RawFd, buf: &mut [u8], stop_flag: &AtomicBool) -> bool {
    let mut off = 0usize;
    while off < buf.len() {
        if stop_flag.load(Ordering::Acquire) {
            return false;
        }
        let n = unsafe { libc::recv(sock_fd, buf[off..].as_mut_ptr().cast(), buf.len() - off, 0) };
        if n > 0 {
            off += n as usize;
        } else if n == 0 {
            return false;
        } else {
            let e = last_errno();
            if e == libc::EINTR || e == libc::EAGAIN || e == libc::EWOULDBLOCK {
                continue;
            }
            return false;
        }
    }
    true
}

fn recv_exact_capturing_fd(
    sock_fd: RawFd,
    buf: &mut [u8],
    stop_flag: &AtomicBool,
    captured_fd: &mut Option<RawFd>,
) -> bool {
    let mut off = 0usize;
    while off < buf.len() {
        if stop_flag.load(Ordering::Acquire) {
            return false;
        }
        let mut fds = [-1 as RawFd; 4];
        let (n, fd_count) = match recv_with_fds(sock_fd, &mut buf[off..], &mut fds) {
            Ok(res) => res,
            Err(e) if e == -libc::EAGAIN || e == -libc::EWOULDBLOCK => continue,
            Err(_) => return false,
        };
        for &fd in &fds[..fd_count] {
            if captured_fd.is_none() && fd >= 0 {
                *captured_fd = Some(fd);
            } else if fd >= 0 {
                unsafe {
                    libc::close(fd);
                }
            }
        }
        if n == 0 {
            return false;
        }
        off += n;
    }
    true
}

fn recv_req_header(sock_fd: RawFd, stop_flag: &AtomicBool) -> Option<(GpuReq, Option<RawFd>)> {
    let mut hdr_buf = [0u8; size_of::<GpuReq>()];
    let mut captured_fd: Option<RawFd> = None;
    if !recv_exact_capturing_fd(sock_fd, &mut hdr_buf, stop_flag, &mut captured_fd) {
        close_fd_opt(&mut captured_fd);
        return None;
    }
    let req = from_bytes_copy::<GpuReq>(&hdr_buf)?;
    if req.payload_len > GPU_MAX_PAYLOAD {
        close_fd_opt(&mut captured_fd);
        let resp = err_resp(GPU_STATUS_ERR_INVALID);
        let _ = write_all(sock_fd, as_bytes(&resp));
        return None;
    }
    Some((req, captured_fd))
}

fn drain_payload(
    sock_fd: RawFd,
    mut remaining: usize,
    stop_flag: &AtomicBool,
    captured_fd: &mut Option<RawFd>,
) -> bool {
    let mut sink = [0u8; 8192];
    while remaining > 0 {
        let chunk = remaining.min(sink.len());
        if !recv_exact_capturing_fd(sock_fd, &mut sink[..chunk], stop_flag, captured_fd) {
            return false;
        }
        remaining -= chunk;
    }
    true
}

fn create_backing_fd(size: usize) -> Result<RawFd, i32> {
    let mut fd = unsafe {
        libc::syscall(
            libc::SYS_memfd_create,
            c"caracal-gpu".as_ptr(),
            libc::MFD_CLOEXEC,
        ) as RawFd
    };
    if fd < 0 {
        let path = CString::new("/tmp/caracal-gpu-XXXXXX").map_err(|_| -libc::EINVAL)?;
        let mut buf = path.into_bytes_with_nul();
        fd = unsafe { libc::mkostemp(buf.as_mut_ptr().cast(), libc::O_CLOEXEC) };
        if fd < 0 {
            return Err(-last_errno());
        }
        unsafe {
            libc::unlink(buf.as_ptr().cast());
        }
    }
    if size > 0 {
        let rc = unsafe { libc::ftruncate(fd, size as libc::off_t) };
        if rc != 0 {
            let err = -last_errno();
            unsafe {
                libc::close(fd);
            }
            return Err(err);
        }
    }
    Ok(fd)
}

fn pwrite_all(fd: RawFd, data: &[u8], base_off: libc::off_t) -> Result<(), i32> {
    let mut written = 0usize;
    while written < data.len() {
        let n = unsafe {
            libc::pwrite(
                fd,
                data[written..].as_ptr().cast(),
                data.len() - written,
                base_off + written as libc::off_t,
            )
        };
        if n < 0 {
            let err = last_errno();
            if err == libc::EINTR {
                continue;
            }
            return Err(-err);
        }
        if n == 0 {
            return Err(-libc::EIO);
        }
        written += n as usize;
    }
    Ok(())
}

fn pread_all(fd: RawFd, buf: &mut [u8], base_off: libc::off_t) -> Result<(), i32> {
    let mut read = 0usize;
    while read < buf.len() {
        let n = unsafe {
            libc::pread(
                fd,
                buf[read..].as_mut_ptr().cast(),
                buf.len() - read,
                base_off + read as libc::off_t,
            )
        };
        if n < 0 {
            let err = last_errno();
            if err == libc::EINTR {
                continue;
            }
            return Err(-err);
        }
        if n == 0 {
            return Err(-libc::EIO);
        }
        read += n as usize;
    }
    Ok(())
}

fn write_all_vectored(fd: RawFd, hdr: &[u8], body: &[u8]) -> Result<(), i32> {
    if body.is_empty() {
        return write_all(fd, hdr);
    }
    let total = hdr.len() + body.len();
    let mut sent = 0usize;
    while sent < total {
        let mut iovs = [
            libc::iovec {
                iov_base: ptr::null_mut(),
                iov_len: 0,
            },
            libc::iovec {
                iov_base: ptr::null_mut(),
                iov_len: 0,
            },
        ];
        let iov_len = if sent < hdr.len() {
            iovs[0].iov_base = hdr[sent..].as_ptr().cast_mut().cast();
            iovs[0].iov_len = hdr.len() - sent;
            iovs[1].iov_base = body.as_ptr().cast_mut().cast();
            iovs[1].iov_len = body.len();
            2
        } else {
            let body_off = sent - hdr.len();
            iovs[0].iov_base = body[body_off..].as_ptr().cast_mut().cast();
            iovs[0].iov_len = body.len() - body_off;
            1
        };
        let mut msg: libc::msghdr = unsafe { zeroed() };
        msg.msg_iov = iovs.as_mut_ptr();
        msg.msg_iovlen = iov_len as _;
        let n = unsafe { libc::sendmsg(fd, &msg, libc::MSG_NOSIGNAL) };
        if n < 0 {
            let err = last_errno();
            if err == libc::EINTR {
                continue;
            }
            return Err(-err);
        }
        if n == 0 {
            return Err(-libc::EPIPE);
        }
        sent += n as usize;
    }
    Ok(())
}

fn write_all(fd: RawFd, data: &[u8]) -> Result<(), i32> {
    let mut sent = 0usize;
    while sent < data.len() {
        let n = unsafe {
            libc::send(
                fd,
                data[sent..].as_ptr().cast(),
                data.len() - sent,
                libc::MSG_NOSIGNAL,
            )
        };
        if n < 0 {
            let err = last_errno();
            if err == libc::EINTR {
                continue;
            }
            return Err(-err);
        }
        if n == 0 {
            return Err(-libc::EPIPE);
        }
        sent += n as usize;
    }
    Ok(())
}

fn ensure_dir_0700(dir: &Path) -> Result<(), i32> {
    std::fs::create_dir_all(dir).map_err(|e| -e.raw_os_error().unwrap_or(libc::EIO))?;
    let c_dir = CString::new(dir.as_os_str().as_bytes()).map_err(|_| -libc::EINVAL)?;
    let rc = unsafe { libc::chmod(c_dir.as_ptr(), 0o700) };
    if rc != 0 {
        return Err(-last_errno());
    }
    Ok(())
}

fn bind_unix_socket(path: &Path) -> Result<RawFd, i32> {
    let bytes = path.as_os_str().as_bytes();
    let mut addr: libc::sockaddr_un = unsafe { zeroed() };
    if bytes.is_empty() || bytes.len() >= addr.sun_path.len() {
        return Err(-libc::ENAMETOOLONG);
    }
    addr.sun_family = libc::AF_UNIX as _;
    unsafe {
        ptr::copy_nonoverlapping(
            bytes.as_ptr(),
            addr.sun_path.as_mut_ptr().cast::<u8>(),
            bytes.len(),
        );
    }

    unlink_quiet(path);

    let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return Err(-last_errno());
    }

    let addr_len = (size_of::<libc::sa_family_t>() + bytes.len() + 1) as libc::socklen_t;
    if unsafe { libc::bind(fd, (&addr as *const libc::sockaddr_un).cast(), addr_len) } != 0 {
        let err = -last_errno();
        unsafe {
            libc::close(fd);
        }
        return Err(err);
    }

    let c_path = CString::new(bytes).map_err(|_| {
        unsafe {
            libc::close(fd);
        }
        -libc::EINVAL
    })?;
    if unsafe { libc::chmod(c_path.as_ptr(), 0o600) } != 0 {
        let err = -last_errno();
        unsafe {
            libc::close(fd);
        }
        unlink_quiet(path);
        return Err(err);
    }

    if unsafe { libc::listen(fd, LISTEN_BACKLOG) } != 0 {
        let err = -last_errno();
        unsafe {
            libc::close(fd);
        }
        unlink_quiet(path);
        return Err(err);
    }

    Ok(fd)
}

fn unlink_quiet(path: &Path) {
    if let Ok(c_path) = CString::new(path.as_os_str().as_bytes()) {
        unsafe {
            libc::unlink(c_path.as_ptr());
        }
    }
}

#[inline]
fn last_errno() -> i32 {
    std::io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::EIO)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixStream;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    fn unique_dir(tag: &str) -> PathBuf {
        let ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        std::env::temp_dir().join(format!("caracal-gpu-{tag}-{}-{ns}", unsafe {
            libc::getpid()
        }))
    }

    fn send_req(
        fd: RawFd,
        opcode: u16,
        res_id: u64,
        args: (u64, u64),
        fence_id: u64,
        payload: &[u8],
        fds: &[RawFd],
    ) -> (GpuResp, Vec<u8>, Option<RawFd>) {
        let req = GpuReq {
            magic: MAGIC_GPU,
            version: PROTO_VERSION,
            opcode,
            flags: 0,
            payload_len: payload.len() as u32,
            ctx_id: 1,
            res_id,
            arg0: args.0,
            arg1: args.1,
            arg2: 0,
            fence_id,
        };
        send_with_fds(fd, as_bytes(&req), fds).expect("send gpu req");
        if !payload.is_empty() {
            write_all(fd, payload).expect("send gpu payload");
        }
        let mut resp_buf = [0u8; size_of::<GpuResp>()];
        let mut out_fds = [-1 as RawFd; 2];
        let (n, nfd) = recv_with_fds(fd, &mut resp_buf, &mut out_fds).expect("recv gpu resp");
        assert_eq!(n, size_of::<GpuResp>());
        let resp = from_bytes_copy::<GpuResp>(&resp_buf).expect("decode GpuResp");
        let mut body = vec![0u8; resp.payload_len as usize];
        if !body.is_empty() {
            pread_stream_exact(fd, &mut body);
        }
        let got_fd = if nfd > 0 { Some(out_fds[0]) } else { None };
        (resp, body, got_fd)
    }

    fn pread_stream_exact(fd: RawFd, buf: &mut [u8]) {
        let mut off = 0usize;
        while off < buf.len() {
            let n = unsafe { libc::recv(fd, buf[off..].as_mut_ptr().cast(), buf.len() - off, 0) };
            assert!(n > 0, "short gpu response read");
            off += n as usize;
        }
    }

    #[test]
    fn gpu_resource_io_bounds_and_import() {
        let mut res = GpuResource::allocate(16, 8, 64, true, false).expect("alloc");
        assert!(res.as_slice().is_some());
        assert_eq!(res.dims_packed(), 16u64 | (8u64 << 32));
        res.write_at(4, b"hello").expect("write_at");
        assert_eq!(res.read_at(4, 5).expect("read_at"), b"hello");
        assert_eq!(res.write_at(62, b"abcd"), Err(-libc::EINVAL));
        assert_eq!(res.write_at(usize::MAX, b"x"), Err(-libc::EINVAL));
        assert_eq!(res.read_at(65, 1), Err(-libc::EINVAL));

        let dup_fd = unsafe { libc::fcntl(res.fd, libc::F_DUPFD_CLOEXEC, 0) };
        assert!(dup_fd >= 0);
        let imported = GpuResource::from_imported_fd(dup_fd, 8).expect("import");
        assert_eq!(imported.read_at(4, 5).expect("read imported"), b"hello");
    }

    #[test]
    fn gpu_server_zero_copy_multimeg_partial_and_drain() {
        let dir = unique_dir("zc");
        let mut srv = GpuServer::start(&dir, false).expect("start server");
        let stream = UnixStream::connect(srv.socket_path()).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        use std::os::fd::AsRawFd;
        let fd = stream.as_raw_fd();

        let size = 2 * 1024 * 1024usize;
        let (rblob, _, _) = send_req(
            fd,
            GPU_OP_RESOURCE_CREATE_BLOB,
            0,
            (size as u64, 0),
            0,
            &[],
            &[],
        );
        assert_eq!(rblob.status, GPU_STATUS_OK);
        let blob_id = rblob.value0;

        let payload: Vec<u8> = (0..size).map(|i| ((i * 31 + 17) & 0xFF) as u8).collect();
        let (tw, _, _) = send_req(
            fd,
            GPU_OP_TRANSFER_TO_HOST,
            blob_id,
            (0, 0),
            0,
            &payload,
            &[],
        );
        assert_eq!((tw.status, tw.value0), (GPU_STATUS_OK, size as u64));

        // Verify shared fd contains exact bytes without extra copy.
        let (exp, _, efd) = send_req(fd, GPU_OP_EXPORT_BLOB, blob_id, (0, 0), 0, &[], &[]);
        assert_eq!(exp.status, GPU_STATUS_OK);
        let exported_fd = efd.expect("exported fd");
        let mut sample = [0u8; 64];
        pread_all(exported_fd, &mut sample, 1024).expect("pread sample");
        assert_eq!(&sample, &payload[1024..1088]);
        unsafe { libc::close(exported_fd) };

        // Full readback.
        let (tr, body, _) = send_req(
            fd,
            GPU_OP_TRANSFER_FROM_HOST,
            blob_id,
            (size as u64, 0),
            0,
            &[],
            &[],
        );
        assert_eq!(tr.status, GPU_STATUS_OK);
        assert_eq!(body, payload);

        // Partial offset write/read without clobbering neighbors.
        let patch = b"PATCH-SLICE!";
        let (pw, _, _) = send_req(
            fd,
            GPU_OP_TRANSFER_TO_HOST,
            blob_id,
            (4096, 0),
            0,
            patch,
            &[],
        );
        assert_eq!(pw.status, GPU_STATUS_OK);
        let (pr, pbody, _) = send_req(
            fd,
            GPU_OP_TRANSFER_FROM_HOST,
            blob_id,
            ((patch.len() + 8) as u64, 4092),
            0,
            &[],
            &[],
        );
        assert_eq!(pr.status, GPU_STATUS_OK);
        assert_eq!(&pbody[..4], &payload[4092..4096]);
        assert_eq!(&pbody[4..4 + patch.len()], patch);
        assert_eq!(
            &pbody[4 + patch.len()..],
            &payload[4096 + patch.len()..4100 + patch.len()]
        );

        // Invalid res_id and OOB transfer with non-empty payload must drain cleanly.
        let junk = vec![0x5Au8; 16_384];
        let (bad_id, _, _) = send_req(fd, GPU_OP_TRANSFER_TO_HOST, 9999, (0, 0), 0, &junk, &[]);
        assert_eq!(bad_id.status, GPU_STATUS_ERR_INVALID);
        let (bad_oob, _, _) = send_req(
            fd,
            GPU_OP_TRANSFER_TO_HOST,
            blob_id,
            ((size - 16) as u64, 0),
            0,
            &junk,
            &[],
        );
        assert_eq!(bad_oob.status, GPU_STATUS_ERR_INVALID);

        // Connection stays usable after drained errors.
        let (ping, _, _) = send_req(fd, GPU_OP_PING, 0, (0xCAFE, 0), 0, &[], &[]);
        assert_eq!((ping.status, ping.value0), (GPU_STATUS_OK, 0xCAFE));

        drop(stream);
        srv.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn client_state_fence_history_eviction() {
        let mut st = ClientState::new(1);
        assert!(st.is_fence_completed(0));
        assert!(!st.is_fence_completed(1));

        let f1 = st.record_fence(0);
        assert_eq!(f1, 1);
        assert!(st.is_fence_completed(f1));

        assert_eq!(st.record_fence(99_999), 99_999);
        assert!(st.is_fence_completed(99_999));

        for i in 0..MAX_FENCE_HISTORY {
            st.record_fence(100_000 + i as u64);
        }
        assert!(st.completed_fences.len() <= MAX_FENCE_HISTORY);
        assert!(!st.is_fence_completed(99_999));
    }

    #[test]
    fn gpu_server_opcodes_export_import_and_errors() {
        let dir = unique_dir("srv");
        let mut srv = GpuServer::start(&dir, false).expect("start server");
        let stream = UnixStream::connect(srv.socket_path()).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        use std::os::fd::AsRawFd;
        let fd = stream.as_raw_fd();

        // PING & GET_PARAM & GET_CAPS.
        let (r, _, _) = send_req(fd, GPU_OP_PING, 0, (77, 0), 0, &[], &[]);
        assert_eq!((r.status, r.value0), (GPU_STATUS_OK, 77));
        for key in [
            GPU_PARAM_VULKAN_API,
            GPU_PARAM_AHB_SUPPORTED,
            GPU_PARAM_MAX_CONTEXTS,
            GPU_PARAM_MAX_RESOURCES,
        ] {
            let (r, _, _) = send_req(fd, GPU_OP_GET_PARAM, 0, (key, 0), 0, &[], &[]);
            assert_eq!(r.status, GPU_STATUS_OK);
        }
        let (bad_p, _, _) = send_req(fd, GPU_OP_GET_PARAM, 0, (999, 0), 0, &[], &[]);
        assert_eq!(bad_p.status, GPU_STATUS_ERR_UNSUPPORTED);
        let (caps_r, caps_body, _) = send_req(fd, GPU_OP_GET_CAPS, 0, (0, 0), 0, &[], &[]);
        assert_eq!(caps_r.status, GPU_STATUS_OK);
        assert!(!caps_body.is_empty());

        // Context + 3D + Blob + Transfer + Export + Import + Execbuffer + Wait + Unref.
        let (ctx_r, _, _) = send_req(fd, GPU_OP_CONTEXT_INIT, 0, (0, 0), 0, &[], &[]);
        assert_eq!(ctx_r.status, GPU_STATUS_OK);
        let (r3d, _, _) = send_req(fd, GPU_OP_RESOURCE_CREATE_3D, 0, (16, 16), 0, &[], &[]);
        assert_eq!(r3d.status, GPU_STATUS_OK);
        let (rblob, _, _) = send_req(fd, GPU_OP_RESOURCE_CREATE_BLOB, 0, (128, 0), 0, &[], &[]);
        assert_eq!(rblob.status, GPU_STATUS_OK);
        let blob_id = rblob.value0;

        let (tw, _, _) = send_req(
            fd,
            GPU_OP_TRANSFER_TO_HOST,
            blob_id,
            (8, 0),
            0,
            b"gpu-data",
            &[],
        );
        assert_eq!(tw.status, GPU_STATUS_OK);
        let (tr, body, _) = send_req(fd, GPU_OP_TRANSFER_FROM_HOST, blob_id, (8, 8), 0, &[], &[]);
        assert_eq!(tr.status, GPU_STATUS_OK);
        assert_eq!(&body, b"gpu-data");

        let (exp, _, efd) = send_req(fd, GPU_OP_EXPORT_BLOB, blob_id, (0, 0), 0, &[], &[]);
        assert_eq!(exp.status, GPU_STATUS_OK);
        let exported_fd = efd.expect("exported fd");
        let mut check = [0u8; 8];
        pread_all(exported_fd, &mut check, 8).expect("read exported");
        assert_eq!(&check, b"gpu-data");

        let (imp, _, _) = send_req(fd, GPU_OP_IMPORT_FD, 0, (128, 0), 0, &[], &[exported_fd]);
        assert_eq!(imp.status, GPU_STATUS_OK);
        unsafe { libc::close(exported_fd) };

        let (eb, _, _) = send_req(fd, GPU_OP_EXECBUFFER, blob_id, (0, 0), 0, b"cmd", &[]);
        assert_eq!(eb.status, GPU_STATUS_OK);
        let (wr, _, _) = send_req(fd, GPU_OP_WAIT, 0, (0, 0), eb.value0, &[], &[]);
        assert_eq!(wr.status, GPU_STATUS_OK);

        let (ur, _, _) = send_req(fd, GPU_OP_RESOURCE_UNREF, blob_id, (0, 0), 0, &[], &[]);
        assert_eq!(ur.status, GPU_STATUS_OK);
        let (gone, _, _) = send_req(fd, GPU_OP_RESOURCE_INFO, blob_id, (0, 0), 0, &[], &[]);
        assert_eq!(gone.status, GPU_STATUS_ERR_INVALID);

        // Unknown opcode -> UNSUPPORTED; bad magic -> INVALID.
        let (unk, _, _) = send_req(fd, 999, 0, (0, 0), 0, &[], &[]);
        assert_eq!(unk.status, GPU_STATUS_ERR_UNSUPPORTED);
        let bad_req = GpuReq {
            magic: 0xBAD0_0000,
            version: PROTO_VERSION,
            opcode: GPU_OP_PING,
            flags: 0,
            payload_len: 0,
            ctx_id: 1,
            res_id: 0,
            arg0: 0,
            arg1: 0,
            arg2: 0,
            fence_id: 0,
        };
        send_with_fds(fd, as_bytes(&bad_req), &[]).unwrap();
        let mut rbuf = [0u8; size_of::<GpuResp>()];
        let mut fds = [-1 as RawFd; 1];
        recv_with_fds(fd, &mut rbuf, &mut fds).unwrap();
        assert_eq!(
            from_bytes_copy::<GpuResp>(&rbuf).unwrap().status,
            GPU_STATUS_ERR_INVALID
        );

        drop(stream);
        srv.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn gpu_server_ahb_token_export_release_and_disconnect_cleanup() {
        let dir = unique_dir("ahbtok");
        let mut srv = GpuServer::start(&dir, false).expect("start server");
        let send_flagged =
            |fd: RawFd, opcode: u16, flags: u32, res_id: u64, arg0: u64| -> GpuResp {
                let req = GpuReq {
                    magic: MAGIC_GPU,
                    version: PROTO_VERSION,
                    opcode,
                    flags,
                    payload_len: 0,
                    ctx_id: 1,
                    res_id,
                    arg0,
                    arg1: 0,
                    arg2: 0,
                    fence_id: 0,
                };
                send_with_fds(fd, as_bytes(&req), &[]).expect("send req");
                let mut rbuf = [0u8; size_of::<GpuResp>()];
                let mut fds = [-1 as RawFd; 1];
                let (n, _) = recv_with_fds(fd, &mut rbuf, &mut fds).expect("recv resp");
                assert_eq!(n, size_of::<GpuResp>());
                from_bytes_copy::<GpuResp>(&rbuf).expect("decode resp")
            };

        use std::os::fd::AsRawFd;
        let s1 = UnixStream::connect(srv.socket_path()).expect("connect s1");
        s1.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let fd1 = s1.as_raw_fd();
        let (r3d, _, _) = send_req(fd1, GPU_OP_RESOURCE_CREATE_3D, 0, (16, 16), 0, &[], &[]);
        assert_eq!(r3d.status, GPU_STATUS_OK);
        let res_id = r3d.value0;

        // Export token and confirm idempotent reuse for the same resource.
        let tok1 = send_flagged(fd1, GPU_OP_EXPORT_AHB, GPU_FLAG_EXPORT_TOKEN, res_id, 0);
        assert_eq!(tok1.status, GPU_STATUS_OK);
        assert!(tok1.value0 > 0);
        assert_eq!(tok1.value0 & !CARACAL_DMABUF_TOKEN_MASK, 0);
        let tok1_again = send_flagged(fd1, GPU_OP_EXPORT_AHB, GPU_FLAG_EXPORT_TOKEN, res_id, 0);
        assert_eq!(tok1_again.status, GPU_STATUS_OK);
        assert_eq!(tok1_again.value0, tok1.value0);

        // Cross-client lookup: present token returns UNSUPPORTED on host; missing -> INVALID.
        let s2 = UnixStream::connect(srv.socket_path()).expect("connect s2");
        s2.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let fd2 = s2.as_raw_fd();
        let lookup = send_flagged(fd2, GPU_OP_EXPORT_AHB, 0, 0, tok1.value0);
        assert_eq!(lookup.status, GPU_STATUS_ERR_UNSUPPORTED);
        let missing = send_flagged(fd2, GPU_OP_EXPORT_AHB, 0, 0, tok1.value0 + 999);
        assert_eq!(missing.status, GPU_STATUS_ERR_INVALID);

        // Non-owner cannot release token.
        let bad_rel = send_flagged(
            fd2,
            GPU_OP_EXPORT_AHB,
            GPU_FLAG_RELEASE_TOKEN,
            0,
            tok1.value0,
        );
        assert_eq!(bad_rel.status, GPU_STATUS_ERR_INVALID);

        // Owner releases token -> lookup now INVALID.
        let rel = send_flagged(
            fd1,
            GPU_OP_EXPORT_AHB,
            GPU_FLAG_RELEASE_TOKEN,
            0,
            tok1.value0,
        );
        assert_eq!(rel.status, GPU_STATUS_OK);
        let gone = send_flagged(fd2, GPU_OP_EXPORT_AHB, 0, 0, tok1.value0);
        assert_eq!(gone.status, GPU_STATUS_ERR_INVALID);

        // Re-export and verify RESOURCE_UNREF removes token.
        let tok2 = send_flagged(fd1, GPU_OP_EXPORT_AHB, GPU_FLAG_EXPORT_TOKEN, res_id, 0);
        assert_eq!(tok2.status, GPU_STATUS_OK);
        let (ur, _, _) = send_req(fd1, GPU_OP_RESOURCE_UNREF, res_id, (0, 0), 0, &[], &[]);
        assert_eq!(ur.status, GPU_STATUS_OK);
        let gone2 = send_flagged(fd2, GPU_OP_EXPORT_AHB, 0, 0, tok2.value0);
        assert_eq!(gone2.status, GPU_STATUS_ERR_INVALID);

        // Export another resource and verify client disconnect cleans up its token.
        let (r3d2, _, _) = send_req(fd1, GPU_OP_RESOURCE_CREATE_3D, 0, (8, 8), 0, &[], &[]);
        assert_eq!(r3d2.status, GPU_STATUS_OK);
        let tok3 = send_flagged(
            fd1,
            GPU_OP_EXPORT_AHB,
            GPU_FLAG_EXPORT_TOKEN,
            r3d2.value0,
            0,
        );
        assert_eq!(tok3.status, GPU_STATUS_OK);
        drop(s1);
        for _ in 0..50 {
            if srv.active_clients() == 1 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let gone3 = send_flagged(fd2, GPU_OP_EXPORT_AHB, 0, 0, tok3.value0);
        assert_eq!(gone3.status, GPU_STATUS_ERR_INVALID);

        drop(s2);
        srv.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn damage_helpers_and_execbuffer_flags() {
        assert_eq!(
            unpack_damage_rect(10 | (20 << 32), 30 | (40 << 32), 100, 100),
            DamageBox {
                x: 10,
                y: 20,
                w: 30,
                h: 40
            }
        );
        // Clamp against dimensions.
        assert_eq!(
            unpack_damage_rect(80 | (90 << 32), 50 | (50 << 32), 100, 100),
            DamageBox {
                x: 80,
                y: 90,
                w: 20,
                h: 10
            }
        );
        // Out of bounds / zero -> empty.
        assert_eq!(unpack_damage_rect(100, 10 | (10 << 32), 100, 100).w, 0);
        assert_eq!(unpack_damage_rect(0, 0, 100, 100).w, 0);

        // 10px wide RGBA -> 40 bytes per row.
        assert_eq!(
            byte_range_to_rows(40, 81, 10, 8),
            Some(DamageBox {
                x: 0,
                y: 1,
                w: 10,
                h: 2
            })
        );
        assert_eq!(byte_range_to_rows(50, 50, 10, 8), None);
        assert_eq!(byte_range_to_rows(400, 440, 10, 8), None);

        let mut d = merge_dirty_range(None, 100, 140);
        d = merge_dirty_range(d, 60, 120);
        d = merge_dirty_range(d, 200, 200);
        assert_eq!(d, Some((60, 140)));

        // Exercise EXECBUFFER with GPU_FLAG_DAMAGE_RECT | GPU_FLAG_RETURN_FENCE over socket.
        let dir = unique_dir("dmgeb");
        let mut srv = GpuServer::start(&dir, false).expect("start server");
        use std::os::fd::AsRawFd;
        let stream = UnixStream::connect(srv.socket_path()).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let fd = stream.as_raw_fd();
        let (r3d, _, _) = send_req(fd, GPU_OP_RESOURCE_CREATE_3D, 0, (32, 16), 0, &[], &[]);
        assert_eq!(r3d.status, GPU_STATUS_OK);

        let req = GpuReq {
            magic: MAGIC_GPU,
            version: PROTO_VERSION,
            opcode: GPU_OP_EXECBUFFER,
            flags: GPU_FLAG_DAMAGE_RECT | GPU_FLAG_RETURN_FENCE,
            payload_len: 0,
            ctx_id: 1,
            res_id: r3d.value0,
            arg0: 4 | (2 << 32),
            arg1: 8 | (6 << 32),
            arg2: 0,
            fence_id: 0,
        };
        send_with_fds(fd, as_bytes(&req), &[]).unwrap();
        let mut rbuf = [0u8; size_of::<GpuResp>()];
        let mut fds = [-1 as RawFd; 1];
        let (n, nfds) = recv_with_fds(fd, &mut rbuf, &mut fds).unwrap();
        assert_eq!(n, size_of::<GpuResp>());
        assert_eq!(nfds, 0);
        let resp = from_bytes_copy::<GpuResp>(&rbuf).unwrap();
        assert_eq!(resp.status, GPU_STATUS_OK);
        assert_eq!(resp.flags & GPU_RESP_FLAG_HAS_FENCE, 0);

        drop(stream);
        srv.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
