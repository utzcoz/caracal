use core::mem::{size_of, zeroed};
use core::ptr;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::io::RawFd;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use caracal_gpu::server::{GpuServer, MAX_CONTEXTS, MAX_RESOURCES};
use caracal_proto::{
    as_bytes, check_peercred, from_bytes_copy, recv_with_fds, send_with_fds, GpuReq, GpuResp,
    GPU_FLAG_DAMAGE_RECT, GPU_FLAG_EXPORT_TOKEN, GPU_FLAG_RELEASE_TOKEN, GPU_FLAG_RETURN_FENCE,
    GPU_OP_CONTEXT_INIT, GPU_OP_EXECBUFFER, GPU_OP_EXPORT_AHB, GPU_OP_EXPORT_BLOB, GPU_OP_GET_CAPS,
    GPU_OP_GET_PARAM, GPU_OP_IMPORT_FD, GPU_OP_PING, GPU_OP_RESOURCE_CREATE_3D,
    GPU_OP_RESOURCE_CREATE_BLOB, GPU_OP_RESOURCE_INFO, GPU_OP_RESOURCE_UNREF,
    GPU_OP_TRANSFER_FROM_HOST, GPU_OP_TRANSFER_TO_HOST, GPU_OP_WAIT, GPU_PARAM_AHB_SUPPORTED,
    GPU_PARAM_MAX_CONTEXTS, GPU_PARAM_MAX_RESOURCES, GPU_PARAM_VULKAN_API, GPU_STATUS_ERR_INVALID,
    GPU_STATUS_ERR_UNSUPPORTED, GPU_STATUS_OK, MAGIC_GPU, PROTO_VERSION,
};

fn connect_unix(path: &Path) -> RawFd {
    let bytes = path.as_os_str().as_bytes();
    let mut addr: libc::sockaddr_un = unsafe { zeroed() };
    assert!(bytes.len() < addr.sun_path.len());
    addr.sun_family = libc::AF_UNIX as _;
    unsafe {
        ptr::copy_nonoverlapping(
            bytes.as_ptr(),
            addr.sun_path.as_mut_ptr().cast::<u8>(),
            bytes.len(),
        );
    }
    let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) };
    assert!(fd >= 0);
    let len = (size_of::<libc::sa_family_t>() + bytes.len() + 1) as libc::socklen_t;
    let rc = unsafe { libc::connect(fd, (&addr as *const libc::sockaddr_un).cast(), len) };
    assert_eq!(rc, 0, "connect failed: {}", std::io::Error::last_os_error());
    fd
}

fn write_all(fd: RawFd, data: &[u8]) {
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
        assert!(n > 0, "send failed");
        off += n as usize;
    }
}

fn recv_exact_fd(fd: RawFd, buf: &mut [u8]) -> Option<RawFd> {
    let mut off = 0;
    let mut got_fd: Option<RawFd> = None;
    while off < buf.len() {
        let mut fds = [-1 as RawFd; 4];
        let (n, fd_count) = recv_with_fds(fd, &mut buf[off..], &mut fds).expect("recv_with_fds");
        assert!(n > 0, "unexpected EOF");
        for &rfd in &fds[..fd_count] {
            if got_fd.is_none() && rfd >= 0 {
                got_fd = Some(rfd);
            } else if rfd >= 0 {
                unsafe {
                    libc::close(rfd);
                }
            }
        }
        off += n;
    }
    got_fd
}

