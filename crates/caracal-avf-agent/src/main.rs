macro_rules! safe_eprintln {
    ($($arg:tt)*) => {{
        let mut __err = ::std::io::stderr().lock();
        let _ = ::std::io::Write::write_fmt(&mut __err, ::std::format_args!($($arg)*));
        let _ = ::std::io::Write::write_all(&mut __err, b"\n");
    }};
}

mod codec;
mod executor;

use std::env;
use std::io::{Read, Write};
use std::net::TcpListener;
#[cfg(target_os = "linux")]
use std::os::unix::io::FromRawFd;
#[cfg(target_os = "linux")]
use std::os::unix::net::UnixStream;
use std::time::Duration;

use codec::{decode_exec_request, encode_exec_result, read_framed, write_framed, ExecResponse};
use executor::{execute_request, ExecConfig, DEFAULT_EXEC_TIMEOUT_SECS, DEFAULT_MAX_OUTPUT_BYTES};

const DEFAULT_TCP_LISTEN: &str = "127.0.0.1:44100";

enum ListenMode {
    Tcp(String),
    Vsock(u32),
}

struct CliArgs {
    mode: ListenMode,
    cfg: ExecConfig,
    once: bool,
}

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<CliArgs, String> {
    let mut mode = ListenMode::Tcp(String::from(DEFAULT_TCP_LISTEN));
    let mut timeout_secs = DEFAULT_EXEC_TIMEOUT_SECS;
    let mut max_output_bytes = DEFAULT_MAX_OUTPUT_BYTES;
    let mut once = false;
    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--listen" => {
                let val = iter
                    .next()
                    .ok_or_else(|| String::from("--listen requires <host:port>"))?;
                mode = ListenMode::Tcp(val);
            }
            "--vsock-port" => {
                let val = iter
                    .next()
                    .ok_or_else(|| String::from("--vsock-port requires <port>"))?;
                let port: u32 = val
                    .parse()
                    .map_err(|_| format!("invalid --vsock-port value: {val}"))?;
                if port == 0 {
                    return Err(String::from("--vsock-port must be > 0"));
                }
                mode = ListenMode::Vsock(port);
            }
            "--exec-timeout" => {
                let val = iter
                    .next()
                    .ok_or_else(|| String::from("--exec-timeout requires <secs>"))?;
                timeout_secs = val
                    .parse()
                    .ok()
                    .filter(|&v| v > 0)
                    .ok_or_else(|| format!("invalid --exec-timeout value: {val}"))?;
            }
            "--max-output" => {
                let val = iter
                    .next()
                    .ok_or_else(|| String::from("--max-output requires <bytes>"))?;
                max_output_bytes = val
                    .parse()
                    .ok()
                    .filter(|&v| v > 0)
                    .ok_or_else(|| format!("invalid --max-output value: {val}"))?;
            }
            "--once" => once = true,
            "-h" | "--help" => {
                return Err(String::from(
                    "usage: caracal-avf-agent [--listen <host:port> | --vsock-port <port>] [--exec-timeout <secs>] [--max-output <bytes>] [--once]",
                ));
            }
            other => return Err(format!("unknown option: {other}")),
        }
    }
    Ok(CliArgs {
        mode,
        cfg: ExecConfig {
            timeout: Duration::from_secs(timeout_secs),
            max_output_bytes,
        },
        once,
    })
}

fn handle_stream<S: Read + Write>(stream: &mut S, cfg: &ExecConfig) {
    let payload = match read_framed(stream) {
        Ok(p) => p,
        Err(e) => {
            safe_eprintln!("caracal-avf-agent: read_framed error: {e}");
            return;
        }
    };
    let resp = match decode_exec_request(&payload) {
        Ok(req) => execute_request(&req, cfg),
        Err(e) => ExecResponse {
            exit_code: -1,
            output: format!("invalid AVF request: {e}"),
        },
    };
    if let Ok(encoded) = encode_exec_result(&resp) {
        if let Err(e) = write_framed(stream, &encoded) {
            safe_eprintln!("caracal-avf-agent: write_framed error: {e}");
        }
    }
}

