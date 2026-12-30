//! Pure-Rust static `musl` `sudo` client for Caracal.
//!
//! When already running as virtual root (`geteuid() == 0`), executes the target
//! command directly without injecting `LD_PRELOAD`. When running as standard
//! user (`uid=1000`), connects to `$CARACAL_CAPS_DIR/elevate.sock` and passes
//! stdin/stdout/stderr via `SCM_RIGHTS` so the host-audited broker can spawn an
//! isolated `caracal-tracebox -0 --landlock-profile admin` child.

use std::env;
use std::ffi::CString;
use std::io::{Read, Write};
use std::mem::size_of;
use std::os::unix::io::AsRawFd;
use std::os::unix::net::UnixStream;
use std::process::ExitCode;
use std::sync::atomic::{AtomicI32, Ordering};

use caracal_proto::{
    as_bytes, encode_elevate_payload, from_bytes_copy, send_with_fds, ElevateReqHdr, ElevateResp,
    ELEVATE_FLAG_NON_INTERACTIVE, ELEVATE_FLAG_PRESERVE_ENV, ELEVATE_STATUS_OK, MAGIC_ELEVATE,
    PROTO_VERSION,
};

const DEFAULT_CAPS_DIR: &str = "/run/caracal-host/caps";
const MAX_ERR_MSG_BYTES: usize = 4096;

static PENDING_SIGNAL: AtomicI32 = AtomicI32::new(0);

extern "C" fn signal_handler(sig: libc::c_int) {
    PENDING_SIGNAL.store(sig, Ordering::Release);
}

#[derive(Debug, PartialEq, Eq)]
struct ParsedArgs {
    flags: u16,
    argv: Vec<String>,
    no_op: bool,
}

fn parse_sudo_args(raw: &[String]) -> Result<ParsedArgs, String> {
    let mut flags = 0u16;
    let mut login_or_shell = false;
    let mut idx = 0usize;
    while idx < raw.len() {
        let arg = &raw[idx];
        if arg == "--" {
            idx += 1;
            break;
        }
        if !arg.starts_with('-') || arg == "-" {
            break;
        }
        match arg.as_str() {
            "-u" => {
                idx += 1;
                let user = raw
                    .get(idx)
                    .ok_or_else(|| "sudo: option requires an argument -- 'u'".to_owned())?;
                if user != "root" && user != "0" {
                    return Err(format!("sudo: unsupported target user '{user}'"));
                }
            }
            "-g" | "-C" | "-h" | "-p" => {
                idx += 1;
                if idx >= raw.len() {
                    return Err(format!("sudo: option requires an argument -- '{arg}'"));
                }
            }
            "-E" => flags |= ELEVATE_FLAG_PRESERVE_ENV,
            "-n" => flags |= ELEVATE_FLAG_NON_INTERACTIVE,
            "-s" | "-i" => login_or_shell = true,
            "-H" | "-b" => {}
            "-k" | "-K" | "-v" => {
                if raw.len() == 1 {
                    return Ok(ParsedArgs {
                        flags,
                        argv: Vec::new(),
                        no_op: true,
                    });
                }
            }
            _ => {
                // Support combined short flags like -nE.
                for ch in arg[1..].chars() {
                    match ch {
                        'E' => flags |= ELEVATE_FLAG_PRESERVE_ENV,
                        'n' => flags |= ELEVATE_FLAG_NON_INTERACTIVE,
                        's' | 'i' => login_or_shell = true,
                        'H' | 'b' | 'k' | 'K' | 'v' => {}
                        _ => return Err(format!("sudo: invalid option -- '{ch}'")),
                    }
                }
            }
        }
        idx += 1;
    }

    let mut argv: Vec<String> = raw[idx..].to_vec();
    if argv.is_empty() {
        if login_or_shell {
            let shell = env::var("SHELL")
                .ok()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "/bin/sh".to_owned());
            argv.push(shell);
        } else {
            return Ok(ParsedArgs {
                flags,
                argv,
                no_op: true,
            });
        }
    }
    Ok(ParsedArgs {
        flags,
        argv,
        no_op: false,
    })
}

