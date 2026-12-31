macro_rules! safe_println {
    ($($arg:tt)*) => {{
        let mut __out = ::std::io::stdout().lock();
        let _ = ::std::io::Write::write_fmt(&mut __out, ::std::format_args!($($arg)*));
        let _ = ::std::io::Write::write_all(&mut __out, b"\n");
    }};
}

macro_rules! safe_eprintln {
    ($($arg:tt)*) => {{
        let mut __err = ::std::io::stderr().lock();
        let _ = ::std::io::Write::write_fmt(&mut __err, ::std::format_args!($($arg)*));
        let _ = ::std::io::Write::write_all(&mut __err, b"\n");
    }};
}

use core::mem::{size_of, zeroed};
use core::ptr;
use std::env;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::io::RawFd;
use std::path::Path;
use std::time::Instant;

use caracal_proto::{
    as_bytes, from_bytes_copy, recv_with_fds, GpuReq, GpuResp, GPU_FLAG_EXPORT_TOKEN,
    GPU_FLAG_RELEASE_TOKEN, GPU_OP_CONTEXT_INIT, GPU_OP_EXECBUFFER, GPU_OP_EXPORT_AHB,
    GPU_OP_EXPORT_BLOB, GPU_OP_GET_CAPS, GPU_OP_GET_PARAM, GPU_OP_PING, GPU_OP_RESOURCE_CREATE_3D,
    GPU_OP_RESOURCE_UNREF, GPU_OP_TRANSFER_FROM_HOST, GPU_OP_TRANSFER_TO_HOST, GPU_OP_WAIT,
    GPU_PARAM_AHB_SUPPORTED, GPU_PARAM_MAX_CONTEXTS, GPU_PARAM_MAX_RESOURCES, GPU_PARAM_VULKAN_API,
    GPU_STATUS_OK, MAGIC_GPU, PROTO_VERSION,
};

const PROBE_WIDTH: u64 = 64;
const PROBE_HEIGHT: u64 = 64;
const PROBE_BYTES: usize = (PROBE_WIDTH * PROBE_HEIGHT * 4) as usize;
const PING_TOKEN: u64 = 0xCA7A_CA15_0000_0003;

fn connect_unix(path: &Path) -> Result<RawFd, String> {
    let bytes = path.as_os_str().as_bytes();
    let mut addr: libc::sockaddr_un = unsafe { zeroed() };
    if bytes.is_empty() || bytes.len() >= addr.sun_path.len() {
        return Err(format!("socket path too long: {}", path.display()));
    }
    addr.sun_family = libc::AF_UNIX as _;
    unsafe {
        ptr::copy_nonoverlapping(
            bytes.as_ptr(),
            addr.sun_path.as_mut_ptr().cast::<u8>(),
            bytes.len(),
        );
    }
    let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return Err(format!(
            "socket() failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    let len = (size_of::<libc::sa_family_t>() + bytes.len() + 1) as libc::socklen_t;
    if unsafe { libc::connect(fd, (&addr as *const libc::sockaddr_un).cast(), len) } != 0 {
        let err = std::io::Error::last_os_error();
        unsafe {
            libc::close(fd);
        }
        return Err(format!("connect({}) failed: {err}", path.display()));
    }
    Ok(fd)
}

fn write_all(fd: RawFd, data: &[u8]) -> Result<(), String> {
    let mut off = 0;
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
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return Err(format!("send() failed: {err}"));
        }
        if n == 0 {
            return Err(String::from("send() returned 0"));
        }
        off += n as usize;
    }
    Ok(())
}

fn recv_exact_fd(fd: RawFd, buf: &mut [u8]) -> Result<Option<RawFd>, String> {
    let mut off = 0;
    let mut got_fd: Option<RawFd> = None;
    while off < buf.len() {
        let mut fds = [-1 as RawFd; 4];
        let (n, fd_count) = recv_with_fds(fd, &mut buf[off..], &mut fds)
            .map_err(|e| format!("recv_with_fds() failed: {e}"))?;
        for &rfd in &fds[..fd_count] {
            if got_fd.is_none() && rfd >= 0 {
                got_fd = Some(rfd);
            } else if rfd >= 0 {
                unsafe {
                    libc::close(rfd);
                }
            }
        }
        if n == 0 {
            if let Some(f) = got_fd {
                unsafe {
                    libc::close(f);
                }
            }
            return Err(String::from("unexpected EOF"));
        }
        off += n;
    }
    Ok(got_fd)
}

