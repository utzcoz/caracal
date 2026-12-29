use std::mem::size_of;
use std::sync::atomic::{AtomicBool, Ordering};

static USE_PTRACE_FALLBACK: AtomicBool = AtomicBool::new(false);

pub fn used_ptrace_fallback() -> bool {
    USE_PTRACE_FALLBACK.load(Ordering::Relaxed)
}

#[cfg(target_os = "android")]
unsafe fn errno_ptr() -> *mut libc::c_int {
    libc::__errno()
}

#[cfg(not(target_os = "android"))]
unsafe fn errno_ptr() -> *mut libc::c_int {
    libc::__errno_location()
}

pub fn errno() -> i32 {
    unsafe { *errno_ptr() }
}

pub fn set_errno(val: i32) {
    unsafe {
        *errno_ptr() = val;
    }
}

fn ptrace_read(pid: libc::pid_t, addr: u64, buf: &mut [u8]) -> Result<(), i32> {
    let word_sz = size_of::<libc::c_long>();
    let mut done = 0usize;
    while done < buf.len() {
        let cur = addr + done as u64;
        let aligned = cur & !((word_sz as u64) - 1);
        let skip = (cur - aligned) as usize;
        set_errno(0);
        let word = unsafe {
            libc::ptrace(
                libc::PTRACE_PEEKDATA,
                pid,
                aligned as usize as *mut libc::c_void,
                std::ptr::null_mut::<libc::c_void>(),
            )
        };
        let err = errno();
        if err != 0 {
            return Err(-err);
        }
        let bytes = word.to_ne_bytes();
        let avail = word_sz - skip;
        let take = (buf.len() - done).min(avail);
        buf[done..done + take].copy_from_slice(&bytes[skip..skip + take]);
        done += take;
    }
    Ok(())
}

fn ptrace_write(pid: libc::pid_t, addr: u64, buf: &[u8]) -> Result<(), i32> {
    let word_sz = size_of::<libc::c_long>();
    let mut done = 0usize;
    while done < buf.len() {
        let cur = addr + done as u64;
        let aligned = cur & !((word_sz as u64) - 1);
        let skip = (cur - aligned) as usize;
        let avail = word_sz - skip;
        let take = (buf.len() - done).min(avail);
        let mut bytes = [0u8; size_of::<libc::c_long>()];
        if skip != 0 || take < word_sz {
            set_errno(0);
            let existing = unsafe {
                libc::ptrace(
                    libc::PTRACE_PEEKDATA,
                    pid,
                    aligned as usize as *mut libc::c_void,
                    std::ptr::null_mut::<libc::c_void>(),
                )
            };
            let err = errno();
            if err != 0 {
                return Err(-err);
            }
            bytes = existing.to_ne_bytes();
        }
        bytes[skip..skip + take].copy_from_slice(&buf[done..done + take]);
        let word = libc::c_long::from_ne_bytes(bytes);
        let rc = unsafe {
            libc::ptrace(
                libc::PTRACE_POKEDATA,
                pid,
                aligned as usize as *mut libc::c_void,
                word as usize as *mut libc::c_void,
            )
        };
        if rc != 0 {
            return Err(-errno());
        }
        done += take;
    }
    Ok(())
}

pub fn mem_read(pid: libc::pid_t, addr: u64, buf: &mut [u8]) -> Result<(), i32> {
    if buf.is_empty() {
        return Ok(());
    }
    let mut done = 0usize;
    if !USE_PTRACE_FALLBACK.load(Ordering::Relaxed) {
        while done < buf.len() {
            let rem = buf.len() - done;
            let local = libc::iovec {
                iov_base: unsafe { buf.as_mut_ptr().add(done).cast() },
                iov_len: rem,
            };
            let remote = libc::iovec {
                iov_base: (addr + done as u64) as usize as *mut libc::c_void,
                iov_len: rem,
            };
            let n = unsafe { libc::process_vm_readv(pid, &local, 1, &remote, 1, 0) };
            if n > 0 {
                done += n as usize;
                continue;
            }
            if n == 0 {
                break;
            }
            let err = errno();
            if err == libc::EINTR {
                continue;
            }
            if err == libc::EPERM || err == libc::ENOSYS || err == libc::EACCES {
                USE_PTRACE_FALLBACK.store(true, Ordering::Relaxed);
                break;
            }
            return Err(-err);
        }
        if done == buf.len() {
            return Ok(());
        }
    }
    ptrace_read(pid, addr + done as u64, &mut buf[done..])
}

