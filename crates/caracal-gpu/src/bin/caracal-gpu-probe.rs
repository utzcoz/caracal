use core::mem::{size_of, zeroed};
use core::ptr;
use std::env;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::io::RawFd;
use std::path::Path;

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

    println!(
        "CARACAL_GPU_PROBE_PASS ctx={ctx_id} res={res_id} bytes={PROBE_BYTES} exported_fd=ok fence={fence_id} caps=\"{caps}\""
    );
    Ok(())
}

fn main() {
    let caps_dir =
        env::var("CARACAL_CAPS_DIR").unwrap_or_else(|_| String::from("/run/caracal-host/caps"));
    let sock_path = Path::new(&caps_dir).join("gpu.sock");
    let sock = match connect_unix(&sock_path) {
        Ok(fd) => fd,
        Err(e) => {
            eprintln!("CARACAL_GPU_PROBE_FAIL: {e}");
            std::process::exit(1);
        }
    };
    let res = run_probe(sock);
    unsafe {
        libc::close(sock);
    }
    if let Err(e) = res {
        eprintln!("CARACAL_GPU_PROBE_FAIL: {e}");
        std::process::exit(1);
    }
}