fn serve_tcp(addr: &str, cfg: &ExecConfig, once: bool) -> Result<(), String> {
    let listener = TcpListener::bind(addr).map_err(|e| format!("bind({addr}) failed: {e}"))?;
    safe_eprintln!("caracal-avf-agent: listening on tcp://{addr}");
    for incoming in listener.incoming() {
        match incoming {
            Ok(mut stream) => {
                handle_stream(&mut stream, cfg);
                if once {
                    break;
                }
            }
            Err(e) => safe_eprintln!("caracal-avf-agent: accept error: {e}"),
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn serve_vsock(port: u32, cfg: &ExecConfig, once: bool) -> Result<(), String> {
    use core::mem::{size_of, zeroed};
    let listen_fd =
        unsafe { libc::socket(libc::AF_VSOCK, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) };
    if listen_fd < 0 {
        return Err(format!(
            "socket(AF_VSOCK) failed: {}",
            std::io::Error::last_os_error()
        ));
    }
    let mut addr: libc::sockaddr_vm = unsafe { zeroed() };
    addr.svm_family = libc::AF_VSOCK as libc::sa_family_t;
    addr.svm_port = port;
    addr.svm_cid = libc::VMADDR_CID_ANY;
    let bind_rc = unsafe {
        libc::bind(
            listen_fd,
            (&addr as *const libc::sockaddr_vm).cast(),
            size_of::<libc::sockaddr_vm>() as libc::socklen_t,
        )
    };
    if bind_rc != 0 {
        let err = std::io::Error::last_os_error();
        unsafe { libc::close(listen_fd) };
        return Err(format!("bind(AF_VSOCK:{port}) failed: {err}"));
    }
    if unsafe { libc::listen(listen_fd, 16) } != 0 {
        let err = std::io::Error::last_os_error();
        unsafe { libc::close(listen_fd) };
        return Err(format!("listen(AF_VSOCK:{port}) failed: {err}"));
    }
    safe_eprintln!("caracal-avf-agent: listening on vsock://any:{port}");
    loop {
        let cfd = unsafe {
            libc::accept4(
                listen_fd,
                core::ptr::null_mut(),
                core::ptr::null_mut(),
                libc::SOCK_CLOEXEC,
            )
        };
        if cfd < 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            safe_eprintln!("caracal-avf-agent: vsock accept error: {err}");
            break;
        }
        let mut stream = unsafe { UnixStream::from_raw_fd(cfd) };
        handle_stream(&mut stream, cfg);
        if once {
            break;
        }
    }
    unsafe { libc::close(listen_fd) };
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn serve_vsock(_port: u32, _cfg: &ExecConfig, _once: bool) -> Result<(), String> {
    Err(String::from("AF_VSOCK is only supported on Linux"))
}

fn main() {
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
    let args = match parse_args(env::args().skip(1)) {
        Ok(a) => a,
        Err(msg) => {
            safe_eprintln!("{msg}");
            std::process::exit(if msg.starts_with("usage:") { 0 } else { 2 });
        }
    };
    let result = match args.mode {
        ListenMode::Tcp(addr) => serve_tcp(&addr, &args.cfg, args.once),
        ListenMode::Vsock(port) => serve_vsock(port, &args.cfg, args.once),
    };
    if let Err(err) = result {
        safe_eprintln!("caracal-avf-agent: {err}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use codec::{decode_exec_result, encode_exec_request, SpawnRequest};
    use std::net::TcpStream;
    use std::thread;

    #[test]
    fn loopback_tcp_exec_roundtrip() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            handle_stream(&mut stream, &ExecConfig::default());
        });

        let req = SpawnRequest {
            rootfs_path: String::from("/"),
            working_dir: String::from("/tmp"),
            fake_root: false,
            anon_exec: false,
            command: vec![
                String::from("/bin/sh"),
                String::from("-c"),
                String::from("printf 'avf-ok'"),
            ],
            env: Vec::new(),
            bind_mounts: Vec::new(),
        };
        let payload = encode_exec_request(&req).unwrap();
        let mut client = TcpStream::connect(addr).unwrap();
        write_framed(&mut client, &payload).unwrap();
        let resp_bytes = read_framed(&mut client).unwrap();
        let resp = decode_exec_result(&resp_bytes).unwrap();
        server.join().unwrap();

        assert_eq!(resp.exit_code, 0);
        assert_eq!(resp.output, "avf-ok");
    }
}