fn rpc(
    sock: RawFd,
    req: &GpuReq,
    payload: &[u8],
) -> Result<(GpuResp, Vec<u8>, Option<RawFd>), String> {
    let mut full = *req;
    full.magic = MAGIC_GPU;
    full.version = PROTO_VERSION;
    full.payload_len = payload.len() as u32;
    write_all(sock, as_bytes(&full))?;
    if !payload.is_empty() {
        write_all(sock, payload)?;
    }

    let mut hdr_buf = [0u8; size_of::<GpuResp>()];
    let mut fd_opt = recv_exact_fd(sock, &mut hdr_buf)?;
    let resp = from_bytes_copy::<GpuResp>(&hdr_buf)
        .ok_or_else(|| String::from("invalid GpuResp framing"))?;
    if resp.magic != MAGIC_GPU || resp.version != PROTO_VERSION {
        if let Some(f) = fd_opt {
            unsafe {
                libc::close(f);
            }
        }
        return Err(format!(
            "bad response header: magic={:#x} ver={}",
            resp.magic, resp.version
        ));
    }

    let mut out = vec![0u8; resp.payload_len as usize];
    if !out.is_empty() {
        let extra = recv_exact_fd(sock, &mut out)?;
        if fd_opt.is_none() {
            fd_opt = extra;
        } else if let Some(f) = extra {
            unsafe {
                libc::close(f);
            }
        }
    }
    Ok((resp, out, fd_opt))
}

fn pread_all(fd: RawFd, buf: &mut [u8]) -> Result<(), String> {
    let mut off = 0;
    while off < buf.len() {
        let n = unsafe {
            libc::pread(
                fd,
                buf[off..].as_mut_ptr().cast(),
                buf.len() - off,
                off as _,
            )
        };
        if n < 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return Err(format!("pread() failed: {err}"));
        }
        if n == 0 {
            return Err(String::from("unexpected EOF reading exported fd"));
        }
        off += n as usize;
    }
    Ok(())
}

fn make_req(opcode: u16) -> GpuReq {
    GpuReq {
        magic: MAGIC_GPU,
        version: PROTO_VERSION,
        opcode,
        ..Default::default()
    }
}

