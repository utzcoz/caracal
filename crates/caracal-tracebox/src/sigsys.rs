use crate::arch::{regs_get, regs_get_arg, regs_get_nr, regs_set, regs_set_ret, CaracalRegs};
use crate::mem_io::mem_read;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    ChdirInvalidate,
    V4l2Open,
    ShmatOpenSeccomp,
    ShmatOpenExit,
    ShmatMmapEnter,
    ShmatMmapExit,
    ShmatCloseEnter,
    ShmatCloseExit,
    ShmdtEnter,
    ShmdtExit,
    SemWaitEnter,
    SemWaitExit,
    RecvmsgCred,
}

impl Pend {
    pub fn is_injected_syscall(self) -> bool {
        matches!(
            self,
            Self::MmapMprotectEnter
                | Self::MmapMprotectExit
                | Self::MprotectAnonFinalEnter
                | Self::MprotectAnonFinalExit
                | Self::SigsysEnter
                | Self::SigsysExit
                | Self::ShmatOpenSeccomp
                | Self::ShmatOpenExit
                | Self::ShmatMmapEnter
                | Self::ShmatMmapExit
                | Self::ShmatCloseEnter
                | Self::ShmatCloseExit
                | Self::ShmdtEnter
                | Self::ShmdtExit
        )
    }
}

pub struct ProcState {
    pub pid: libc::pid_t,
    pub tgid: libc::pid_t,
    pub guest_exe: Vec<u8>,
    pub pending_guest_exe: Option<Vec<u8>>,
    pub in_exec_redirect: bool,
    pub known_from_fork: bool,
    pub deferred_signals: Vec<libc::c_int>,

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
    pub stat_assume_host_owner: bool,

    // For virtualizing getsockopt(SOL_SOCKET, SO_PEERCRED).
    pub peercred_buf_addr: u64,
    pub peercred_len_addr: u64,

    // For aliasing AF_UNIX bind paths that exceed sockaddr_un.sun_path.
    pub bind_alias_link_host: Vec<u8>,
    pub bind_alias_target_guest: Vec<u8>,
    pub bind_alias_sock_host: Vec<u8>,

    // Pending virtual /dev/video0 FIFO open awaiting syscall exit.
    pub v4l2_pending_open: Option<crate::v4l2::PendingV4l2Open>,

    // SysV IPC emulation state (`shmat`, `shmdt`, blocking `semop`/`semtimedop`).
    pub shmat_shmid: i32,
    pub shmat_size: usize,
    pub shmat_prot: i32,
    pub shmat_flags: i32,
    pub shmat_shmaddr: u64,
    pub shmat_fd: libc::c_int,
    pub shmat_mapped_addr: u64,
    pub shmdt_addr: u64,
    pub sem_wait: Option<crate::sysv_ipc::SemWaitState>,

    // For virtualizing SCM_CREDENTIALS inside recvmsg().
    pub recvmsg_hdr_addr: u64,

    // Reusable scratch buffers for hot-path syscall path translation.
    pub guest_path_buf: Vec<u8>,
    pub host_path_buf: Vec<u8>,
    pub resolved_guest_buf: Vec<u8>,
}

impl ProcState {
    pub fn new(pid: libc::pid_t, guest_exe: Vec<u8>) -> Self {
        Self::new_inner(pid, guest_exe, true)
    }

    pub fn new_early_with_exe(pid: libc::pid_t, guest_exe: Vec<u8>) -> Self {
        Self::new_inner(pid, guest_exe, false)
    }

    #[cfg(test)]
    pub fn new_early(pid: libc::pid_t) -> Self {
        Self::new_early_with_exe(pid, Vec::new())
    }