pub fn mem_write(pid: libc::pid_t, addr: u64, buf: &[u8]) -> Result<(), i32> {
    if buf.is_empty() {
        return Ok(());
    }
    let mut done = 0usize;
    if !USE_PTRACE_FALLBACK.load(Ordering::Relaxed) {
        while done < buf.len() {
            let rem = buf.len() - done;
            let local = libc::iovec {
                iov_base: unsafe { buf.as_ptr().add(done).cast_mut().cast() },
                iov_len: rem,
            };
            let remote = libc::iovec {
                iov_base: (addr + done as u64) as usize as *mut libc::c_void,
                iov_len: rem,
            };
            let n = unsafe { libc::process_vm_writev(pid, &local, 1, &remote, 1, 0) };
            if n > 0 {
                done += n as usize;
                continue;
            }
            if n == 0 {
                break;
            }
            let err = errno();
            if err == libc::EINTR {
                continue;
            }
            if err == libc::EPERM || err == libc::ENOSYS || err == libc::EACCES {
                USE_PTRACE_FALLBACK.store(true, Ordering::Relaxed);
            }
            break;
        }
        if done == buf.len() {
            return Ok(());
        }
    }
    ptrace_write(pid, addr + done as u64, &buf[done..])
}

pub fn mem_read_cstr_into(
    pid: libc::pid_t,
    addr: u64,
    max_len: usize,
    out: &mut Vec<u8>,
) -> Result<(), i32> {
    if addr == 0 || max_len == 0 {
        return Err(-libc::EFAULT);
    }
    out.clear();
    let mut scratch = [0u8; 256];
    let limit = max_len - 1;
    while out.len() < limit {
        let cur = addr + out.len() as u64;
        let page_rem = 4096usize - (cur as usize & 4095usize);
        let chunk = (limit - out.len()).min(256).min(page_rem);
        match mem_read(pid, cur, &mut scratch[..chunk]) {
            Ok(()) => {
                if let Some(pos) = scratch[..chunk].iter().position(|&b| b == 0) {
                    out.extend_from_slice(&scratch[..pos]);
                    return Ok(());
                }
                out.extend_from_slice(&scratch[..chunk]);
            }
            Err(e) => {
                // Fall back to 1-byte reads near unmapped tails.
                if chunk > 1 {
                    let mut one = [0u8; 1];
                    mem_read(pid, cur, &mut one)?;
                    if one[0] == 0 {
                        return Ok(());
                    }
                    out.push(one[0]);
                } else {
                    return Err(e);
                }
            }
        }
    }
    Err(-libc::ENAMETOOLONG)
}

pub fn mem_read_cstr(pid: libc::pid_t, addr: u64, max_len: usize) -> Result<Vec<u8>, i32> {
    let mut out = Vec::new();
    mem_read_cstr_into(pid, addr, max_len, &mut out)?;
    Ok(out)
}

pub fn mem_write_cstr(pid: libc::pid_t, addr: u64, s: &[u8]) -> Result<(), i32> {
    if s.len() < 4096 {
        let mut stack = [0u8; 4096];
        stack[..s.len()].copy_from_slice(s);
        stack[s.len()] = 0;
        return mem_write(pid, addr, &stack[..s.len() + 1]);
    }
    let mut buf = Vec::with_capacity(s.len() + 1);
    buf.extend_from_slice(s);
    buf.push(0);
    mem_write(pid, addr, &buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mem_read_write_empty_and_multipage_self() {
        let pid = unsafe { libc::getpid() };
        assert_eq!(mem_read(pid, 0, &mut []), Ok(()));
        assert_eq!(mem_write(pid, 0, &[]), Ok(()));

        let mut src: Vec<u8> = (0..(12 * 1024)).map(|i| (i & 0xff) as u8).collect();
        let mut dst = vec![0u8; src.len()];
        assert_eq!(mem_read(pid, src.as_ptr() as u64, &mut dst), Ok(()));
        assert_eq!(dst, src);

        let patch: Vec<u8> = (0..(12 * 1024)).map(|i| ((i * 7) & 0xff) as u8).collect();
        assert_eq!(mem_write(pid, src.as_mut_ptr() as u64, &patch), Ok(()));
        assert_eq!(src, patch);
    }
}