fn run_probe(sock: RawFd) -> Result<(), String> {
    // 1. PING
    let mut ping = make_req(GPU_OP_PING);
    ping.arg0 = PING_TOKEN;
    let (resp, _, _) = rpc(sock, &ping, &[])?;
    if resp.status != GPU_STATUS_OK || resp.value0 != PING_TOKEN {
        return Err(format!(
            "PING failed: status={} val={:#x}",
            resp.status, resp.value0
        ));
    }

    // 2. GET_PARAM
    for key in [
        GPU_PARAM_VULKAN_API,
        GPU_PARAM_AHB_SUPPORTED,
        GPU_PARAM_MAX_CONTEXTS,
        GPU_PARAM_MAX_RESOURCES,
    ] {
        let mut p = make_req(GPU_OP_GET_PARAM);
        p.arg0 = key;
        let (r, _, _) = rpc(sock, &p, &[])?;
        if r.status != GPU_STATUS_OK {
            return Err(format!("GET_PARAM({key}) failed: status={}", r.status));
        }
    }

    // 3. GET_CAPS
    let (resp, caps_bytes, _) = rpc(sock, &make_req(GPU_OP_GET_CAPS), &[])?;
    if resp.status != GPU_STATUS_OK || caps_bytes.is_empty() {
        return Err(format!("GET_CAPS failed: status={}", resp.status));
    }
    let caps = String::from_utf8_lossy(&caps_bytes).into_owned();

    // 4. CONTEXT_INIT
    let (resp, _, _) = rpc(sock, &make_req(GPU_OP_CONTEXT_INIT), &[])?;
    if resp.status != GPU_STATUS_OK || resp.value0 == 0 {
        return Err(format!("CONTEXT_INIT failed: status={}", resp.status));
    }
    let ctx_id = resp.value0;

    // 5. RESOURCE_CREATE_3D
    let mut create = make_req(GPU_OP_RESOURCE_CREATE_3D);
    create.ctx_id = ctx_id;
    create.arg0 = PROBE_WIDTH;
    create.arg1 = PROBE_HEIGHT;
    create.arg2 = PROBE_BYTES as u64;
    let (resp, _, _) = rpc(sock, &create, &[])?;
    if resp.status != GPU_STATUS_OK || resp.value0 == 0 {
        return Err(format!("RESOURCE_CREATE_3D failed: status={}", resp.status));
    }
    let res_id = resp.value0;

    // 6. TRANSFER_TO_HOST
    let pattern: Vec<u8> = (0..PROBE_BYTES)
        .map(|i| ((i.wrapping_mul(37).wrapping_add(i >> 6)) & 0xff) as u8)
        .collect();
    let mut xfer_to = make_req(GPU_OP_TRANSFER_TO_HOST);
    xfer_to.ctx_id = ctx_id;
    xfer_to.res_id = res_id;
    let (resp, _, _) = rpc(sock, &xfer_to, &pattern)?;
    if resp.status != GPU_STATUS_OK {
        return Err(format!("TRANSFER_TO_HOST failed: status={}", resp.status));
    }

    // 7. EXECBUFFER
    let mut exec = make_req(GPU_OP_EXECBUFFER);
    exec.ctx_id = ctx_id;
    exec.res_id = res_id;
    let cmd = b"CARACAL_GPU_NOOP_DRAW";
    let (resp, _, _) = rpc(sock, &exec, cmd)?;
    if resp.status != GPU_STATUS_OK || resp.value0 == 0 {
        return Err(format!("EXECBUFFER failed: status={}", resp.status));
    }
    let fence_id = resp.value0;

    // 8. TRANSFER_FROM_HOST (exact byte-for-byte check)
    let mut xfer_from = make_req(GPU_OP_TRANSFER_FROM_HOST);
    xfer_from.ctx_id = ctx_id;
    xfer_from.res_id = res_id;
    xfer_from.arg0 = PROBE_BYTES as u64;
    let (resp, readback, _) = rpc(sock, &xfer_from, &[])?;
    if resp.status != GPU_STATUS_OK || readback != pattern {
        return Err(format!(
            "TRANSFER_FROM_HOST mismatch: status={} len={}",
            resp.status,
            readback.len()
        ));
    }

    // 9. EXPORT_BLOB (verify received fd via SCM_RIGHTS and content)
    let mut export = make_req(GPU_OP_EXPORT_BLOB);
    export.ctx_id = ctx_id;
    export.res_id = res_id;
    let (resp, _, exported_fd) = rpc(sock, &export, &[])?;
    let Some(efd) = exported_fd.filter(|&f| f >= 0) else {
        return Err(format!(
            "EXPORT_BLOB returned no fd: status={}",
            resp.status
        ));
    };
    let mut fd_buf = vec![0u8; PROBE_BYTES];
    let read_res = pread_all(efd, &mut fd_buf);
    unsafe {
        libc::close(efd);
    }
    read_res?;
    if resp.status != GPU_STATUS_OK || fd_buf != pattern {
        return Err(String::from("EXPORT_BLOB fd contents mismatch"));
    }

    // 10. WAIT
    let mut wait = make_req(GPU_OP_WAIT);
    wait.ctx_id = ctx_id;
    wait.fence_id = fence_id;
    let (resp, _, _) = rpc(sock, &wait, &[])?;
    if resp.status != GPU_STATUS_OK {
        return Err(format!("WAIT failed: status={}", resp.status));
    }

    // 10b. EXPORT_AHB token roundtrip (optional when AHB is disabled)
    let mut ahb_exp = make_req(GPU_OP_EXPORT_AHB);
    ahb_exp.ctx_id = ctx_id;
    ahb_exp.res_id = res_id;
    ahb_exp.flags = GPU_FLAG_EXPORT_TOKEN;
    let (resp, _, _) = rpc(sock, &ahb_exp, &[])?;
    if resp.status == GPU_STATUS_OK && resp.value0 != 0 {
        let mut ahb_rel = make_req(GPU_OP_EXPORT_AHB);
        ahb_rel.flags = GPU_FLAG_RELEASE_TOKEN;
        ahb_rel.arg0 = resp.value0;
        let (rr, _, _) = rpc(sock, &ahb_rel, &[])?;
        if rr.status != GPU_STATUS_OK {
            return Err(format!(
                "EXPORT_AHB release token failed: status={}",
                rr.status
            ));
        }
    }

    // 11. RESOURCE_UNREF
    let mut unref = make_req(GPU_OP_RESOURCE_UNREF);
    unref.ctx_id = ctx_id;
    unref.res_id = res_id;
    let (resp, _, _) = rpc(sock, &unref, &[])?;
    if resp.status != GPU_STATUS_OK {
        return Err(format!("RESOURCE_UNREF failed: status={}", resp.status));
    }

    safe_println!(
        "CARACAL_GPU_PROBE_PASS ctx={ctx_id} res={res_id} bytes={PROBE_BYTES} exported_fd=ok fence={fence_id} caps=\"{caps}\""
    );
    Ok(())
}