    fn new_inner(pid: libc::pid_t, guest_exe: Vec<u8>, known_from_fork: bool) -> Self {
        Self {
            pid,
            tgid: pid,
            guest_exe,
            pending_guest_exe: None,
            in_exec_redirect: false,
            known_from_fork,
            deferred_signals: Vec::new(),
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
            stat_assume_host_owner: false,
            peercred_buf_addr: 0,
            peercred_len_addr: 0,
            bind_alias_link_host: Vec::new(),
            bind_alias_target_guest: Vec::new(),
            bind_alias_sock_host: Vec::new(),
            v4l2_pending_open: None,
            shmat_shmid: 0,
            shmat_size: 0,
            shmat_prot: 0,
            shmat_flags: 0,
            shmat_shmaddr: 0,
            shmat_fd: -1,
            shmat_mapped_addr: 0,
            shmdt_addr: 0,
            sem_wait: None,
            recvmsg_hdr_addr: 0,
            guest_path_buf: Vec::with_capacity(256),
            host_path_buf: Vec::with_capacity(256),
            resolved_guest_buf: Vec::with_capacity(256),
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
        self.stat_assume_host_owner = false;
        self.link_old_host.clear();
        self.link_new_host.clear();
        self.link_follow = false;
        self.v4l2_pending_open = None;
        self.sem_wait = None;
        self.recvmsg_hdr_addr = 0;
        self.sigsys_restore_regs = None;
    }
}

impl Drop for ProcState {
    fn drop(&mut self) {
        self.v4l2_pending_open = None;
        self.close_mmap_fd();
    }
}

pub(crate) fn is_zero_capset_bytes(version: u32, pid: i32, current_pid: i32, data: &[u8]) -> bool {
    if pid != 0 && pid != current_pid {
        return false;
    }
    let expected = match version {
        0x1998_0330 => 12,
        0x2007_1026 | 0x2008_0522 => 24,
        _ => return false,
    };
    data.len() == expected && data.iter().all(|&b| b == 0)
}

pub(crate) fn is_zero_capset(pid: libc::pid_t, hdr_ptr: u64, data_ptr: u64) -> bool {
    if hdr_ptr == 0 || data_ptr == 0 {
        return false;
    }
    let mut hdr = [0u8; 8];
    if mem_read(pid, hdr_ptr, &mut hdr).is_err() {
        return false;
    }
    let version = u32::from_ne_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
    let target_pid = i32::from_ne_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
    let expected = match version {
        0x1998_0330 => 12,
        0x2007_1026 | 0x2008_0522 => 24,
        _ => return false,
    };
    let mut data = [0u8; 24];
    if mem_read(pid, data_ptr, &mut data[..expected]).is_err() {
        return false;
    }
    is_zero_capset_bytes(version, target_pid, pid, &data[..expected])
}

pub(crate) fn emulate_cred_set_syscall(
    fake_root: bool,
    own_uid: u32,
    own_gid: u32,
    pid: libc::pid_t,
    nr: libc::c_long,
    cr: &CaracalRegs,
) -> Option<i64> {
    let id_ok = |val: u64, own: u32| {
        let v = val as u32;
        v == own || v == u32::MAX
    };
    let ret = match nr {
        libc::SYS_capget => 0,
        libc::SYS_capset => {
            if fake_root || is_zero_capset(pid, regs_get_arg(cr, 0), regs_get_arg(cr, 1)) {
                0
            } else {
                -(libc::EPERM as i64)
            }
        }
        libc::SYS_setgroups => {
            if fake_root {
                0
            } else {
                -(libc::EPERM as i64)
            }
        }
        libc::SYS_setuid | libc::SYS_setfsuid => {
            if fake_root || (regs_get_arg(cr, 0) as u32) == own_uid {
                0
            } else {
                -(libc::EPERM as i64)
            }
        }
        libc::SYS_setgid | libc::SYS_setfsgid => {
            if fake_root || (regs_get_arg(cr, 0) as u32) == own_gid {
                0
            } else {
                -(libc::EPERM as i64)
            }
        }
        libc::SYS_setreuid => {
            if fake_root
                || (id_ok(regs_get_arg(cr, 0), own_uid) && id_ok(regs_get_arg(cr, 1), own_uid))
            {
                0
            } else {
                -(libc::EPERM as i64)
            }
        }
        libc::SYS_setregid => {
            if fake_root
                || (id_ok(regs_get_arg(cr, 0), own_gid) && id_ok(regs_get_arg(cr, 1), own_gid))
            {
                0
            } else {
                -(libc::EPERM as i64)
            }
        }
        libc::SYS_setresuid => {
            if fake_root
                || (id_ok(regs_get_arg(cr, 0), own_uid)
                    && id_ok(regs_get_arg(cr, 1), own_uid)
                    && id_ok(regs_get_arg(cr, 2), own_uid))
            {
                0
            } else {
                -(libc::EPERM as i64)
            }
        }
        libc::SYS_setresgid => {
            if fake_root
                || (id_ok(regs_get_arg(cr, 0), own_gid)
                    && id_ok(regs_get_arg(cr, 1), own_gid)
                    && id_ok(regs_get_arg(cr, 2), own_gid))
            {
                0
            } else {
                -(libc::EPERM as i64)
            }
        }
        _ => return None,
    };
    Some(ret)
}

#[cfg(any(target_arch = "x86_64", test))]
fn timeval_to_timespec(tv_sec: i64, tv_usec: i64) -> Option<(i64, i64)> {
    if !(0..1_000_000).contains(&tv_usec) {
        return None;
    }
    Some((tv_sec, tv_usec * 1_000))
}

pub(crate) fn is_benign_sigsys_probe(nr: u64) -> bool {
    #[cfg(target_arch = "x86_64")]
    let (rseq_nr, pkey_mprotect_nr, pkey_alloc_nr, pkey_free_nr, userfaultfd_nr, x86_legacy_hit) = (
        334u64,
        329u64,
        330u64,
        331u64,
        323u64,
        nr == libc::SYS_uselib as u64
            || nr == libc::SYS_ioperm as u64
            || nr == libc::SYS_iopl as u64,
    );
    #[cfg(target_arch = "aarch64")]
    let (rseq_nr, pkey_mprotect_nr, pkey_alloc_nr, pkey_free_nr, userfaultfd_nr, x86_legacy_hit) =
        (293u64, 288u64, 289u64, 290u64, 282u64, false);

    matches!(
        nr,
        425 | 426 | 427 | 435 | 436 | 437 | 439 | 444 | 445 | 446 | 447 | 452 | 457 | 458 | 462
    ) || x86_legacy_hit
        || nr == pkey_mprotect_nr
        || nr == pkey_alloc_nr
        || nr == pkey_free_nr
        || nr == userfaultfd_nr
        || nr == libc::SYS_set_robust_list as u64
        || nr == rseq_nr
        || nr == libc::SYS_shmget as u64
        || nr == libc::SYS_shmat as u64
        || nr == libc::SYS_shmctl as u64
        || nr == libc::SYS_shmdt as u64
}

#[cfg(target_arch = "x86_64")]
fn read_timeval_pair_to_timespec(
    pid: libc::pid_t,
    times_ptr: u64,
) -> Result<[libc::timespec; 2], i64> {
    let mut raw = [0u8; 32];
    if mem_read(pid, times_ptr, &mut raw).is_err() {
        return Err(-(libc::EFAULT as i64));
    }
    let a_sec = i64::from_ne_bytes(raw[0..8].try_into().unwrap());
    let a_usec = i64::from_ne_bytes(raw[8..16].try_into().unwrap());
    let m_sec = i64::from_ne_bytes(raw[16..24].try_into().unwrap());
    let m_usec = i64::from_ne_bytes(raw[24..32].try_into().unwrap());
    let (Some((as_, an)), Some((ms, mn))) = (
        timeval_to_timespec(a_sec, a_usec),
        timeval_to_timespec(m_sec, m_usec),
    ) else {
        return Err(-(libc::EINVAL as i64));
    };
    Ok([
        libc::timespec {
            tv_sec: as_ as libc::time_t,
            tv_nsec: an as libc::c_long,
        },
        libc::timespec {
            tv_sec: ms as libc::time_t,
            tv_nsec: mn as libc::c_long,
        },
    ])
}

/// Rewrite legacy syscalls blocked by Android's Zygote SECCOMP_RET_TRAP filter
/// into modern *at / dup3 / pipe2 / epoll_pwait / ppoll / etc. equivalents.
/// Returns: `true` to resume with `PTRACE_SYSCALL`, `false` for `PTRACE_CONT`.
#[allow(clippy::too_many_arguments)]
pub fn handle_sigsys(
    ps: &mut ProcState,
    cred_enabled: bool,
    fake_root: bool,
    own_uid: u32,
    own_gid: u32,
    verbose: bool,
    on_sysv: &mut dyn FnMut(&mut ProcState, &mut CaracalRegs, libc::c_long) -> bool,
) -> bool {
    let mut cr = CaracalRegs::default();
    if regs_get(ps.pid, &mut cr).is_err() {
        return false;
    }
    let nr = regs_get_nr(&cr);

    if crate::sysv_ipc::SysvIpcManager::is_sysv_syscall(nr as libc::c_long) {
        return on_sysv(ps, &mut cr, nr as libc::c_long);
    }

    if cred_enabled {
        if let Some(ret) =
            emulate_cred_set_syscall(fake_root, own_uid, own_gid, ps.pid, nr as libc::c_long, &cr)
        {
            regs_set_ret(&mut cr, ret);
            let _ = regs_set(ps.pid, &cr);
            return false;
        }
    }

    const SYS_CLONE3_NUM: u64 = 435;
    const SYS_CLOSE_RANGE_NUM: u64 = 436;
    const SYS_OPENAT2_NUM: u64 = 437;
    if matches!(nr, SYS_CLONE3_NUM | SYS_CLOSE_RANGE_NUM | SYS_OPENAT2_NUM) {
        regs_set_ret(&mut cr, -(libc::ENOSYS as i64));
        let _ = regs_set(ps.pid, &cr);
        return false;
    }

    #[cfg(target_arch = "aarch64")]
    {
        use crate::arch::{regs_rewind_syscall, regs_set_arg, regs_set_nr};

        const SYS_FACCESSAT2_NUM: u64 = 439;
        const SYS_FCHMODAT2_NUM: u64 = 452;
        const SYS_RENAMEAT2_NUM: u64 = 276;
        match nr {
            SYS_FACCESSAT2_NUM | SYS_FCHMODAT2_NUM => {
                if regs_get_arg(&cr, 3) != 0 {
                    regs_set_ret(&mut cr, -(libc::ENOSYS as i64));
                    let _ = regs_set(ps.pid, &cr);
                    return false;
                }
                let dirfd = regs_get_arg(&cr, 0);
                let path = ps.orig_arg_or(1, regs_get_arg(&cr, 1));
                let mode = regs_get_arg(&cr, 2);
                let target_nr = if nr == SYS_FACCESSAT2_NUM {
                    libc::SYS_faccessat as u64
                } else {
                    libc::SYS_fchmodat as u64
                };
                ps.clear_pending_rewrite();
                ps.sigsys_restore_regs = Some(cr);
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, target_nr);
                regs_set_arg(&mut cr, 0, dirfd);
                regs_set_arg(&mut cr, 1, path);
                regs_set_arg(&mut cr, 2, mode);
                regs_set_arg(&mut cr, 3, 0);
                let _ = regs_set(ps.pid, &cr);
                return false;
            }
            nr if nr == libc::SYS_accept as u64 => {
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
            nr if nr == libc::SYS_renameat as u64 => {
                let olddirfd = regs_get_arg(&cr, 0);
                let oldpath = ps.orig_arg_or(1, regs_get_arg(&cr, 1));
                let newdirfd = regs_get_arg(&cr, 2);
                let newpath = ps.orig_arg_or(3, regs_get_arg(&cr, 3));
                ps.clear_pending_rewrite();
                ps.sigsys_restore_regs = Some(cr);
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, SYS_RENAMEAT2_NUM);
                regs_set_arg(&mut cr, 0, olddirfd);
                regs_set_arg(&mut cr, 1, oldpath);
                regs_set_arg(&mut cr, 2, newdirfd);
                regs_set_arg(&mut cr, 3, newpath);
                regs_set_arg(&mut cr, 4, 0);
                let _ = regs_set(ps.pid, &cr);
                return false;
            }
            _ => {}
        }
    }