fn rpc_with_fd(
    sock: RawFd,
    req: &GpuReq,
    payload: &[u8],
    send_fd: Option<RawFd>,
) -> (GpuResp, Vec<u8>, Option<RawFd>) {
    let mut full = *req;
    full.magic = MAGIC_GPU;
    full.version = PROTO_VERSION;
    full.payload_len = payload.len() as u32;

    if let Some(sfd) = send_fd {
        send_with_fds(sock, as_bytes(&full), &[sfd]).expect("send_with_fds");
    } else {
        write_all(sock, as_bytes(&full));
    }
    if !payload.is_empty() {
        write_all(sock, payload);
    }

    let mut hdr_buf = [0u8; size_of::<GpuResp>()];
    let mut fd_opt = recv_exact_fd(sock, &mut hdr_buf);
    let resp = from_bytes_copy::<GpuResp>(&hdr_buf).expect("GpuResp decode");
    assert_eq!(resp.magic, MAGIC_GPU);
    assert_eq!(resp.version, PROTO_VERSION);

    let mut out = vec![0u8; resp.payload_len as usize];
    if !out.is_empty() {
        let extra = recv_exact_fd(sock, &mut out);
        if fd_opt.is_none() {
            fd_opt = extra;
        } else if let Some(f) = extra {
            unsafe {
                libc::close(f);
            }
        }
    }
    (resp, out, fd_opt)
}

fn rpc(sock: RawFd, req: &GpuReq, payload: &[u8]) -> (GpuResp, Vec<u8>, Option<RawFd>) {
    rpc_with_fd(sock, req, payload, None)
}

fn make_req(opcode: u16) -> GpuReq {
    GpuReq {
        magic: MAGIC_GPU,
        version: PROTO_VERSION,
        opcode,
        ..Default::default()
    }
}

fn pread_all(fd: RawFd, len: usize) -> Vec<u8> {
    let mut buf = vec![0u8; len];
    let mut off = 0;
    while off < len {
        let n = unsafe { libc::pread(fd, buf[off..].as_mut_ptr().cast(), len - off, off as _) };
        assert!(n > 0, "pread failed");
        off += n as usize;
    }
    buf
}

fn make_memfd_with_data(data: &[u8]) -> RawFd {
    let fd = unsafe {
        libc::syscall(
            libc::SYS_memfd_create,
            c"caracal-import".as_ptr(),
            libc::MFD_CLOEXEC,
        ) as RawFd
    };
    assert!(fd >= 0, "memfd_create failed");
    assert_eq!(unsafe { libc::ftruncate(fd, data.len() as libc::off_t) }, 0);
    let n = unsafe { libc::pwrite(fd, data.as_ptr().cast(), data.len(), 0) };
    assert_eq!(n, data.len() as isize);
    fd
}