struct CliArgs {
    bench_frames: u32,
    width: u32,
    height: u32,
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<CliArgs, String> {
    let mut bench_frames = 0u32;
    let mut width = 1280u32;
    let mut height = 720u32;
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--bench-frames" => {
                let v = iter
                    .next()
                    .ok_or_else(|| String::from("--bench-frames requires <count>"))?;
                bench_frames = v
                    .parse()
                    .map_err(|_| format!("invalid --bench-frames value: {v}"))?;
            }
            "--width" => {
                let v = iter
                    .next()
                    .ok_or_else(|| String::from("--width requires <px>"))?;
                width = v
                    .parse()
                    .ok()
                    .filter(|&x| (1..=4096).contains(&x))
                    .ok_or_else(|| format!("invalid --width value: {v}"))?;
            }
            "--height" => {
                let v = iter
                    .next()
                    .ok_or_else(|| String::from("--height requires <px>"))?;
                height = v
                    .parse()
                    .ok()
                    .filter(|&x| (1..=4096).contains(&x))
                    .ok_or_else(|| format!("invalid --height value: {v}"))?;
            }
            other => return Err(format!("unknown option: {other}")),
        }
    }
    Ok(CliArgs {
        bench_frames,
        width,
        height,
    })
}

fn percentile_ms(sorted_ms: &[f64], pct: usize) -> f64 {
    if sorted_ms.is_empty() {
        return 0.0;
    }
    let idx = ((sorted_ms.len() - 1) * pct) / 100;
    sorted_ms[idx]
}