fn is_safe_forwarded_env_key(key: &str, preserve_all: bool) -> bool {
    if matches!(
        key,
        "LD_PRELOAD" | "LD_AUDIT" | "LD_LIBRARY_PATH" | "LD_ORIGIN_PATH" | "IFS"
    ) {
        return false;
    }
    if preserve_all {
        return true;
    }
    matches!(
        key,
        "TERM" | "COLORTERM" | "LANG" | "PATH" | "WAYLAND_DISPLAY" | "DISPLAY" | "XDG_RUNTIME_DIR"
    ) || key.starts_with("LC_")
        || key.starts_with("CARACAL_")
}

fn collect_forwarded_env(preserve_all: bool) -> Vec<String> {
    env::vars()
        .filter(|(k, _)| is_safe_forwarded_env_key(k, preserve_all))
        .map(|(k, v)| format!("{k}={v}"))
        .collect()
}

fn resolve_executable(cmd: &str) -> Option<CString> {
    if cmd.contains('/') {
        return CString::new(cmd).ok();
    }
    let path_var = env::var("PATH").unwrap_or_else(|_| "/usr/local/bin:/usr/bin:/bin".to_owned());
    for dir in path_var.split(':') {
        let base = if dir.is_empty() { "." } else { dir };
        let candidate = format!("{base}/{cmd}");
        if let Ok(cs) = CString::new(candidate) {
            if unsafe { libc::access(cs.as_ptr(), libc::X_OK) } == 0 {
                return Some(cs);
            }
        }
    }
    CString::new(cmd).ok()
}

macro_rules! safe_eprintln {
    ($($arg:tt)*) => {{
        let mut __err = ::std::io::stderr().lock();
        let _ = ::std::io::Write::write_fmt(&mut __err, ::std::format_args!($($arg)*));
        let _ = ::std::io::Write::write_all(&mut __err, b"\n");
    }};
}

fn exec_direct(argv: &[String]) -> ExitCode {
    let Some(prog) = resolve_executable(&argv[0]) else {
        safe_eprintln!("sudo: invalid command path");
        return ExitCode::from(126);
    };
    let mut c_args: Vec<CString> = Vec::with_capacity(argv.len());
    for a in argv {
        match CString::new(a.as_str()) {
            Ok(cs) => c_args.push(cs),
            Err(_) => {
                safe_eprintln!("sudo: invalid NUL byte in argument");
                return ExitCode::from(126);
            }
        }
    }
    let mut ptrs: Vec<*const libc::c_char> = c_args.iter().map(|s| s.as_ptr()).collect();
    ptrs.push(std::ptr::null());
    unsafe {
        libc::execv(prog.as_ptr(), ptrs.as_ptr());
    }
    let err = std::io::Error::last_os_error();
    safe_eprintln!("sudo: {}: {err}", argv[0]);
    ExitCode::from(127)
}

fn install_signal_handlers() {
    unsafe {
        libc::signal(libc::SIGINT, signal_handler as *const () as usize);
        libc::signal(libc::SIGTERM, signal_handler as *const () as usize);
        libc::signal(libc::SIGHUP, signal_handler as *const () as usize);
    }
}