fn main() {
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let temp_dir =
        std::env::temp_dir().join(format!("caracal-gpu-test-{}-{nonce}", std::process::id()));
    let mut server =
        GpuServer::start(&temp_dir, cfg!(target_os = "android")).expect("GpuServer::start failed");

    // Verify directory 0700 and socket 0600 permissions.
    let dir_mode = std::fs::metadata(&temp_dir).unwrap().permissions().mode() & 0o777;
    assert_eq!(dir_mode, 0o700, "caps dir must be 0700");
    let sock_mode = std::fs::metadata(server.socket_path())
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(sock_mode, 0o600, "gpu.sock must be 0600");

    // Client 1: exercise ALL 14 opcodes.
    let sock = connect_unix(server.socket_path());
    let uid = unsafe { libc::getuid() };
    assert_eq!(check_peercred(sock, uid), Ok(()));
    assert_eq!(
        check_peercred(sock, uid.wrapping_add(1)),
        Err(-libc::EACCES)
    );

    // 1. PING
    let mut r = make_req(GPU_OP_PING);
    r.arg0 = 0x1234_5678_9ABC_DEF0;
    let (resp, _, _) = rpc(sock, &r, &[]);
    assert_eq!(resp.status, GPU_STATUS_OK);
    assert_eq!(resp.value0, r.arg0);

    // 2. GET_PARAM (all 4 keys + unsupported key)
    for (key, expected) in [
        (
            GPU_PARAM_VULKAN_API,
            Some(u64::from(server.gpu_info().api_version)),
        ),
        (GPU_PARAM_AHB_SUPPORTED, None),
        (GPU_PARAM_MAX_CONTEXTS, Some(MAX_CONTEXTS as u64)),
        (GPU_PARAM_MAX_RESOURCES, Some(MAX_RESOURCES as u64)),
    ] {
        let mut p = make_req(GPU_OP_GET_PARAM);
        p.arg0 = key;
        let (pr, _, _) = rpc(sock, &p, &[]);
        assert_eq!(pr.status, GPU_STATUS_OK);
        if let Some(exp) = expected {
            assert_eq!(pr.value0, exp);
        }
    }
    let mut bad_param = make_req(GPU_OP_GET_PARAM);
    bad_param.arg0 = 9999;
    assert_eq!(
        rpc(sock, &bad_param, &[]).0.status,
        GPU_STATUS_ERR_UNSUPPORTED
    );

    // 3. GET_CAPS
    let (caps_resp, caps_bytes, _) = rpc(sock, &make_req(GPU_OP_GET_CAPS), &[]);
    assert_eq!(caps_resp.status, GPU_STATUS_OK);
    let caps = String::from_utf8(caps_bytes).expect("utf8 caps");
    assert!(caps.contains("vulkan="));
    assert!(caps.contains("device="));
    assert!(caps.contains("ahb="));

    // 4. CONTEXT_INIT
    let (ctx_resp, _, _) = rpc(sock, &make_req(GPU_OP_CONTEXT_INIT), &[]);
    assert_eq!(ctx_resp.status, GPU_STATUS_OK);
    let ctx_id = ctx_resp.value0;
    assert!(ctx_id > 0);

    // 5. RESOURCE_CREATE_3D
    let mut c3d = make_req(GPU_OP_RESOURCE_CREATE_3D);
    c3d.ctx_id = ctx_id;
    c3d.arg0 = 32;
    c3d.arg1 = 16;
    c3d.arg2 = 32 * 16 * 4;
    let (r3d, _, _) = rpc(sock, &c3d, &[]);
    assert_eq!(r3d.status, GPU_STATUS_OK);
    let res3d_id = r3d.value0;
    assert!(res3d_id > 0);

    // 6. RESOURCE_CREATE_BLOB
    let mut cblob = make_req(GPU_OP_RESOURCE_CREATE_BLOB);
    cblob.ctx_id = ctx_id;
    cblob.arg0 = 4096;
    let (rblob, _, _) = rpc(sock, &cblob, &[]);
    assert_eq!(rblob.status, GPU_STATUS_OK);
    let blob_id = rblob.value0;
    assert!(blob_id > 0);

    // 8. RESOURCE_INFO
    let mut info = make_req(GPU_OP_RESOURCE_INFO);
    info.ctx_id = ctx_id;
    info.res_id = res3d_id;
    let (ir, _, _) = rpc(sock, &info, &[]);
    assert_eq!(ir.status, GPU_STATUS_OK);
    assert_eq!(ir.value0, 32 * 16 * 4);
    assert_eq!(ir.value1, 32 | (16 << 32));

    // 12. TRANSFER_TO_HOST
    let payload: Vec<u8> = (0..(32 * 16 * 4)).map(|i| (i * 13 + 7) as u8).collect();
    let mut xto = make_req(GPU_OP_TRANSFER_TO_HOST);
    xto.ctx_id = ctx_id;
    xto.res_id = res3d_id;
    let (xtor, _, _) = rpc(sock, &xto, &payload);
    assert_eq!(xtor.status, GPU_STATUS_OK);
    assert_eq!(xtor.value0, payload.len() as u64);

    // 13. TRANSFER_FROM_HOST
    let mut xfrom = make_req(GPU_OP_TRANSFER_FROM_HOST);
    xfrom.ctx_id = ctx_id;
    xfrom.res_id = res3d_id;
    xfrom.arg0 = payload.len() as u64;
    let (xfr, readback, _) = rpc(sock, &xfrom, &[]);
    assert_eq!(xfr.status, GPU_STATUS_OK);
    assert_eq!(readback, payload);

    // 9. EXPORT_BLOB
    let mut exp = make_req(GPU_OP_EXPORT_BLOB);
    exp.ctx_id = ctx_id;
    exp.res_id = res3d_id;
    let (expr, _, exp_fd) = rpc(sock, &exp, &[]);
    assert_eq!(expr.status, GPU_STATUS_OK);
    assert_eq!(expr.value0, payload.len() as u64);
    let efd = exp_fd.expect("EXPORT_BLOB must send fd");
    let fd_bytes = pread_all(efd, payload.len());
    unsafe {
        libc::close(efd);
    }
    assert_eq!(fd_bytes, payload);

    // 10. IMPORT_FD
    let import_data: Vec<u8> = (0..1024).map(|i| 0xA5 ^ (i as u8)).collect();
    let imp_fd = make_memfd_with_data(&import_data);
    let mut imp = make_req(GPU_OP_IMPORT_FD);
    imp.ctx_id = ctx_id;
    imp.arg0 = import_data.len() as u64;
    let (impr, _, _) = rpc_with_fd(sock, &imp, &[], Some(imp_fd));
    unsafe {
        libc::close(imp_fd);
    }
    assert_eq!(impr.status, GPU_STATUS_OK);
    let imported_id = impr.value0;
    assert!(imported_id > 0);

    let mut imp_read = make_req(GPU_OP_TRANSFER_FROM_HOST);
    imp_read.ctx_id = ctx_id;
    imp_read.res_id = imported_id;
    imp_read.arg0 = import_data.len() as u64;
    let (irr, imp_bytes, _) = rpc(sock, &imp_read, &[]);
    assert_eq!(irr.status, GPU_STATUS_OK);
    assert_eq!(imp_bytes, import_data);

    // 11. EXECBUFFER (including partial damage rect + fence request flags)
    let mut exec = make_req(GPU_OP_EXECBUFFER);
    exec.ctx_id = ctx_id;
    exec.res_id = res3d_id;
    let (exr, _, _) = rpc(sock, &exec, b"CMD_STREAM_TEST");
    assert_eq!(exr.status, GPU_STATUS_OK);
    let fence_id = exr.value0;
    assert!(fence_id > 0);

    let mut exec_dmg = make_req(GPU_OP_EXECBUFFER);
    exec_dmg.ctx_id = ctx_id;
    exec_dmg.res_id = res3d_id;
    exec_dmg.flags = GPU_FLAG_DAMAGE_RECT | GPU_FLAG_RETURN_FENCE;
    exec_dmg.arg0 = 4 | (2 << 32);
    exec_dmg.arg1 = 16 | (8 << 32);
    let (exdr, _, exdr_fd) = rpc(sock, &exec_dmg, &[]);
    assert_eq!(exdr.status, GPU_STATUS_OK);
    assert!(exdr.value0 > fence_id);
    if let Some(ffd) = exdr_fd {
        unsafe { libc::close(ffd) };
    }

    // 14. WAIT
    let mut wait = make_req(GPU_OP_WAIT);
    wait.ctx_id = ctx_id;
    wait.fence_id = fence_id;
    assert_eq!(rpc(sock, &wait, &[]).0.status, GPU_STATUS_OK);
    let mut bad_wait = make_req(GPU_OP_WAIT);
    bad_wait.fence_id = fence_id + 9999;
    assert_eq!(rpc(sock, &bad_wait, &[]).0.status, GPU_STATUS_ERR_INVALID);

    // 15. EXPORT_AHB token export & release
    let mut ahb_exp = make_req(GPU_OP_EXPORT_AHB);
    ahb_exp.ctx_id = ctx_id;
    ahb_exp.res_id = res3d_id;
    ahb_exp.flags = GPU_FLAG_EXPORT_TOKEN;
    let (tok_r, _, _) = rpc(sock, &ahb_exp, &[]);
    assert_eq!(tok_r.status, GPU_STATUS_OK);
    assert!(tok_r.value0 > 0);
    let mut ahb_rel = make_req(GPU_OP_EXPORT_AHB);
    ahb_rel.flags = GPU_FLAG_RELEASE_TOKEN;
    ahb_rel.arg0 = tok_r.value0;
    assert_eq!(rpc(sock, &ahb_rel, &[]).0.status, GPU_STATUS_OK);

    // 7. RESOURCE_UNREF
    for rid in [res3d_id, blob_id, imported_id] {
        let mut unref = make_req(GPU_OP_RESOURCE_UNREF);
        unref.ctx_id = ctx_id;
        unref.res_id = rid;
        assert_eq!(rpc(sock, &unref, &[]).0.status, GPU_STATUS_OK);
    }
    assert_eq!(rpc(sock, &info, &[]).0.status, GPU_STATUS_ERR_INVALID);

    // 1 MiB transfer throughput sanity check (16 roundtrips).
    let bench_size = 1024 * 1024usize;
    let bench_iters = 16usize;
    let mut cbench = make_req(GPU_OP_RESOURCE_CREATE_BLOB);
    cbench.ctx_id = ctx_id;
    cbench.arg0 = bench_size as u64;
    let (rbench, _, _) = rpc(sock, &cbench, &[]);
    assert_eq!(rbench.status, GPU_STATUS_OK);
    let bench_id = rbench.value0;
    let bench_payload: Vec<u8> = (0..bench_size).map(|i| (i & 0xFF) as u8).collect();
    let bench_start = std::time::Instant::now();
    for _ in 0..bench_iters {
        let mut bxto = make_req(GPU_OP_TRANSFER_TO_HOST);
        bxto.ctx_id = ctx_id;
        bxto.res_id = bench_id;
        let (br, _, _) = rpc(sock, &bxto, &bench_payload);
        assert_eq!(br.status, GPU_STATUS_OK);

        let mut bxfrom = make_req(GPU_OP_TRANSFER_FROM_HOST);
        bxfrom.ctx_id = ctx_id;
        bxfrom.res_id = bench_id;
        bxfrom.arg0 = bench_size as u64;
        let (br2, out2, _) = rpc(sock, &bxfrom, &[]);
        assert_eq!(br2.status, GPU_STATUS_OK);
        assert_eq!(out2.len(), bench_size);
    }
    let elapsed_s = bench_start.elapsed().as_secs_f64().max(1e-6);
    let total_mb = (bench_size * bench_iters * 2) as f64 / (1024.0 * 1024.0);
    let mb_per_s = total_mb / elapsed_s;
    let mut unref_bench = make_req(GPU_OP_RESOURCE_UNREF);
    unref_bench.ctx_id = ctx_id;
    unref_bench.res_id = bench_id;
    assert_eq!(rpc(sock, &unref_bench, &[]).0.status, GPU_STATUS_OK);

    // Leave one dangling resource before disconnect to test cleanup.
    let (leak_res, _, _) = rpc(sock, &cblob, &[]);
    assert_eq!(leak_res.status, GPU_STATUS_OK);
    unsafe {
        libc::close(sock);
    }

    // Wait briefly for server to reap client 1.
    for _ in 0..50 {
        if server.active_clients() == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(server.active_clients(), 0);

    // Client 2: reconnect after client 1 disconnect and verify server is healthy.
    let sock2 = connect_unix(server.socket_path());
    let mut p2 = make_req(GPU_OP_PING);
    p2.arg0 = 0x55AA;
    let (p2r, _, _) = rpc(sock2, &p2, &[]);
    assert_eq!(p2r.status, GPU_STATUS_OK);
    assert_eq!(p2r.value0, 0x55AA);
    unsafe {
        libc::close(sock2);
    }

    assert!(server.request_count() >= 14);
    server.stop();
    assert!(
        !server.socket_path().exists(),
        "socket should be unlinked on stop"
    );
    let _ = std::fs::remove_dir_all(&temp_dir);

    println!(
        "GPU_HOST_TEST_PASS caps=\"{caps}\" requests={} mb_per_s={mb_per_s:.1}",
        server.request_count()
    );
}
