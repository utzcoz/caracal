use crate::arch::{regs_get, regs_get_nr, regs_set, regs_set_ret, CaracalRegs};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Pend {
    None,
    EmuRet,
    Getcwd,
    Readlink,
    MmapExecExit,
    MmapMprotectEnter,
    MmapMprotectExit,
    MprotectAnonCopyExit,
    MprotectAnonFinalEnter,
    MprotectAnonFinalExit,
    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
    SigsysEnter,
    SigsysExit,
    SigsysRestore,
    RestoreOne,
    RestoreTwo,
    LinkFallback,
    ChownFallback,
    StatFixup,
    PeerCred,
    BindAlias,
}

pub struct ProcState {
    pub pid: libc::pid_t,
    pub guest_exe: Vec<u8>,
    pub pending_guest_exe: Option<Vec<u8>>,
    pub in_exec_redirect: bool,

    pub pend: Pend,
    pub emu_ret: i64,

    // For getcwd / readlinkat reverse translation.
    pub out_buf_addr: u64,
    pub out_buf_len: u64,

    // For restoring overwritten pointer args after syscall exit.
    pub restore_arg0_idx: Option<usize>,
    pub restore_arg0_val: u64,
    pub restore_arg1_idx: Option<usize>,
    pub restore_arg1_val: u64,

    // For --anon-exec mmap -> pread/write -> mprotect sequence and SIGSYS rewrite.
    pub saved_regs: CaracalRegs,
    pub sigsys_restore_regs: Option<CaracalRegs>,
    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
    pub unhandled_sigsys_logs: u8,
    pub mmap_fd_copy: libc::c_int,
    pub mmap_off: u64,
    pub mmap_len: u64,
    pub mmap_orig_prot: u64,
    pub mmap_mapped_addr: u64,
    pub mprotect_saved_bytes: Vec<u8>,

    // For SELinux-blocked linkat()/link() copy fallback.
    pub link_old_host: Vec<u8>,
    pub link_new_host: Vec<u8>,
    pub link_follow: bool,

    // For patching st_nlink/stx_nlink and virtual st_uid/st_gid on stat exit.
    pub stat_buf_addr: u64,
    pub stat_is_statx: bool,
    pub stat_nlink: Option<u32>,
    pub stat_owner: Option<(u32, u32)>,

    // For virtualizing getsockopt(SOL_SOCKET, SO_PEERCRED).
    pub peercred_buf_addr: u64,
    pub peercred_len_addr: u64,

    // For aliasing AF_UNIX bind paths that exceed sockaddr_un.sun_path.
    pub bind_alias_link_host: Vec<u8>,
    pub bind_alias_target_guest: Vec<u8>,
    pub bind_alias_sock_host: Vec<u8>,
}

impl ProcState {
    pub fn new(pid: libc::pid_t, guest_exe: Vec<u8>) -> Self {
        Self {
            pid,
            guest_exe,
            pending_guest_exe: None,
            in_exec_redirect: false,
            pend: Pend::None,
            emu_ret: 0,
            out_buf_addr: 0,
            out_buf_len: 0,
            restore_arg0_idx: None,
            restore_arg0_val: 0,
            restore_arg1_idx: None,
            restore_arg1_val: 0,
            saved_regs: CaracalRegs::default(),
            sigsys_restore_regs: None,
            unhandled_sigsys_logs: 0,
            mmap_fd_copy: -1,
            mmap_off: 0,
            mmap_len: 0,
            mmap_orig_prot: 0,
            mmap_mapped_addr: 0,
            mprotect_saved_bytes: Vec::new(),
            link_old_host: Vec::new(),
            link_new_host: Vec::new(),
            link_follow: false,
            stat_buf_addr: 0,
            stat_is_statx: false,
            stat_nlink: None,
            stat_owner: None,
            peercred_buf_addr: 0,
            peercred_len_addr: 0,
            bind_alias_link_host: Vec::new(),
            bind_alias_target_guest: Vec::new(),
            bind_alias_sock_host: Vec::new(),
        }
    }