    #[cfg(target_arch = "x86_64")]
    {
        use crate::arch::{regs_get_sp, regs_rewind_syscall, regs_set_arg, regs_set_nr};
        use crate::mem_io::mem_write;
        use std::ffi::CString;

        const SYS_FACCESSAT2_NUM: libc::c_long = 439;
        const SYS_FCHMODAT2_NUM: libc::c_long = 452;
        const SYS_RENAMEAT2_NUM: libc::c_long = 316;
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
            SYS_FCHMODAT2_NUM => {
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
                regs_set_nr(&mut cr, libc::SYS_fchmodat as u64);
                regs_set_arg(&mut cr, 0, dirfd);
                regs_set_arg(&mut cr, 1, path);
                regs_set_arg(&mut cr, 2, mode);
                regs_set_arg(&mut cr, 3, 0);
                let _ = regs_set(ps.pid, &cr);
                return false;
            }
            libc::SYS_alarm => {
                let secs = regs_get_arg(&cr, 0) as u32 as i64;
                let itimer: [i64; 4] = [0, 0, secs, 0];
                let bytes = unsafe {
                    std::slice::from_raw_parts(
                        itimer.as_ptr().cast::<u8>(),
                        std::mem::size_of::<[i64; 4]>(),
                    )
                };
                let scratch = regs_get_sp(&cr).wrapping_sub(12288) & !15u64;
                if mem_write(ps.pid, scratch, bytes).is_err() {
                    regs_set_ret(&mut cr, -(libc::EFAULT as i64));
                    let _ = regs_set(ps.pid, &cr);
                    return false;
                }
                ps.saved_regs = cr;
                ps.pend = Pend::SigsysEnter;
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_setitimer as u64);
                const ITIMER_REAL: u64 = 0;
                regs_set_arg(&mut cr, 0, ITIMER_REAL);
                regs_set_arg(&mut cr, 1, scratch);
                regs_set_arg(&mut cr, 2, 0);
                let _ = regs_set(ps.pid, &cr);
                return true;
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
            libc::SYS_pause => {
                ps.saved_regs = cr;
                ps.pend = Pend::SigsysEnter;
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_ppoll as u64);
                regs_set_arg(&mut cr, 0, 0);
                regs_set_arg(&mut cr, 1, 0);
                regs_set_arg(&mut cr, 2, 0);
                regs_set_arg(&mut cr, 3, 0);
                regs_set_arg(&mut cr, 4, 8);
                let _ = regs_set(ps.pid, &cr);
                return true;
            }
            libc::SYS_futimesat => {
                let dirfd = regs_get_arg(&cr, 0);
                let path = ps.orig_arg_or(1, regs_get_arg(&cr, 1));
                let times_ptr = regs_get_arg(&cr, 2);
                ps.clear_pending_rewrite();
                let saved = cr;
                let mut ts_ptr = 0u64;
                if times_ptr != 0 {
                    let times = match read_timeval_pair_to_timespec(ps.pid, times_ptr) {
                        Ok(t) => t,
                        Err(e) => {
                            regs_set_ret(&mut cr, e);
                            let _ = regs_set(ps.pid, &cr);
                            return false;
                        }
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
                regs_set_arg(&mut cr, 0, dirfd);
                regs_set_arg(&mut cr, 1, path);
                regs_set_arg(&mut cr, 2, ts_ptr);
                regs_set_arg(&mut cr, 3, 0);
                let _ = regs_set(ps.pid, &cr);
                return false;
            }
            SYS_RENAMEAT2_NUM => {
                if regs_get_arg(&cr, 4) != 0 {
                    regs_set_ret(&mut cr, -(libc::ENOSYS as i64));
                    let _ = regs_set(ps.pid, &cr);
                    return false;
                }
                let olddirfd = regs_get_arg(&cr, 0);
                let oldpath = ps.orig_arg_or(1, regs_get_arg(&cr, 1));
                let newdirfd = regs_get_arg(&cr, 2);
                let newpath = ps.orig_arg_or(3, regs_get_arg(&cr, 3));
                ps.clear_pending_rewrite();
                ps.sigsys_restore_regs = Some(cr);
                regs_rewind_syscall(&mut cr);
                regs_set_nr(&mut cr, libc::SYS_renameat as u64);
                regs_set_arg(&mut cr, 0, olddirfd);
                regs_set_arg(&mut cr, 1, oldpath);
                regs_set_arg(&mut cr, 2, newdirfd);
                regs_set_arg(&mut cr, 3, newpath);
                let _ = regs_set(ps.pid, &cr);
                return false;
            }
            _ => {}
        }
    }