fn run_bench(sock: RawFd, frames: u32, width: u32, height: u32) -> Result<(), String> {
    let frame_bytes = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .ok_or_else(|| String::from("benchmark dimensions overflow"))?;
    let (resp, _, _) = rpc(sock, &make_req(GPU_OP_CONTEXT_INIT), &[])?;
    if resp.status != GPU_STATUS_OK || resp.value0 == 0 {
        return Err(format!("bench CONTEXT_INIT failed: status={}", resp.status));
    }
    let ctx_id = resp.value0;

    let mut create = make_req(GPU_OP_RESOURCE_CREATE_3D);
    create.ctx_id = ctx_id;
    create.arg0 = u64::from(width);
    create.arg1 = u64::from(height);
    create.arg2 = frame_bytes as u64;
    let (resp, _, _) = rpc(sock, &create, &[])?;
    if resp.status != GPU_STATUS_OK || resp.value0 == 0 {
        return Err(format!(
            "bench RESOURCE_CREATE_3D failed: status={}",
            resp.status
        ));
    }
    let res_id = resp.value0;

    let mut ahb_probe = make_req(GPU_OP_EXPORT_AHB);
    ahb_probe.ctx_id = ctx_id;
    ahb_probe.res_id = res_id;
    ahb_probe.flags = GPU_FLAG_EXPORT_TOKEN;
    let (ahb_resp, _, _) = rpc(sock, &ahb_probe, &[])?;
    let ahb_supported = ahb_resp.status == GPU_STATUS_OK && ahb_resp.value0 != 0;
    if ahb_supported {
        let mut rel = make_req(GPU_OP_EXPORT_AHB);
        rel.flags = GPU_FLAG_RELEASE_TOKEN;
        rel.arg0 = ahb_resp.value0;
        let _ = rpc(sock, &rel, &[])?;
    }

    let payload = vec![0x5Au8; frame_bytes];
    let cmd = b"CARACAL_GPU_BENCH_DRAW";
    let mut samples_ms = Vec::with_capacity(frames as usize);
    let total_start = Instant::now();
    for _ in 0..frames {
        let t0 = Instant::now();
        let mut xfer = make_req(GPU_OP_TRANSFER_TO_HOST);
        xfer.ctx_id = ctx_id;
        xfer.res_id = res_id;
        let (r, _, _) = rpc(sock, &xfer, &payload)?;
        if r.status != GPU_STATUS_OK {
            return Err(format!(
                "bench TRANSFER_TO_HOST failed: status={}",
                r.status
            ));
        }

        let mut exec = make_req(GPU_OP_EXECBUFFER);
        exec.ctx_id = ctx_id;
        exec.res_id = res_id;
        let (r, _, _) = rpc(sock, &exec, cmd)?;
        if r.status != GPU_STATUS_OK || r.value0 == 0 {
            return Err(format!("bench EXECBUFFER failed: status={}", r.status));
        }
        let fence_id = r.value0;

        if ahb_supported {
            let mut exp = make_req(GPU_OP_EXPORT_AHB);
            exp.ctx_id = ctx_id;
            exp.res_id = res_id;
            exp.flags = GPU_FLAG_EXPORT_TOKEN;
            let (er, _, _) = rpc(sock, &exp, &[])?;
            if er.status == GPU_STATUS_OK && er.value0 != 0 {
                let mut rel = make_req(GPU_OP_EXPORT_AHB);
                rel.flags = GPU_FLAG_RELEASE_TOKEN;
                rel.arg0 = er.value0;
                let _ = rpc(sock, &rel, &[])?;
            }
        }

        let mut wait = make_req(GPU_OP_WAIT);
        wait.ctx_id = ctx_id;
        wait.fence_id = fence_id;
        let (r, _, _) = rpc(sock, &wait, &[])?;
        if r.status != GPU_STATUS_OK {
            return Err(format!("bench WAIT failed: status={}", r.status));
        }
        samples_ms.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    let total_s = total_start.elapsed().as_secs_f64().max(1e-6);

    let mut unref = make_req(GPU_OP_RESOURCE_UNREF);
    unref.ctx_id = ctx_id;
    unref.res_id = res_id;
    let _ = rpc(sock, &unref, &[])?;

    samples_ms.sort_by(|a, b| a.total_cmp(b));
    let fps = f64::from(frames) / total_s;
    let p50 = percentile_ms(&samples_ms, 50);
    let p95 = percentile_ms(&samples_ms, 95);
    let total_mb = (frame_bytes as f64 * f64::from(frames)) / (1024.0 * 1024.0);
    let mb_per_s = total_mb / total_s;
    let ahb_label = if ahb_supported {
        "supported"
    } else {
        "fallback"
    };
    safe_println!(
        "CARACAL_GPU_BENCH frames={frames} width={width} height={height} fps={fps:.2} p50_ms={p50:.2} p95_ms={p95:.2} mb_per_s={mb_per_s:.2} ahb={ahb_label}"
    );
    Ok(())
}

fn main() {
    let args = match parse_args(env::args().skip(1)) {
        Ok(a) => a,
        Err(e) => {
            safe_eprintln!("CARACAL_GPU_PROBE_FAIL: {e}");
            std::process::exit(2);
        }
    };
    let caps_dir =
        env::var("CARACAL_CAPS_DIR").unwrap_or_else(|_| String::from("/run/caracal-host/caps"));
    let sock_path = Path::new(&caps_dir).join("gpu.sock");
    let sock = match connect_unix(&sock_path) {
        Ok(fd) => fd,
        Err(e) => {
            safe_eprintln!("CARACAL_GPU_PROBE_FAIL: {e}");
            std::process::exit(1);
        }
    };
    let mut res = run_probe(sock);
    if res.is_ok() && args.bench_frames > 0 {
        res = run_bench(sock, args.bench_frames, args.width, args.height);
    }
    unsafe {
        libc::close(sock);
    }
    if let Err(e) = res {
        safe_eprintln!("CARACAL_GPU_PROBE_FAIL: {e}");
        std::process::exit(1);
    }
}