    pub fn close_mmap_fd(&mut self) {
        if self.mmap_fd_copy >= 0 {
            unsafe {
                libc::close(self.mmap_fd_copy);
            }
            self.mmap_fd_copy = -1;
        }
    }

    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
    pub fn orig_arg_or(&self, idx: usize, current: u64) -> u64 {
        if self.restore_arg0_idx == Some(idx) && self.restore_arg0_val != 0 {
            self.restore_arg0_val
        } else if self.restore_arg1_idx == Some(idx) && self.restore_arg1_val != 0 {
            self.restore_arg1_val
        } else {
            current
        }
    }

    #[cfg_attr(not(target_arch = "x86_64"), allow(dead_code))]
    pub fn clear_pending_rewrite(&mut self) {
        self.pend = Pend::None;
        self.restore_arg0_idx = None;
        self.restore_arg0_val = 0;
        self.restore_arg1_idx = None;
        self.restore_arg1_val = 0;
        self.stat_buf_addr = 0;
        self.stat_is_statx = false;
        self.stat_nlink = None;
        self.stat_owner = None;
        self.link_old_host.clear();
        self.link_new_host.clear();
        self.link_follow = false;
        self.sigsys_restore_regs = None;
    }
}

impl Drop for ProcState {
    fn drop(&mut self) {
        self.close_mmap_fd();
    }
}

#[cfg(any(target_arch = "x86_64", test))]
fn timeval_to_timespec(tv_sec: i64, tv_usec: i64) -> Option<(i64, i64)> {
    if !(0..1_000_000).contains(&tv_usec) {
        return None;
    }
    Some((tv_sec, tv_usec * 1_000))
}

