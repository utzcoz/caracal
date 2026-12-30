use core::ffi::{c_int, c_void};
use core::mem::{offset_of, size_of, zeroed};
use std::io::{Read, Write};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAGIC_CAM: u32 = 0x4D43_5243; // "CRCM"
const PROTO_VERSION: u16 = 1;
const CAMERA_FMT_YUYV: u32 = 0x5659_5559;
const TEST_W: u32 = 640;
const TEST_H: u32 = 480;
const FRAME_LEN: usize = (TEST_W as usize) * (TEST_H as usize) * 2;

const VIDIOC_QUERYCAP: libc::Ioctl = 0x8068_5600u32 as libc::Ioctl;
const VIDIOC_ENUM_FMT: libc::Ioctl = 0xC040_5602u32 as libc::Ioctl;
const VIDIOC_G_FMT: libc::Ioctl = 0xC0D0_5604u32 as libc::Ioctl;
const VIDIOC_S_FMT: libc::Ioctl = 0xC0D0_5605u32 as libc::Ioctl;
const VIDIOC_STREAMOFF: libc::Ioctl = 0x4004_5613u32 as libc::Ioctl;

const V4L2_BUF_TYPE_VIDEO_CAPTURE: u32 = 1;
const V4L2_CAP_VIDEO_CAPTURE: u32 = 0x0000_0001;
const V4L2_CAP_READWRITE: u32 = 0x0100_0000;
const V4L2_CAP_STREAMING: u32 = 0x0400_0000;
const V4L2_CAP_DEVICE_CAPS: u32 = 0x8000_0000;

#[repr(C)]
#[derive(Copy, Clone)]
struct CameraReq {
    magic: u32,
    version: u16,
    flags: u16,
    width: u32,
    height: u32,
    format: u32,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct V4l2Capability {
    driver: [u8; 16],
    card: [u8; 32],
    bus_info: [u8; 32],
    version: u32,
    capabilities: u32,
    device_caps: u32,
    reserved: [u32; 3],
}

#[repr(C)]
#[derive(Copy, Clone)]
struct V4l2FmtDesc {
    index: u32,
    typ: u32,
    flags: u32,
    description: [u8; 32],
    pixelformat: u32,
    mbus_code: u32,
    reserved: [u32; 3],
}

#[repr(C)]
#[derive(Copy, Clone)]
struct V4l2PixFormat {
    width: u32,
    height: u32,
    pixelformat: u32,
    field: u32,
    bytesperline: u32,
    sizeimage: u32,
    colorspace: u32,
    priv_: u32,
    flags: u32,
    ycbcr_enc: u32,
    quantization: u32,
    xfer_func: u32,
}

#[repr(C)]
#[derive(Copy, Clone)]
struct V4l2Format {
    typ: u32,
    _pad: u32,
    pix: V4l2PixFormat,
    _rest: [u8; 200 - size_of::<V4l2PixFormat>()],
}

const _: () = assert!(size_of::<CameraReq>() == 20);
const _: () = assert!(size_of::<V4l2Capability>() == 104);
const _: () = assert!(size_of::<V4l2FmtDesc>() == 64);
const _: () = assert!(size_of::<V4l2Format>() == 208);
const _: () = assert!(offset_of!(V4l2Format, pix) == 8);

fn cstr_bytes(buf: &[u8]) -> &[u8] {
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    &buf[..end]
}

fn pattern_byte(idx: usize) -> u8 {
    ((idx.wrapping_mul(37).wrapping_add(0x5A)) & 0xFF) as u8
}

fn parse_socket_arg() -> Option<PathBuf> {
    let mut args = std::env::args_os().skip(1);
    let first = args.next()?;
    if first == "--socket" {
        let val = args.next().expect("--socket requires a path argument");
        if let Some(extra) = args.next() {
            panic!("unexpected argument: {}", extra.to_string_lossy());
        }
        return Some(PathBuf::from(val));
    }
    panic!("unexpected argument: {}", first.to_string_lossy());
}

fn create_temp_caps_dir() -> PathBuf {
    let ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("caracal-v4l2-{}-{ns}", unsafe { libc::getpid() }));
    std::fs::create_dir_all(&dir).expect("create temp caps dir");
    dir
}