    let benign_probe = is_benign_sigsys_probe(nr);
    if verbose {
        safe_eprintln!("caracal-tracebox: sigsys nr={nr} -> ENOSYS");
    } else if !benign_probe && ps.unhandled_sigsys_logs < 8 {
        ps.unhandled_sigsys_logs += 1;
        safe_eprintln!(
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

    #[test]
    fn benign_sigsys_probes_cover_modern_feature_checks() {
        for nr in [
            425, 426, 427, 435, 436, 437, 439, 444, 445, 446, 447, 452, 457, 458, 462,
        ] {
            assert!(is_benign_sigsys_probe(nr), "expected benign nr={nr}");
        }
        #[cfg(target_arch = "x86_64")]
        for nr in [
            323,
            329,
            330,
            331,
            334,
            libc::SYS_uselib as u64,
            libc::SYS_ioperm as u64,
            libc::SYS_iopl as u64,
        ] {
            assert!(is_benign_sigsys_probe(nr), "expected benign nr={nr}");
        }
        #[cfg(target_arch = "aarch64")]
        for nr in [282, 288, 289, 290, 293] {
            assert!(is_benign_sigsys_probe(nr), "expected benign nr={nr}");
        }
        assert!(!is_benign_sigsys_probe(libc::SYS_read as u64));
        assert!(!is_benign_sigsys_probe(libc::SYS_write as u64));
    }

    #[test]
    fn emulate_cred_set_syscall_matches_user_and_fake_root() {
        use crate::arch::regs_set_arg;

        let mut cr = CaracalRegs::default();
        regs_set_arg(&mut cr, 0, 1000);
        assert_eq!(
            emulate_cred_set_syscall(false, 1000, 1000, 42, libc::SYS_setgid, &cr),
            Some(0)
        );
        assert_eq!(
            emulate_cred_set_syscall(false, 1000, 1000, 42, libc::SYS_setuid, &cr),
            Some(0)
        );
        regs_set_arg(&mut cr, 0, 0);
        assert_eq!(
            emulate_cred_set_syscall(false, 1000, 1000, 42, libc::SYS_setgid, &cr),
            Some(-(libc::EPERM as i64))
        );
        assert_eq!(
            emulate_cred_set_syscall(true, 0, 0, 42, libc::SYS_setgid, &cr),
            Some(0)
        );
        assert_eq!(
            emulate_cred_set_syscall(false, 1000, 1000, 42, libc::SYS_setgroups, &cr),
            Some(-(libc::EPERM as i64))
        );
        assert_eq!(
            emulate_cred_set_syscall(true, 0, 0, 42, libc::SYS_setgroups, &cr),
            Some(0)
        );
        assert_eq!(
            emulate_cred_set_syscall(false, 1000, 1000, 42, libc::SYS_capget, &cr),
            Some(0)
        );
        regs_set_arg(&mut cr, 0, 1000);
        regs_set_arg(&mut cr, 1, u32::MAX as u64);
        regs_set_arg(&mut cr, 2, 1000);
        assert_eq!(
            emulate_cred_set_syscall(false, 1000, 1000, 42, libc::SYS_setresgid, &cr),
            Some(0)
        );
        assert_eq!(
            emulate_cred_set_syscall(false, 1000, 1000, 42, libc::SYS_openat, &cr),
            None
        );

        let zeros24 = [0u8; 24];
        let mut nonzero24 = [0u8; 24];
        nonzero24[4] = 1;
        assert!(is_zero_capset_bytes(0x1998_0330, 0, 42, &zeros24[..12]));
        assert!(is_zero_capset_bytes(0x2007_1026, 42, 42, &zeros24));
        assert!(is_zero_capset_bytes(0x2008_0522, 0, 42, &zeros24));
        assert!(!is_zero_capset_bytes(0x2008_0522, 99, 42, &zeros24));
        assert!(!is_zero_capset_bytes(0x2008_0522, 0, 42, &nonzero24));
        assert!(!is_zero_capset_bytes(0x2008_0522, 0, 42, &zeros24[..12]));
        assert!(!is_zero_capset_bytes(0x1234_5678, 0, 42, &zeros24));
    }
}
