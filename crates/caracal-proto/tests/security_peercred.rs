use std::os::unix::io::RawFd;

use caracal_proto::{
    check_peercred, trailer_offset, validate_camera_req, validate_hdr, validate_present_meta,
    CameraReq, MsgHdr, PresentMeta, CAMERA_DEFAULT_HEIGHT, CAMERA_DEFAULT_WIDTH, CAMERA_FMT_I420,
    CAMERA_FMT_NV12, CAMERA_FMT_YUYV, CAMERA_MAX_HEIGHT, CAMERA_MAX_WIDTH, CAMERA_MIN_HEIGHT,
    CAMERA_MIN_WIDTH, CTRL_MAX_CLIP_BYTES, CTRL_MAX_EXEC_BYTES, GPU_MAX_PAYLOAD, MAGIC_BIND,
    MAGIC_CAM, MAGIC_CTRL, MAGIC_GPU, MAGIC_META, MAGIC_PORTAL, MAGIC_USB, PRESENT_FMT_RGBA8888,
    PRESENT_FMT_SWAPCHAIN, PRESENT_SWAPCHAIN_SLOTS, PRESENT_TRAILER_BYTES, PROTO_VERSION,
    USB_BLK_MAX_IO_BYTES,
};

struct FdGuard(RawFd);

impl Drop for FdGuard {
    fn drop(&mut self) {
        if self.0 >= 0 {
            unsafe {
                libc::close(self.0);
            }
        }
    }
}

fn make_socketpair() -> (FdGuard, FdGuard) {
    let mut sv = [-1 as RawFd; 2];
    let rc = unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_STREAM, 0, sv.as_mut_ptr()) };
    assert_eq!(rc, 0, "socketpair failed");
    (FdGuard(sv[0]), FdGuard(sv[1]))
}

#[test]
fn peercred_accepts_same_uid() {
    let (a, b) = make_socketpair();
    let uid = unsafe { libc::getuid() };
    assert_eq!(check_peercred(a.0, uid), Ok(()));
    assert_eq!(check_peercred(b.0, uid), Ok(()));
}

#[test]
fn peercred_rejects_cross_uid() {
    let (a, _b) = make_socketpair();
    let uid = unsafe { libc::getuid() };

    assert_eq!(check_peercred(a.0, uid.wrapping_add(1)), Err(-libc::EACCES));
    if uid != 0 {
        assert_eq!(check_peercred(a.0, 0), Err(-libc::EACCES));
    }
    if uid != u32::MAX {
        assert_eq!(check_peercred(a.0, u32::MAX), Err(-libc::EACCES));
    }
}

#[test]
fn peercred_rejects_invalid_and_non_socket_fds() {
    let uid = unsafe { libc::getuid() };
    assert!(check_peercred(-1, uid).is_err());

    let mut pipe_fds = [-1 as RawFd; 2];
    assert_eq!(unsafe { libc::pipe(pipe_fds.as_mut_ptr()) }, 0);
    let r = FdGuard(pipe_fds[0]);
    let w = FdGuard(pipe_fds[1]);
    assert_eq!(check_peercred(r.0, uid), Err(-libc::ENOTSOCK));
    assert_eq!(check_peercred(w.0, uid), Err(-libc::ENOTSOCK));
}