fn spawn_mock_camera(sock_path: PathBuf) -> thread::JoinHandle<()> {
    let _ = std::fs::remove_file(&sock_path);
    let listener = UnixListener::bind(&sock_path).expect("bind mock camera.sock");
    thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept camera client");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("set read timeout");

        let mut req_bytes = [0u8; size_of::<CameraReq>()];
        stream.read_exact(&mut req_bytes).expect("read CameraReq");
        let req: CameraReq = unsafe { core::ptr::read_unaligned(req_bytes.as_ptr().cast()) };
        assert_eq!(req.magic, MAGIC_CAM, "bad CameraReq magic");
        assert_eq!(req.version, PROTO_VERSION, "bad CameraReq version");
        assert_eq!(req.width, TEST_W, "unexpected width");
        assert_eq!(req.height, TEST_H, "unexpected height");
        assert_eq!(req.format, CAMERA_FMT_YUYV, "unexpected format");

        // Send deterministic frame in non-trivial chunks to verify partial-read handling.
        let frame: Vec<u8> = (0..FRAME_LEN).map(pattern_byte).collect();
        let mut off = 0usize;
        let chunk_sizes = [4096usize, 17_321, 65_536, 999];
        let mut ci = 0usize;
        while off < frame.len() {
            let step = chunk_sizes[ci % chunk_sizes.len()].min(frame.len() - off);
            stream
                .write_all(&frame[off..off + step])
                .expect("write frame chunk");
            off += step;
            ci += 1;
        }

        // Wait for immediate EOF when guest closes /dev/video0 (privacy indicator teardown).
        let mut eof_buf = [0u8; 16];
        let n = stream.read(&mut eof_buf).expect("wait for EOF");
        assert_eq!(n, 0, "expected EOF on camera.sock close, got {n} bytes");
        println!("CAMERA_TEARDOWN_OK");
    })
}

fn verify_passthrough(path: &Path) {
    let data = std::fs::read(path).expect("passthrough file read failed");
    assert!(!data.is_empty(), "passthrough file was empty");
}