/// Rewrite legacy syscalls blocked by Android's Zygote SECCOMP_RET_TRAP filter
/// into modern *at / dup3 / pipe2 / epoll_pwait / ppoll / etc. equivalents.
/// Returns: `true` to resume with `PTRACE_SYSCALL`, `false` for `PTRACE_CONT`.
pub fn handle_sigsys(ps: &mut ProcState, _fake_root: bool, verbose: bool) -> bool {
    let mut cr = CaracalRegs::default();
    if regs_get(ps.pid, &mut cr).is_err() {
        return false;
    }
    let nr = regs_get_nr(&cr);

    #[cfg(target_arch = "x86_64")]
    {
        use crate::arch::{
            regs_get_arg, regs_get_sp, regs_rewind_syscall, regs_set_arg, regs_set_nr,
        };
        use crate::mem_io::{mem_read, mem_write};
        use std::ffi::CString;

        const SYS_FACCESSAT2_NUM: libc::c_long = 439;
        let fake_root = _fake_root;
        let at_fdcwd = libc::AT_FDCWD as i64 as u64;
        match nr as libc::c_long {
            libc::SYS_fork | libc::SYS_vfork => {
                ps.saved_regs = cr;
                ps.pend = Pend::SigsysEnter;
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_clone as u64);
                regs_set_arg(&mut cr, 0, libc::SIGCHLD as u64);
                regs_set_arg(&mut cr, 1, 0);
                regs_set_arg(&mut cr, 2, 0);
                regs_set_arg(&mut cr, 3, 0);
                regs_set_arg(&mut cr, 4, 0);
                let _ = regs_set(ps.pid, &cr);
                return true;
            }
            libc::SYS_getpgrp => {
                ps.saved_regs = cr;
                ps.pend = Pend::SigsysEnter;
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_getpgid as u64);
                regs_set_arg(&mut cr, 0, 0);
                let _ = regs_set(ps.pid, &cr);
                return true;
            }
            libc::SYS_time => {
                let tloc = regs_get_arg(&cr, 0);
                let mut ts = libc::timespec {
                    tv_sec: 0,
                    tv_nsec: 0,
                };
                if unsafe { libc::clock_gettime(libc::CLOCK_REALTIME, &mut ts) } != 0 {
                    regs_set_ret(&mut cr, -crate::mem_io::errno() as i64);
                    let _ = regs_set(ps.pid, &cr);
                    return false;
                }
                let sec = ts.tv_sec;
                if tloc != 0 && mem_write(ps.pid, tloc, &sec.to_ne_bytes()).is_err() {
                    regs_set_ret(&mut cr, -(libc::EFAULT as i64));
                    let _ = regs_set(ps.pid, &cr);
                    return false;
                }
                regs_set_ret(&mut cr, sec);
                let _ = regs_set(ps.pid, &cr);
                return false;
            }
            libc::SYS_select => {
                let nfds = regs_get_arg(&cr, 0);
                let readfds = regs_get_arg(&cr, 1);
                let writefds = regs_get_arg(&cr, 2);
                let exceptfds = regs_get_arg(&cr, 3);
                let tv_ptr = regs_get_arg(&cr, 4);
                let mut ts_ptr = 0u64;
                if tv_ptr != 0 {
                    let mut raw = [0u8; 16];
                    if mem_read(ps.pid, tv_ptr, &mut raw).is_err() {
                        regs_set_ret(&mut cr, -(libc::EFAULT as i64));
                        let _ = regs_set(ps.pid, &cr);
                        return false;
                    }
                    let tv_sec = i64::from_ne_bytes(raw[0..8].try_into().unwrap());
                    let tv_usec = i64::from_ne_bytes(raw[8..16].try_into().unwrap());
                    let Some((sec, nsec)) = timeval_to_timespec(tv_sec, tv_usec) else {
                        regs_set_ret(&mut cr, -(libc::EINVAL as i64));
                        let _ = regs_set(ps.pid, &cr);
                        return false;
                    };
                    let ts = libc::timespec {
                        tv_sec: sec as libc::time_t,
                        tv_nsec: nsec as libc::c_long,
                    };
                    let scratch = regs_get_sp(&cr).wrapping_sub(12288) & !15u64;
                    let bytes = unsafe {
                        std::slice::from_raw_parts(
                            (&ts as *const libc::timespec).cast::<u8>(),
                            std::mem::size_of::<libc::timespec>(),
                        )
                    };
                    if mem_write(ps.pid, scratch, bytes).is_err() {
                        regs_set_ret(&mut cr, -(libc::EFAULT as i64));
                        let _ = regs_set(ps.pid, &cr);
                        return false;
                    }
                    ts_ptr = scratch;
                }
                ps.saved_regs = cr;
                ps.pend = Pend::SigsysEnter;
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_pselect6 as u64);
                regs_set_arg(&mut cr, 0, nfds);
                regs_set_arg(&mut cr, 1, readfds);
                regs_set_arg(&mut cr, 2, writefds);
                regs_set_arg(&mut cr, 3, exceptfds);
                regs_set_arg(&mut cr, 4, ts_ptr);
                regs_set_arg(&mut cr, 5, 0);
                let _ = regs_set(ps.pid, &cr);
                return true;
            }
            libc::SYS_utimes | libc::SYS_utime => {
                let path = ps.orig_arg_or(0, regs_get_arg(&cr, 0));
                let times_ptr = regs_get_arg(&cr, 1);
                ps.clear_pending_rewrite();
                let saved = cr;
                let mut ts_ptr = 0u64;
                if times_ptr != 0 {
                    let times = if nr as libc::c_long == libc::SYS_utimes {
                        let mut raw = [0u8; 32];
                        if mem_read(ps.pid, times_ptr, &mut raw).is_err() {
                            regs_set_ret(&mut cr, -(libc::EFAULT as i64));
                            let _ = regs_set(ps.pid, &cr);
                            return false;
                        }
                        let a_sec = i64::from_ne_bytes(raw[0..8].try_into().unwrap());
                        let a_usec = i64::from_ne_bytes(raw[8..16].try_into().unwrap());
                        let m_sec = i64::from_ne_bytes(raw[16..24].try_into().unwrap());
                        let m_usec = i64::from_ne_bytes(raw[24..32].try_into().unwrap());
                        let (Some((as_, an)), Some((ms, mn))) = (
                            timeval_to_timespec(a_sec, a_usec),
                            timeval_to_timespec(m_sec, m_usec),
                        ) else {
                            regs_set_ret(&mut cr, -(libc::EINVAL as i64));
                            let _ = regs_set(ps.pid, &cr);
                            return false;
                        };
                        [
                            libc::timespec {
                                tv_sec: as_ as libc::time_t,
                                tv_nsec: an as libc::c_long,
                            },
                            libc::timespec {
                                tv_sec: ms as libc::time_t,
                                tv_nsec: mn as libc::c_long,
                            },
                        ]
                    } else {
                        let mut raw = [0u8; 16];
                        if mem_read(ps.pid, times_ptr, &mut raw).is_err() {
                            regs_set_ret(&mut cr, -(libc::EFAULT as i64));
                            let _ = regs_set(ps.pid, &cr);
                            return false;
                        }
                        let actime = i64::from_ne_bytes(raw[0..8].try_into().unwrap());
                        let modtime = i64::from_ne_bytes(raw[8..16].try_into().unwrap());
                        [
                            libc::timespec {
                                tv_sec: actime as libc::time_t,
                                tv_nsec: 0,
                            },
                            libc::timespec {
                                tv_sec: modtime as libc::time_t,
                                tv_nsec: 0,
                            },
                        ]
                    };
                    let scratch = regs_get_sp(&cr).wrapping_sub(12288) & !15u64;
                    let bytes = unsafe {
                        std::slice::from_raw_parts(
                            times.as_ptr().cast::<u8>(),
                            std::mem::size_of::<[libc::timespec; 2]>(),
                        )
                    };
                    if mem_write(ps.pid, scratch, bytes).is_err() {
                        regs_set_ret(&mut cr, -(libc::EFAULT as i64));
                        let _ = regs_set(ps.pid, &cr);
                        return false;
                    }
                    ts_ptr = scratch;
                }
                ps.sigsys_restore_regs = Some(saved);
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_utimensat as u64);
                regs_set_arg(&mut cr, 0, at_fdcwd);
                regs_set_arg(&mut cr, 1, path);
                regs_set_arg(&mut cr, 2, ts_ptr);
                regs_set_arg(&mut cr, 3, 0);
                let _ = regs_set(ps.pid, &cr);
                return false;
            }
            SYS_FACCESSAT2_NUM => {
                if regs_get_arg(&cr, 3) != 0 {
                    regs_set_ret(&mut cr, -(libc::ENOSYS as i64));
                    let _ = regs_set(ps.pid, &cr);
                    return false;
                }
                let dirfd = regs_get_arg(&cr, 0);
                let path = ps.orig_arg_or(1, regs_get_arg(&cr, 1));
                let mode = regs_get_arg(&cr, 2);
                ps.clear_pending_rewrite();
                ps.sigsys_restore_regs = Some(cr);
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_faccessat as u64);
                regs_set_arg(&mut cr, 0, dirfd);
                regs_set_arg(&mut cr, 1, path);
                regs_set_arg(&mut cr, 2, mode);
                regs_set_arg(&mut cr, 3, 0);
                let _ = regs_set(ps.pid, &cr);
                return false;
            }
            libc::SYS_dup2 => {
                let oldfd = regs_get_arg(&cr, 0) as libc::c_int;
                let newfd = regs_get_arg(&cr, 1) as libc::c_int;
                if oldfd == newfd {
                    let ok = CString::new(format!("/proc/{}/fd/{oldfd}", ps.pid))
                        .map(|p| unsafe { libc::access(p.as_ptr(), libc::F_OK) == 0 })
                        .unwrap_or(false);
                    let ret = if ok {
                        oldfd as i64
                    } else {
                        -(libc::EBADF as i64)
                    };
                    regs_set_ret(&mut cr, ret);
                    let _ = regs_set(ps.pid, &cr);
                    return false;
                }
                ps.saved_regs = cr;
                ps.pend = Pend::SigsysEnter;
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_dup3 as u64);
                regs_set_arg(&mut cr, 0, oldfd as i64 as u64);
                regs_set_arg(&mut cr, 1, newfd as i64 as u64);
                regs_set_arg(&mut cr, 2, 0);
                let _ = regs_set(ps.pid, &cr);
                return true;
            }
            libc::SYS_pipe => {
                let fds = regs_get_arg(&cr, 0);
                ps.saved_regs = cr;
                ps.pend = Pend::SigsysEnter;
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_pipe2 as u64);
                regs_set_arg(&mut cr, 0, fds);
                regs_set_arg(&mut cr, 1, 0);
                let _ = regs_set(ps.pid, &cr);
                return true;
            }
            libc::SYS_open => {
                let path = ps.orig_arg_or(0, regs_get_arg(&cr, 0));
                ps.clear_pending_rewrite();
                let flags = regs_get_arg(&cr, 1);
                let mode = regs_get_arg(&cr, 2);
                ps.sigsys_restore_regs = Some(cr);
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_openat as u64);
                regs_set_arg(&mut cr, 0, at_fdcwd);
                regs_set_arg(&mut cr, 1, path);
                regs_set_arg(&mut cr, 2, flags);
                regs_set_arg(&mut cr, 3, mode);
                let _ = regs_set(ps.pid, &cr);
                return false;
            }
            libc::SYS_creat => {
                let path = ps.orig_arg_or(0, regs_get_arg(&cr, 0));
                ps.clear_pending_rewrite();
                let mode = regs_get_arg(&cr, 1);
                ps.sigsys_restore_regs = Some(cr);
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_openat as u64);
                regs_set_arg(&mut cr, 0, at_fdcwd);
                regs_set_arg(&mut cr, 1, path);
                regs_set_arg(
                    &mut cr,
                    2,
                    (libc::O_CREAT | libc::O_WRONLY | libc::O_TRUNC) as u64,
                );
                regs_set_arg(&mut cr, 3, mode);
                let _ = regs_set(ps.pid, &cr);
                return false;
            }
            libc::SYS_stat => {
                let path = ps.orig_arg_or(0, regs_get_arg(&cr, 0));
                ps.clear_pending_rewrite();
                let st = regs_get_arg(&cr, 1);
                ps.sigsys_restore_regs = Some(cr);
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_newfstatat as u64);
                regs_set_arg(&mut cr, 0, at_fdcwd);
                regs_set_arg(&mut cr, 1, path);
                regs_set_arg(&mut cr, 2, st);
                regs_set_arg(&mut cr, 3, 0);
                let _ = regs_set(ps.pid, &cr);
                return false;
            }
            libc::SYS_lstat => {
                let path = ps.orig_arg_or(0, regs_get_arg(&cr, 0));
                ps.clear_pending_rewrite();
                let st = regs_get_arg(&cr, 1);
                ps.sigsys_restore_regs = Some(cr);
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_newfstatat as u64);
                regs_set_arg(&mut cr, 0, at_fdcwd);
                regs_set_arg(&mut cr, 1, path);
                regs_set_arg(&mut cr, 2, st);
                regs_set_arg(&mut cr, 3, libc::AT_SYMLINK_NOFOLLOW as u64);
                let _ = regs_set(ps.pid, &cr);
                return false;
            }
            libc::SYS_access => {
                let path = ps.orig_arg_or(0, regs_get_arg(&cr, 0));
                ps.clear_pending_rewrite();
                let mode = regs_get_arg(&cr, 1);
                ps.sigsys_restore_regs = Some(cr);
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_faccessat as u64);
                regs_set_arg(&mut cr, 0, at_fdcwd);
                regs_set_arg(&mut cr, 1, path);
                regs_set_arg(&mut cr, 2, mode);
                regs_set_arg(&mut cr, 3, 0);
                let _ = regs_set(ps.pid, &cr);
                return false;
            }
            libc::SYS_readlink => {
                let path = ps.orig_arg_or(0, regs_get_arg(&cr, 0));
                ps.clear_pending_rewrite();
                let buf = regs_get_arg(&cr, 1);
                let sz = regs_get_arg(&cr, 2);
                ps.sigsys_restore_regs = Some(cr);
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_readlinkat as u64);
                regs_set_arg(&mut cr, 0, at_fdcwd);
                regs_set_arg(&mut cr, 1, path);
                regs_set_arg(&mut cr, 2, buf);
                regs_set_arg(&mut cr, 3, sz);
                let _ = regs_set(ps.pid, &cr);
                return false;
            }
            libc::SYS_mkdir => {
                let path = ps.orig_arg_or(0, regs_get_arg(&cr, 0));
                ps.clear_pending_rewrite();
                let mode = regs_get_arg(&cr, 1);
                ps.sigsys_restore_regs = Some(cr);
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_mkdirat as u64);
                regs_set_arg(&mut cr, 0, at_fdcwd);
                regs_set_arg(&mut cr, 1, path);
                regs_set_arg(&mut cr, 2, mode);
                let _ = regs_set(ps.pid, &cr);
                return false;
            }
            libc::SYS_rmdir => {
                let path = ps.orig_arg_or(0, regs_get_arg(&cr, 0));
                ps.clear_pending_rewrite();
                ps.sigsys_restore_regs = Some(cr);
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_unlinkat as u64);
                regs_set_arg(&mut cr, 0, at_fdcwd);
                regs_set_arg(&mut cr, 1, path);
                regs_set_arg(&mut cr, 2, libc::AT_REMOVEDIR as u64);
                let _ = regs_set(ps.pid, &cr);
                return false;
            }
            libc::SYS_unlink => {
                let path = ps.orig_arg_or(0, regs_get_arg(&cr, 0));
                ps.clear_pending_rewrite();
                ps.sigsys_restore_regs = Some(cr);
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_unlinkat as u64);
                regs_set_arg(&mut cr, 0, at_fdcwd);
                regs_set_arg(&mut cr, 1, path);
                regs_set_arg(&mut cr, 2, 0);
                let _ = regs_set(ps.pid, &cr);
                return false;
            }
            libc::SYS_rename => {
                let oldp = ps.orig_arg_or(0, regs_get_arg(&cr, 0));
                let newp = ps.orig_arg_or(1, regs_get_arg(&cr, 1));
                ps.clear_pending_rewrite();
                ps.sigsys_restore_regs = Some(cr);
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_renameat as u64);
                regs_set_arg(&mut cr, 0, at_fdcwd);
                regs_set_arg(&mut cr, 1, oldp);
                regs_set_arg(&mut cr, 2, at_fdcwd);
                regs_set_arg(&mut cr, 3, newp);
                let _ = regs_set(ps.pid, &cr);
                return false;
            }
            libc::SYS_symlink => {
                let target = regs_get_arg(&cr, 0);
                let linkp = ps.orig_arg_or(1, regs_get_arg(&cr, 1));
                ps.clear_pending_rewrite();
                ps.sigsys_restore_regs = Some(cr);
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_symlinkat as u64);
                regs_set_arg(&mut cr, 0, target);
                regs_set_arg(&mut cr, 1, at_fdcwd);
                regs_set_arg(&mut cr, 2, linkp);
                let _ = regs_set(ps.pid, &cr);
                return false;
            }
            libc::SYS_link => {
                let oldp = ps.orig_arg_or(0, regs_get_arg(&cr, 0));
                let newp = ps.orig_arg_or(1, regs_get_arg(&cr, 1));
                ps.clear_pending_rewrite();
                ps.sigsys_restore_regs = Some(cr);
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_linkat as u64);
                regs_set_arg(&mut cr, 0, at_fdcwd);
                regs_set_arg(&mut cr, 1, oldp);
                regs_set_arg(&mut cr, 2, at_fdcwd);
                regs_set_arg(&mut cr, 3, newp);
                regs_set_arg(&mut cr, 4, 0);
                let _ = regs_set(ps.pid, &cr);
                return false;
            }
            libc::SYS_chmod => {
                let path = ps.orig_arg_or(0, regs_get_arg(&cr, 0));
                ps.clear_pending_rewrite();
                let mode = regs_get_arg(&cr, 1);
                ps.sigsys_restore_regs = Some(cr);
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_fchmodat as u64);
                regs_set_arg(&mut cr, 0, at_fdcwd);
                regs_set_arg(&mut cr, 1, path);
                regs_set_arg(&mut cr, 2, mode);
                regs_set_arg(&mut cr, 3, 0);
                let _ = regs_set(ps.pid, &cr);
                return false;
            }
            libc::SYS_chown | libc::SYS_lchown => {
                if fake_root {
                    ps.clear_pending_rewrite();
                    regs_set_ret(&mut cr, 0);
                    let _ = regs_set(ps.pid, &cr);
                    return false;
                }
                let path = ps.orig_arg_or(0, regs_get_arg(&cr, 0));
                ps.clear_pending_rewrite();
                let owner = regs_get_arg(&cr, 1);
                let group = regs_get_arg(&cr, 2);
                let flags = if nr as libc::c_long == libc::SYS_lchown {
                    libc::AT_SYMLINK_NOFOLLOW as u64
                } else {
                    0
                };
                ps.sigsys_restore_regs = Some(cr);
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_fchownat as u64);
                regs_set_arg(&mut cr, 0, at_fdcwd);
                regs_set_arg(&mut cr, 1, path);
                regs_set_arg(&mut cr, 2, owner);
                regs_set_arg(&mut cr, 3, group);
                regs_set_arg(&mut cr, 4, flags);
                let _ = regs_set(ps.pid, &cr);
                return false;
            }
            libc::SYS_epoll_wait => {
                let epfd = regs_get_arg(&cr, 0);
                let events = regs_get_arg(&cr, 1);
                let maxevents = regs_get_arg(&cr, 2);
                let timeout = regs_get_arg(&cr, 3);
                ps.saved_regs = cr;
                ps.pend = Pend::SigsysEnter;
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_epoll_pwait as u64);
                regs_set_arg(&mut cr, 0, epfd);
                regs_set_arg(&mut cr, 1, events);
                regs_set_arg(&mut cr, 2, maxevents);
                regs_set_arg(&mut cr, 3, timeout);
                regs_set_arg(&mut cr, 4, 0);
                regs_set_arg(&mut cr, 5, 8);
                let _ = regs_set(ps.pid, &cr);
                return true;
            }
            libc::SYS_epoll_create => {
                ps.saved_regs = cr;
                ps.pend = Pend::SigsysEnter;
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_epoll_create1 as u64);
                regs_set_arg(&mut cr, 0, 0);
                let _ = regs_set(ps.pid, &cr);
                return true;
            }
            libc::SYS_poll => {
                let fds = regs_get_arg(&cr, 0);
                let nfds = regs_get_arg(&cr, 1);
                let timeout_ms = regs_get_arg(&cr, 2) as libc::c_int;
                let mut tmo_ptr = 0u64;
                if timeout_ms >= 0 {
                    let ts = libc::timespec {
                        tv_sec: (timeout_ms / 1000) as libc::time_t,
                        tv_nsec: ((timeout_ms % 1000) as libc::c_long) * 1_000_000,
                    };
                    let scratch = regs_get_sp(&cr).wrapping_sub(12288) & !15u64;
                    let bytes = unsafe {
                        std::slice::from_raw_parts(
                            (&ts as *const libc::timespec).cast::<u8>(),
                            std::mem::size_of::<libc::timespec>(),
                        )
                    };
                    if mem_write(ps.pid, scratch, bytes).is_ok() {
                        tmo_ptr = scratch;
                    }
                }
                ps.saved_regs = cr;
                ps.pend = Pend::SigsysEnter;
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_ppoll as u64);
                regs_set_arg(&mut cr, 0, fds);
                regs_set_arg(&mut cr, 1, nfds);
                regs_set_arg(&mut cr, 2, tmo_ptr);
                regs_set_arg(&mut cr, 3, 0);
                regs_set_arg(&mut cr, 4, 8);
                let _ = regs_set(ps.pid, &cr);
                return true;
            }
            libc::SYS_accept => {
                let fd = regs_get_arg(&cr, 0);
                let addr = regs_get_arg(&cr, 1);
                let addrlen = regs_get_arg(&cr, 2);
                ps.saved_regs = cr;
                ps.pend = Pend::SigsysEnter;
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_accept4 as u64);
                regs_set_arg(&mut cr, 0, fd);
                regs_set_arg(&mut cr, 1, addr);
                regs_set_arg(&mut cr, 2, addrlen);
                regs_set_arg(&mut cr, 3, 0);
                let _ = regs_set(ps.pid, &cr);
                return true;
            }
            libc::SYS_eventfd => {
                let initval = regs_get_arg(&cr, 0);
                ps.saved_regs = cr;
                ps.pend = Pend::SigsysEnter;
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_eventfd2 as u64);
                regs_set_arg(&mut cr, 0, initval);
                regs_set_arg(&mut cr, 1, 0);
                let _ = regs_set(ps.pid, &cr);
                return true;
            }
            libc::SYS_signalfd => {
                let fd = regs_get_arg(&cr, 0);
                let mask = regs_get_arg(&cr, 1);
                let sizemask = regs_get_arg(&cr, 2);
                ps.saved_regs = cr;
                ps.pend = Pend::SigsysEnter;
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_signalfd4 as u64);
                regs_set_arg(&mut cr, 0, fd);
                regs_set_arg(&mut cr, 1, mask);
                regs_set_arg(&mut cr, 2, sizemask);
                regs_set_arg(&mut cr, 3, 0);
                let _ = regs_set(ps.pid, &cr);
                return true;
            }
            libc::SYS_inotify_init => {
                ps.saved_regs = cr;
                ps.pend = Pend::SigsysEnter;
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_inotify_init1 as u64);
                regs_set_arg(&mut cr, 0, 0);
                let _ = regs_set(ps.pid, &cr);
                return true;
            }
            _ => {}
        }
    }

    let benign_probe = matches!(nr, 334 | 435 | 436 | 439);
    if verbose {
        eprintln!("caracal-tracebox: sigsys nr={nr} -> ENOSYS");
    } else if !benign_probe && ps.unhandled_sigsys_logs < 8 {
        ps.unhandled_sigsys_logs += 1;
        eprintln!(
            "caracal-tracebox: unhandled sigsys pid={} nr={nr} -> ENOSYS",
            ps.pid
        );
    }
    regs_set_ret(&mut cr, -(libc::ENOSYS as i64));
    let _ = regs_set(ps.pid, &cr);
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orig_arg_or_and_clear_pending_rewrite() {
        let mut ps = ProcState::new(42, b"/usr/bin/app".to_vec());
        ps.pend = Pend::StatFixup;
        ps.restore_arg0_idx = Some(0);
        ps.restore_arg0_val = 0x1000;
        ps.restore_arg1_idx = Some(1);
        ps.restore_arg1_val = 0x2000;
        ps.stat_buf_addr = 0x3000;
        ps.stat_nlink = Some(2);
        ps.stat_owner = Some((1000, 1000));
        ps.link_old_host = b"/old".to_vec();
        ps.link_new_host = b"/new".to_vec();
        ps.link_follow = true;

        assert_eq!(ps.orig_arg_or(0, 0x9999), 0x1000);
        assert_eq!(ps.orig_arg_or(1, 0x8888), 0x2000);
        assert_eq!(ps.orig_arg_or(2, 0x7777), 0x7777);

        // Zero saved value must fall back to current register value.
        ps.restore_arg0_val = 0;
        assert_eq!(ps.orig_arg_or(0, 0x9999), 0x9999);

        ps.clear_pending_rewrite();
        assert!(ps.pend == Pend::None);
        assert_eq!(ps.restore_arg0_idx, None);
        assert_eq!(ps.restore_arg0_val, 0);
        assert_eq!(ps.restore_arg1_idx, None);
        assert_eq!(ps.restore_arg1_val, 0);
        assert_eq!(ps.stat_buf_addr, 0);
        assert_eq!(ps.stat_nlink, None);
        assert_eq!(ps.stat_owner, None);
        assert!(ps.link_old_host.is_empty());
        assert!(ps.link_new_host.is_empty());
        assert!(!ps.link_follow);
        assert!(ps.sigsys_restore_regs.is_none());
    }

    #[test]
    fn timeval_to_timespec_validates_usec() {
        assert_eq!(timeval_to_timespec(10, 0), Some((10, 0)));
        assert_eq!(timeval_to_timespec(10, 999_999), Some((10, 999_999_000)));
        assert_eq!(timeval_to_timespec(10, -1), None);
        assert_eq!(timeval_to_timespec(10, 1_000_000), None);
    }
}