#[test]
fn validate_hdr_all_envelope_magics() {
    let cases = [
        (MAGIC_CTRL, CTRL_MAX_EXEC_BYTES),
        (MAGIC_GPU, GPU_MAX_PAYLOAD),
        (MAGIC_USB, USB_BLK_MAX_IO_BYTES),
        (MAGIC_BIND, 4096),
        (MAGIC_PORTAL, CTRL_MAX_CLIP_BYTES),
    ];

    for (magic, max_payload) in cases {
        let valid = MsgHdr {
            magic,
            version: PROTO_VERSION,
            msg_type: 1,
            payload_len: max_payload,
            flags: 0,
        };
        assert_eq!(validate_hdr(&valid, magic, max_payload), Ok(()));

        let mut bad_magic = valid;
        bad_magic.magic = magic ^ 0xFFFF_FFFF;
        assert_eq!(
            validate_hdr(&bad_magic, magic, max_payload),
            Err(-libc::EPROTO)
        );

        let mut zero_magic = valid;
        zero_magic.magic = 0;
        assert_eq!(
            validate_hdr(&zero_magic, magic, max_payload),
            Err(-libc::EPROTO)
        );

        for bad_ver in [0u16, PROTO_VERSION.wrapping_add(1), u16::MAX] {
            let mut h = valid;
            h.version = bad_ver;
            assert_eq!(
                validate_hdr(&h, magic, max_payload),
                Err(-libc::EPROTONOSUPPORT)
            );
        }

        let mut oversized = valid;
        oversized.payload_len = max_payload.saturating_add(1);
        assert_eq!(
            validate_hdr(&oversized, magic, max_payload),
            Err(-libc::EMSGSIZE)
        );

        let mut max_u32 = valid;
        max_u32.payload_len = u32::MAX;
        assert_eq!(
            validate_hdr(&max_u32, magic, max_payload),
            Err(-libc::EMSGSIZE)
        );
    }
}

#[test]
fn validate_present_meta_rejections() {
    let min_size = (trailer_offset(640 * 4, 480) as u32) + PRESENT_TRAILER_BYTES as u32;
    let valid = PresentMeta {
        magic: MAGIC_META,
        width: 640,
        height: 480,
        stride_bytes: 640 * 4,
        size: min_size,
        format: PRESENT_FMT_RGBA8888,
        count: 1,
    };
    assert_eq!(validate_present_meta(&valid, 1), Ok(()));

    // Bad magic and unsupported pixel format.
    let mut bad_magic = valid;
    bad_magic.magic = MAGIC_CTRL;
    assert_eq!(validate_present_meta(&bad_magic, 1), Err(-libc::EPROTO));

    let mut bad_fmt = valid;
    bad_fmt.format = 0x42;
    assert_eq!(validate_present_meta(&bad_fmt, 1), Err(-libc::EINVAL));

    // Zero dimensions / stride.
    let mut zero_w = valid;
    zero_w.width = 0;
    assert_eq!(validate_present_meta(&zero_w, 1), Err(-libc::EINVAL));

    let mut zero_h = valid;
    zero_h.height = 0;
    assert_eq!(validate_present_meta(&zero_h, 1), Err(-libc::EINVAL));

    let mut zero_stride = valid;
    zero_stride.stride_bytes = 0;
    assert_eq!(validate_present_meta(&zero_stride, 1), Err(-libc::EINVAL));

    // Dimensions exceeding 16384 limit.
    let mut wide = valid;
    wide.width = 16_385;
    wide.stride_bytes = 16_385 * 4;
    assert_eq!(validate_present_meta(&wide, 1), Err(-libc::EINVAL));

    let mut tall = valid;
    tall.height = 16_385;
    assert_eq!(validate_present_meta(&tall, 1), Err(-libc::EINVAL));

    // Stride smaller than width * 4.
    let mut bad_stride = valid;
    bad_stride.stride_bytes = (640 * 4) - 1;
    assert_eq!(validate_present_meta(&bad_stride, 1), Err(-libc::EINVAL));

    // Wrong fd count / slot count for single-buffer mode.
    assert_eq!(validate_present_meta(&valid, 0), Err(-libc::EINVAL));
    assert_eq!(validate_present_meta(&valid, 2), Err(-libc::EINVAL));
    let mut bad_count = valid;
    bad_count.count = 2;
    assert_eq!(validate_present_meta(&bad_count, 2), Err(-libc::EINVAL));

    // Truncated buffer size missing trailer bytes.
    let mut truncated = valid;
    truncated.size = min_size - 1;
    assert_eq!(validate_present_meta(&truncated, 1), Err(-libc::EINVAL));
    truncated.size = 0;
    assert_eq!(validate_present_meta(&truncated, 1), Err(-libc::EINVAL));

    // Swapchain valid and wrong slot / fd counts.
    let mut swap = valid;
    swap.format = PRESENT_FMT_RGBA8888 | PRESENT_FMT_SWAPCHAIN;
    swap.count = PRESENT_SWAPCHAIN_SLOTS;
    assert_eq!(
        validate_present_meta(&swap, PRESENT_SWAPCHAIN_SLOTS),
        Ok(())
    );
    assert_eq!(
        validate_present_meta(&swap, PRESENT_SWAPCHAIN_SLOTS - 1),
        Err(-libc::EINVAL)
    );
    assert_eq!(
        validate_present_meta(&swap, PRESENT_SWAPCHAIN_SLOTS + 1),
        Err(-libc::EINVAL)
    );
    let mut bad_swap_count = swap;
    bad_swap_count.count = PRESENT_SWAPCHAIN_SLOTS - 1;
    assert_eq!(
        validate_present_meta(&bad_swap_count, PRESENT_SWAPCHAIN_SLOTS - 1),
        Err(-libc::EINVAL)
    );
}