fn last_errno() -> i32 {
    std::io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

fn main() {
    let external_sock = parse_socket_arg();
    let (temp_dir, cleanup_sock, mock_handle) = if let Some(sock) = external_sock {
        let parent = sock
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        if sock.file_name().and_then(|s| s.to_str()) != Some("camera.sock") {
            eprintln!(
                "warning: tracebox expects camera.sock under CARACAL_CAPS_DIR; got {}",
                sock.display()
            );
        }
        std::env::set_var("CARACAL_CAPS_DIR", parent);
        (None, None, None)
    } else if let Some(existing_dir) = std::env::var_os("CARACAL_CAPS_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    {
        std::fs::create_dir_all(&existing_dir).expect("ensure CARACAL_CAPS_DIR");
        let sock = existing_dir.join("camera.sock");
        let h = spawn_mock_camera(sock.clone());
        (None, Some(sock), Some(h))
    } else {
        let dir = create_temp_caps_dir();
        let sock = dir.join("camera.sock");
        std::env::set_var("CARACAL_CAPS_DIR", &dir);
        let h = spawn_mock_camera(sock);
        (Some(dir), None, Some(h))
    };

    let is_mock = mock_handle.is_some();

    // Ensure non-/dev/video0 opens/reads still pass through untouched.
    if Path::new("/etc/hosts").exists() {
        verify_passthrough(Path::new("/etc/hosts"));
    }

    unsafe {
        let vfd = libc::open(c"/dev/video0".as_ptr(), libc::O_RDWR);
        assert!(vfd >= 0, "open(/dev/video0) failed: errno={}", last_errno());

        // VIDIOC_QUERYCAP
        let mut cap: V4l2Capability = zeroed();
        assert_eq!(
            libc::ioctl(vfd, VIDIOC_QUERYCAP, &mut cap as *mut V4l2Capability),
            0,
            "VIDIOC_QUERYCAP failed"
        );
        assert_eq!(cstr_bytes(&cap.driver), b"caracal_vcam");
        assert_eq!(cstr_bytes(&cap.card), b"Caracal Virtual Camera");
        assert_eq!(cstr_bytes(&cap.bus_info), b"platform:caracal");
        let want_caps = V4L2_CAP_VIDEO_CAPTURE | V4L2_CAP_READWRITE | V4L2_CAP_STREAMING;
        assert_eq!(cap.device_caps & want_caps, want_caps);
        assert_ne!(cap.capabilities & V4L2_CAP_DEVICE_CAPS, 0);

        // VIDIOC_ENUM_FMT (index 0 succeeds, index 1 fails with EINVAL)
        let mut desc: V4l2FmtDesc = zeroed();
        desc.typ = V4L2_BUF_TYPE_VIDEO_CAPTURE;
        desc.index = 0;
        assert_eq!(
            libc::ioctl(vfd, VIDIOC_ENUM_FMT, &mut desc as *mut V4l2FmtDesc),
            0,
            "VIDIOC_ENUM_FMT(0) failed"
        );
        assert_eq!(desc.pixelformat, CAMERA_FMT_YUYV);
        assert_eq!(cstr_bytes(&desc.description), b"YUYV 4:2:2");

        let mut desc1: V4l2FmtDesc = zeroed();
        desc1.typ = V4L2_BUF_TYPE_VIDEO_CAPTURE;
        desc1.index = 1;
        assert_eq!(
            libc::ioctl(vfd, VIDIOC_ENUM_FMT, &mut desc1 as *mut V4l2FmtDesc),
            -1
        );
        assert_eq!(last_errno(), libc::EINVAL);

        // VIDIOC_S_FMT(640x480 YUYV)
        let mut fmt: V4l2Format = zeroed();
        fmt.typ = V4L2_BUF_TYPE_VIDEO_CAPTURE;
        fmt.pix.width = TEST_W;
        fmt.pix.height = TEST_H;
        fmt.pix.pixelformat = CAMERA_FMT_YUYV;
        assert_eq!(
            libc::ioctl(vfd, VIDIOC_S_FMT, &mut fmt as *mut V4l2Format),
            0,
            "VIDIOC_S_FMT failed"
        );
        assert_eq!(fmt.pix.width, TEST_W);
        assert_eq!(fmt.pix.height, TEST_H);
        assert_eq!(fmt.pix.pixelformat, CAMERA_FMT_YUYV);
        assert_eq!(fmt.pix.bytesperline, TEST_W * 2);
        assert_eq!(fmt.pix.sizeimage, FRAME_LEN as u32);

        // VIDIOC_G_FMT matches
        let mut gfmt: V4l2Format = zeroed();
        gfmt.typ = V4L2_BUF_TYPE_VIDEO_CAPTURE;
        assert_eq!(
            libc::ioctl(vfd, VIDIOC_G_FMT, &mut gfmt as *mut V4l2Format),
            0,
            "VIDIOC_G_FMT failed"
        );
        assert_eq!(gfmt.pix.width, TEST_W);
        assert_eq!(gfmt.pix.height, TEST_H);
        assert_eq!(gfmt.pix.sizeimage, FRAME_LEN as u32);

        // read() one full frame (handles FIFO short reads cleanly).
        let mut frame = vec![0u8; FRAME_LEN];
        let mut total = 0usize;
        while total < FRAME_LEN {
            let n = libc::read(
                vfd,
                frame[total..].as_mut_ptr().cast::<c_void>(),
                FRAME_LEN - total,
            );
            if n < 0 {
                let err = last_errno();
                if err == libc::EINTR {
                    continue;
                }
                panic!("read(/dev/video0) failed: total={total} n={n} errno={err}");
            }
            if n == 0 {
                break;
            }
            total += n as usize;
        }
        assert!(total > 0, "read(/dev/video0) returned EOF immediately");
        if is_mock {
            assert_eq!(total, FRAME_LEN, "short frame read in mock mode");
            for (i, &b) in frame.iter().enumerate() {
                assert_eq!(b, pattern_byte(i), "frame byte mismatch at {i}");
            }
        }

        // close() tears down camera.sock immediately.
        assert_eq!(libc::close(vfd), 0, "close(/dev/video0) failed");

        let _ = VIDIOC_STREAMOFF as c_int;
    }

    if let Some(h) = mock_handle {
        h.join().expect("mock camera thread panicked");
    }
    if let Some(sock) = cleanup_sock {
        let _ = std::fs::remove_file(sock);
    }
    if let Some(dir) = temp_dir {
        let _ = std::fs::remove_dir_all(dir);
    }

    println!("V4L2_BRIDGE_TEST_PASS");
}