fn request_elevation(parsed: &ParsedArgs) -> ExitCode {
    let caps_dir = env::var("CARACAL_CAPS_DIR")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_CAPS_DIR.to_owned());
    let sock_path = format!("{caps_dir}/elevate.sock");
    let mut stream = match UnixStream::connect(&sock_path) {
        Ok(s) => s,
        Err(e) => {
            safe_eprintln!("sudo: elevation broker unavailable ({sock_path}): {e}");
            return ExitCode::from(1);
        }
    };

    let cwd = env::current_dir()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "/".to_owned());
    let env_list = collect_forwarded_env((parsed.flags & ELEVATE_FLAG_PRESERVE_ENV) != 0);
    let payload = match encode_elevate_payload(&cwd, &parsed.argv, &env_list) {
        Ok(p) => p,
        Err(_) => {
            safe_eprintln!("sudo: command payload too large or invalid");
            return ExitCode::from(1);
        }
    };
    let hdr = ElevateReqHdr {
        magic: MAGIC_ELEVATE,
        version: PROTO_VERSION,
        flags: parsed.flags,
        payload_len: payload.len() as u32,
        reserved: 0,
    };

    let fds = [
        std::io::stdin().as_raw_fd(),
        std::io::stdout().as_raw_fd(),
        std::io::stderr().as_raw_fd(),
    ];
    if let Err(rc) = send_with_fds(stream.as_raw_fd(), as_bytes(&hdr), &fds) {
        safe_eprintln!(
            "sudo: failed to pass PTY descriptors: {}",
            std::io::Error::from_raw_os_error(-rc)
        );
        return ExitCode::from(1);
    }
    if let Err(e) = stream.write_all(&payload) {
        safe_eprintln!("sudo: failed to send elevation request: {e}");
        return ExitCode::from(1);
    }
    let _ = stream.flush();

    install_signal_handlers();
    let mut pfd = libc::pollfd {
        fd: stream.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    loop {
        let sig = PENDING_SIGNAL.swap(0, Ordering::AcqRel);
        if sig != 0 {
            let b = [sig as u8];
            let _ = stream.write_all(&b);
            let _ = stream.flush();
        }
        let pr = unsafe { libc::poll(&mut pfd, 1, 50) };
        if pr > 0 && (pfd.revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR)) != 0 {
            break;
        }
    }

    let mut resp_buf = [0u8; size_of::<ElevateResp>()];
    if let Err(e) = stream.read_exact(&mut resp_buf) {
        safe_eprintln!("sudo: elevation broker closed unexpectedly: {e}");
        return ExitCode::from(1);
    }
    let Some(resp) = from_bytes_copy::<ElevateResp>(&resp_buf) else {
        safe_eprintln!("sudo: invalid elevation response");
        return ExitCode::from(1);
    };
    if resp.magic != MAGIC_ELEVATE || resp.version != PROTO_VERSION {
        safe_eprintln!("sudo: elevation protocol mismatch");
        return ExitCode::from(1);
    }
    if resp.msg_len > 0 && (resp.msg_len as usize) <= MAX_ERR_MSG_BYTES {
        let mut msg = vec![0u8; resp.msg_len as usize];
        if stream.read_exact(&mut msg).is_ok() {
            let text = String::from_utf8_lossy(&msg);
            if !text.is_empty() {
                safe_eprintln!("{text}");
            }
        }
    }
    if resp.status != ELEVATE_STATUS_OK {
        return ExitCode::from(1);
    }
    ExitCode::from(resp.exit_code.clamp(0, 255) as u8)
}

fn main() -> ExitCode {
    let raw: Vec<String> = env::args().skip(1).collect();
    let parsed = match parse_sudo_args(&raw) {
        Ok(p) => p,
        Err(msg) => {
            safe_eprintln!("{msg}");
            return ExitCode::from(1);
        }
    };
    if parsed.no_op {
        return ExitCode::from(0);
    }
    if unsafe { libc::geteuid() } == 0 {
        return exec_direct(&parsed.argv);
    }
    request_elevation(&parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_sudo_flags_and_env_filtering() {
        let raw = vec![
            "-nE".to_owned(),
            "-u".to_owned(),
            "root".to_owned(),
            "--".to_owned(),
            "apt-get".to_owned(),
            "upgrade".to_owned(),
        ];
        let parsed = parse_sudo_args(&raw).unwrap();
        assert_eq!(
            parsed.flags,
            ELEVATE_FLAG_NON_INTERACTIVE | ELEVATE_FLAG_PRESERVE_ENV
        );
        assert_eq!(parsed.argv, vec!["apt-get", "upgrade"]);
        assert!(!parsed.no_op);

        assert!(parse_sudo_args(&["-u".to_owned(), "nobody".to_owned(), "id".to_owned()]).is_err());
        assert!(parse_sudo_args(&["-k".to_owned()]).unwrap().no_op);

        assert!(is_safe_forwarded_env_key("TERM", false));
        assert!(is_safe_forwarded_env_key("CARACAL_CAPS_DIR", false));
        assert!(!is_safe_forwarded_env_key("LD_PRELOAD", true));
        assert!(!is_safe_forwarded_env_key("LD_LIBRARY_PATH", true));
        assert!(is_safe_forwarded_env_key("FOO", true));
        assert!(!is_safe_forwarded_env_key("FOO", false));
    }
}