#[test]
fn validate_camera_req_rejections() {
    let valid = CameraReq {
        magic: MAGIC_CAM,
        version: PROTO_VERSION,
        flags: 0,
        width: CAMERA_DEFAULT_WIDTH,
        height: CAMERA_DEFAULT_HEIGHT,
        format: CAMERA_FMT_YUYV,
    };
    for fmt in [CAMERA_FMT_YUYV, CAMERA_FMT_NV12, CAMERA_FMT_I420] {
        let mut r = valid;
        r.format = fmt;
        assert_eq!(validate_camera_req(&r), Ok(()));
    }

    // Boundary valid dimensions.
    let mut min_cam = valid;
    min_cam.width = CAMERA_MIN_WIDTH;
    min_cam.height = CAMERA_MIN_HEIGHT;
    assert_eq!(validate_camera_req(&min_cam), Ok(()));
    let mut max_cam = valid;
    max_cam.width = CAMERA_MAX_WIDTH;
    max_cam.height = CAMERA_MAX_HEIGHT;
    assert_eq!(validate_camera_req(&max_cam), Ok(()));

    // Bad magic and version.
    let mut bad_magic = valid;
    bad_magic.magic = MAGIC_CTRL;
    assert_eq!(validate_camera_req(&bad_magic), Err(-libc::EPROTO));

    let mut bad_ver = valid;
    bad_ver.version = PROTO_VERSION + 1;
    assert_eq!(validate_camera_req(&bad_ver), Err(-libc::EPROTONOSUPPORT));

    // Odd width/height.
    let mut odd_w = valid;
    odd_w.width = CAMERA_DEFAULT_WIDTH + 1;
    assert_eq!(validate_camera_req(&odd_w), Err(-libc::EINVAL));

    let mut odd_h = valid;
    odd_h.height = CAMERA_DEFAULT_HEIGHT + 1;
    assert_eq!(validate_camera_req(&odd_h), Err(-libc::EINVAL));

    // Out-of-range dimensions.
    let mut small_w = valid;
    small_w.width = CAMERA_MIN_WIDTH - 2;
    assert_eq!(validate_camera_req(&small_w), Err(-libc::EINVAL));

    let mut large_w = valid;
    large_w.width = CAMERA_MAX_WIDTH + 2;
    assert_eq!(validate_camera_req(&large_w), Err(-libc::EINVAL));

    let mut small_h = valid;
    small_h.height = CAMERA_MIN_HEIGHT - 2;
    assert_eq!(validate_camera_req(&small_h), Err(-libc::EINVAL));

    let mut large_h = valid;
    large_h.height = CAMERA_MAX_HEIGHT + 2;
    assert_eq!(validate_camera_req(&large_h), Err(-libc::EINVAL));

    // Unknown format.
    let mut bad_fmt = valid;
    bad_fmt.format = 0xDEAD_BEEF;
    assert_eq!(validate_camera_req(&bad_fmt), Err(-libc::EINVAL));
}
