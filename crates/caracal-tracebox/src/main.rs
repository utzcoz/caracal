macro_rules! safe_eprintln {
    ($($arg:tt)*) => {{
        let mut __err = ::std::io::stderr().lock();
        let _ = ::std::io::Write::write_fmt(&mut __err, ::std::format_args!($($arg)*));
        let _ = ::std::io::Write::write_all(&mut __err, b"\n");
    }};
}

macro_rules! safe_eprint {
    ($($arg:tt)*) => {{
        let mut __err = ::std::io::stderr().lock();
        let _ = ::std::io::Write::write_fmt(&mut __err, ::std::format_args!($($arg)*));
    }};
}

mod arch;
mod landlock;
mod late_binds;
mod mem_io;
mod path_translate;
mod seccomp;
mod sigsys;
mod sysv_ipc;
mod v4l2;

use arch::{
    regs_get, regs_get_arg, regs_get_nr, regs_get_ret, regs_get_sp, regs_rewind_syscall, regs_set,
    regs_set_arg, regs_set_nr, regs_set_ret, regs_skip_syscall, CaracalRegs,
};
use mem_io::{
    mem_read, mem_read_cstr, mem_read_cstr_into, mem_write, mem_write_cstr, used_ptrace_fallback,
};
use path_translate::{PathCtx, MAX_BINDS, PATH_MAX};
use sigsys::{handle_sigsys, Pend, ProcState};

use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::mem::{offset_of, size_of};
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

const MAX_SHEBANG_DEPTH: usize = 4;
const MAX_EXEC_ARGS: usize = 4096;
const MAX_EXEC_SCRATCH: usize = 262_144;

const ELFMAG: [u8; 4] = [0x7f, b'E', b'L', b'F'];
const ELFCLASS64: u8 = 2;
const PT_INTERP: u32 = 3;

const SYS_OPENAT2: libc::c_long = 437;
const SYS_FACCESSAT2: libc::c_long = 439;
const SYS_FCHMODAT2: libc::c_long = 452;
#[cfg(target_arch = "x86_64")]
const SYS_RENAMEAT2: libc::c_long = 316;
#[cfg(target_arch = "aarch64")]
const SYS_RENAMEAT2: libc::c_long = 276;
#[cfg(target_arch = "x86_64")]
const SYS_STATX: libc::c_long = 332;
#[cfg(target_arch = "aarch64")]
const SYS_STATX: libc::c_long = 291;

const PTRACE_O_TRACESYSGOOD: libc::c_ulong = 1;
const PTRACE_O_TRACEFORK: libc::c_ulong = 1 << 1;
const PTRACE_O_TRACEVFORK: libc::c_ulong = 1 << 2;
const PTRACE_O_TRACECLONE: libc::c_ulong = 1 << 3;
const PTRACE_O_TRACEEXEC: libc::c_ulong = 1 << 4;
const PTRACE_O_TRACESECCOMP: libc::c_ulong = 1 << 7;
const PTRACE_O_EXITKILL: libc::c_ulong = 1 << 20;

const PTRACE_EVENT_STOP: i32 = 128;
#[cfg(target_os = "android")]
const PTRACE_SEIZE: libc::c_int = 0x4206;
#[cfg(not(target_os = "android"))]
const PTRACE_SEIZE: libc::c_uint = libc::PTRACE_SEIZE;

#[repr(C)]
#[derive(Clone, Copy)]
struct Elf64Ehdr {
    e_ident: [u8; 16],
    e_type: u16,
    e_machine: u16,
    e_version: u32,
    e_entry: u64,
    e_phoff: u64,
    e_shoff: u64,
    e_flags: u32,
    e_ehsize: u16,
    e_phentsize: u16,
    e_phnum: u16,
    e_shentsize: u16,
    e_shnum: u16,
    e_shstrndx: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Elf64Phdr {
    p_type: u32,
    p_flags: u32,
    p_offset: u64,
    p_vaddr: u64,
    p_paddr: u64,
    p_filesz: u64,
    p_memsz: u64,
    p_align: u64,
}

extern "C" {
    static environ: *const *const libc::c_char;
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct VirtCred {
    enabled: bool,
    uid: u32,
    gid: u32,
    groups: Vec<u32>,
}

impl VirtCred {
    fn disabled() -> Self {
        Self {
            enabled: false,
            uid: 0,
            gid: 0,
            groups: Vec::new(),
        }
    }

    fn fake_root() -> Self {
        Self {
            enabled: true,
            uid: 0,
            gid: 0,
            groups: vec![0],
        }
    }

    fn is_fake_root(&self) -> bool {
        self.enabled && self.uid == 0
    }

    fn is_virt_user(&self) -> bool {
        self.enabled && self.uid != 0
    }
}

fn should_emulate_chown_eperm(cred: &VirtCred, owner: u64, group: u64) -> bool {
    if !cred.enabled {
        return false;
    }
    if cred.is_fake_root() {
        return true;
    }
    let id_ok = |val: u64, own: u32| {
        let v = val as u32;
        v == own || v == u32::MAX
    };
    id_ok(owner, cred.uid) && id_ok(group, cred.gid)
}

const PROTECTED_SYSTEM_PREFIXES: &[&[u8]] = &[
    b"/etc",
    b"/usr",
    b"/bin",
    b"/sbin",
    b"/lib",
    b"/lib64",
    b"/var/lib/dpkg",
    b"/var/lib/apt",
    b"/root",
];

fn is_protected_normalized_system_path(norm: &[u8]) -> bool {
    PROTECTED_SYSTEM_PREFIXES.iter().any(|prefix| {
        norm.starts_with(prefix)
            && (norm.len() == prefix.len() || norm.get(prefix.len()) == Some(&b'/'))
    })
}

fn is_protected_system_path(guest_path: &[u8]) -> bool {
    let Ok(norm) = path_translate::path_normalize(guest_path) else {
        return false;
    };
    is_protected_normalized_system_path(&norm)
}

#[derive(Default)]
struct VirtualLinks {
    path_to_group: HashMap<Vec<u8>, u64>,
    groups: HashMap<u64, Vec<Vec<u8>>>,
    next_group: u64,
}

impl VirtualLinks {
    #[cfg(test)]
    fn is_empty(&self) -> bool {
        self.path_to_group.is_empty()
    }

    fn remove_from_group(&mut self, path: &[u8]) {
        let Some(gid) = self.path_to_group.remove(path) else {
            return;
        };
        let mut dissolve = false;
        if let Some(members) = self.groups.get_mut(&gid) {
            members.retain(|p| p.as_slice() != path);
            if members.len() < 2 {
                dissolve = true;
            }
        }
        if dissolve {
            if let Some(remaining) = self.groups.remove(&gid) {
                for p in remaining {
                    self.path_to_group.remove(&p);
                }
            }
        }
    }

    fn prune_stale(&mut self) {
        let gids: Vec<u64> = self.groups.keys().copied().collect();
        for gid in gids {
            let mut dissolve = false;
            if let Some(members) = self.groups.get_mut(&gid) {
                let mut kept = Vec::with_capacity(members.len());
                for p in members.drain(..) {
                    if std::fs::symlink_metadata(std::ffi::OsStr::from_bytes(&p)).is_ok() {
                        kept.push(p);
                    } else {
                        self.path_to_group.remove(&p);
                    }
                }
                if kept.len() < 2 {
                    dissolve = true;
                }
                *members = kept;
            }
            if dissolve {
                if let Some(remaining) = self.groups.remove(&gid) {
                    for p in remaining {
                        self.path_to_group.remove(&p);
                    }
                }
            }
        }
    }

    fn record_link(&mut self, old_host: &[u8], new_host: &[u8]) {
        if old_host.is_empty() || new_host.is_empty() || old_host == new_host {
            return;
        }
        if self.groups.len() >= 32 {
            self.prune_stale();
        }
        self.remove_from_group(new_host);
        if let Some(&gid) = self.path_to_group.get(old_host) {
            if let Some(members) = self.groups.get_mut(&gid) {
                members.push(new_host.to_vec());
            }
            self.path_to_group.insert(new_host.to_vec(), gid);
        } else {
            let gid = self.next_group;
            self.next_group = self.next_group.wrapping_add(1);
            self.groups
                .insert(gid, vec![old_host.to_vec(), new_host.to_vec()]);
            self.path_to_group.insert(old_host.to_vec(), gid);
            self.path_to_group.insert(new_host.to_vec(), gid);
        }
    }

    fn live_nlink(&mut self, host: &[u8]) -> Option<u32> {
        let gid = *self.path_to_group.get(host)?;
        let mut live_len = 0usize;
        let mut contains_host = false;
        if let Some(members) = self.groups.get_mut(&gid) {
            let mut kept = Vec::with_capacity(members.len());
            for p in members.drain(..) {
                if std::fs::symlink_metadata(std::ffi::OsStr::from_bytes(&p)).is_ok() {
                    if p.as_slice() == host {
                        contains_host = true;
                    }
                    kept.push(p);
                } else {
                    self.path_to_group.remove(&p);
                }
            }
            live_len = kept.len();
            *members = kept;
        }
        if live_len >= 2 && contains_host {
            Some(live_len as u32)
        } else {
            if let Some(remaining) = self.groups.remove(&gid) {
                for p in remaining {
                    self.path_to_group.remove(&p);
                }
            }
            None
        }
    }
}

fn virtual_owner_for_normalized_guest_path(cred: &VirtCred, norm: &[u8]) -> (u32, u32) {
    if cred.uid == 0 {
        return (0, 0);
    }
    if matches!(norm, b"/" | b"/tmp" | b"/tmp/.X11-unix" | b"/var/tmp") {
        return (0, 0);
    }
    let sys_roots: &[&[u8]] = &[
        b"/usr", b"/bin", b"/sbin", b"/lib", b"/lib64", b"/etc", b"/opt",
    ];
    let has_prefix = |path: &[u8], prefix: &[u8]| {
        path.starts_with(prefix)
            && (path.len() == prefix.len() || path.get(prefix.len()) == Some(&b'/'))
    };
    if sys_roots.iter().any(|p| has_prefix(norm, p))
        || (has_prefix(norm, b"/var") && !norm.starts_with(b"/var/tmp/"))
    {
        return (0, 0);
    }
    (cred.uid, cred.gid)
}

fn virtual_owner_for_guest_path(cred: &VirtCred, guest_path: Option<&[u8]>) -> (u32, u32) {
    if cred.uid == 0 {
        return (0, 0);
    }
    let Some(raw) = guest_path else {
        return (cred.uid, cred.gid);
    };
    let Ok(norm) = path_translate::path_normalize(raw) else {
        return (cred.uid, cred.gid);
    };
    virtual_owner_for_normalized_guest_path(cred, &norm)
}

fn parse_proc_fd_num(norm_path: &[u8]) -> Option<u32> {
    let rest = if let Some(r) = norm_path.strip_prefix(b"/proc/self/fd/") {
        r
    } else if let Some(r) = norm_path.strip_prefix(b"/dev/fd/") {
        r
    } else {
        let r = norm_path.strip_prefix(b"/proc/")?;
        let slash = r.iter().position(|&b| b == b'/')?;
        let pid_part = &r[..slash];
        if pid_part.is_empty() || !pid_part.iter().all(|b| b.is_ascii_digit()) {
            return None;
        }
        r[slash..].strip_prefix(b"/fd/")?
    };
    if rest.is_empty() || !rest.iter().all(|b| b.is_ascii_digit()) {
        return None;
    }
    std::str::from_utf8(rest).ok()?.parse::<u32>().ok()
}

fn is_android_cgroup_norm_path(norm: &[u8]) -> bool {
    matches!(
        norm,
        b"/sys/fs/cgroup"
            | b"/dev/cpuset"
            | b"/dev/cpuctl"
            | b"/dev/blkio"
            | b"/dev/memcg"
            | b"/dev/stune"
    ) || norm.starts_with(b"/sys/fs/cgroup/")
        || norm.starts_with(b"/dev/cpuset/")
        || norm.starts_with(b"/dev/cpuctl/")
        || norm.starts_with(b"/dev/blkio/")
        || norm.starts_with(b"/dev/memcg/")
        || norm.starts_with(b"/dev/stune/")
}

fn is_android_proc_net_path(norm: &[u8]) -> bool {
    if norm == b"/proc/net"
        || norm.starts_with(b"/proc/net/")
        || norm == b"/proc/self/net"
        || norm.starts_with(b"/proc/self/net/")
        || norm == b"/proc/thread-self/net"
        || norm.starts_with(b"/proc/thread-self/net/")
    {
        return true;
    }
    let Some(rest) = norm.strip_prefix(b"/proc/") else {
        return false;
    };
    let Some(slash) = rest.iter().position(|&b| b == b'/') else {
        return false;
    };
    let pid_part = &rest[..slash];
    if pid_part.is_empty() || !pid_part.iter().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let after = &rest[slash..];
    after == b"/net" || after.starts_with(b"/net/")
}

fn is_android_selinux_blocked_stat_norm_path(norm: &[u8]) -> bool {
    is_android_cgroup_norm_path(norm)
        || is_android_proc_net_path(norm)
        || norm == b"/proc/asound"
        || norm.starts_with(b"/proc/asound/")
        || norm == b"/proc/bus/pci"
        || norm.starts_with(b"/proc/bus/pci/")
        || norm == b"/proc/cgroups"
        || norm == b"/proc/modules"
        || norm == b"/proc/sys/fs/binfmt_misc"
        || norm.starts_with(b"/proc/sys/fs/binfmt_misc/")
        || norm == b"/proc/sys/kernel/arch"
        || norm == b"/proc/sys/kernel/pid_max"
        || norm == b"/proc/sys/net"
        || norm.starts_with(b"/proc/sys/net/")
        || norm == b"/proc/tty/drivers"
        || norm == b"/dev/bus/usb"
        || norm.starts_with(b"/dev/bus/usb/")
        || norm == b"/dev/usb"
        || norm.starts_with(b"/dev/usb/")
        || norm == b"/dev/block"
        || norm.starts_with(b"/dev/block/")
        || norm == b"/dev/dri"
        || norm.starts_with(b"/dev/dri/")
        || norm.starts_with(b"/sys/block/zram")
        || norm.starts_with(b"/sys/devices/virtual/block/zram")
        || norm.starts_with(b"/sys/block/dm-")
        || norm.starts_with(b"/sys/devices/virtual/block/dm-")
        || norm == b"/sys/dev/block"
        || norm.starts_with(b"/sys/dev/block/")
        || norm == b"/sys/firmware/acpi"
        || norm.starts_with(b"/sys/firmware/acpi/")
        || norm == b"/sys/class/power_supply"
        || norm.starts_with(b"/sys/class/power_supply/")
        || norm == b"/sys/class/thermal"
        || norm.starts_with(b"/sys/class/thermal/")
        || norm == b"/sys/devices/virtual/thermal"
        || norm.starts_with(b"/sys/devices/virtual/thermal/")
        || norm == b"/sys/devices/system/clocksource"
        || norm.starts_with(b"/sys/devices/system/clocksource/")
        || norm == b"/sys/bus/clocksource"
        || norm.starts_with(b"/sys/bus/clocksource/")
        || norm == b"/sys/bus/i2c"
        || norm.starts_with(b"/sys/bus/i2c/")
        || norm == b"/sys/bus/pci"
        || norm.starts_with(b"/sys/bus/pci/")
        || norm == b"/sys/bus/usb"
        || norm.starts_with(b"/sys/bus/usb/")
        || norm == b"/sys/class/drm"
        || norm.starts_with(b"/sys/class/drm/")
        || norm == b"/sys/class/net"
        || norm.starts_with(b"/sys/class/net/")
        || norm == b"/sys/class/tty"
        || norm.starts_with(b"/sys/class/tty/")
        || norm == b"/sys/devices/virtual/net"
        || norm.starts_with(b"/sys/devices/virtual/net/")
        || norm == b"/dev/snd"
        || norm.starts_with(b"/dev/snd/")
}

fn has_dot_segment(path: &[u8]) -> bool {
    let mut i = 0usize;
    while i < path.len() {
        if path[i] == b'/' && path.get(i + 1) == Some(&b'.') {
            match path.get(i + 2) {
                None | Some(b'/') => return true,
                Some(b'.') if matches!(path.get(i + 3), None | Some(b'/')) => return true,
                _ => {}
            }
        }
        i += 1;
    }
    false
}

fn is_pseudo_abs_candidate(path: &[u8]) -> bool {
    path.starts_with(b"/proc")
        || path.starts_with(b"/sys")
        || path.starts_with(b"/dev")
        || path.starts_with(b"//")
        || has_dot_segment(path)
}

fn resolve_android_pseudo_norm_path(
    pid: libc::pid_t,
    dirfd: libc::c_int,
    guest_path: &[u8],
) -> Option<Vec<u8>> {
    if guest_path.is_empty() {
        return None;
    }
    if guest_path[0] == b'/' {
        if !is_pseudo_abs_candidate(guest_path) {
            return None;
        }
        return path_translate::path_normalize(guest_path).ok();
    }
    if dirfd >= 0 {
        if let Some(base) = readlink_proc_fd(pid, dirfd) {
            let is_pseudo = matches!(base.as_slice(), b"/sys" | b"/proc" | b"/dev")
                || base.starts_with(b"/sys/")
                || base.starts_with(b"/proc/")
                || base.starts_with(b"/dev/");
            if is_pseudo {
                let mut joined = Vec::with_capacity(base.len() + 1 + guest_path.len());
                joined.extend_from_slice(&base);
                joined.push(b'/');
                joined.extend_from_slice(guest_path);
                return path_translate::path_normalize(&joined).ok();
            }
        }
    }
    None
}

fn is_android_devpts_norm_path(norm: &[u8]) -> bool {
    norm == b"/dev/pts" || norm.starts_with(b"/dev/pts/")
}

fn is_android_devpts_fd(pid: libc::pid_t, fd: libc::c_int) -> bool {
    fd >= 0 && readlink_proc_fd(pid, fd).is_some_and(|p| is_android_devpts_norm_path(&p))
}

fn is_android_devpts_target(
    pid: libc::pid_t,
    dirfd: libc::c_int,
    guest_path: &[u8],
    allow_empty_dirfd: bool,
) -> bool {
    if guest_path.is_empty() {
        return allow_empty_dirfd && is_android_devpts_fd(pid, dirfd);
    }
    resolve_android_pseudo_norm_path(pid, dirfd, guest_path)
        .is_some_and(|norm| is_android_devpts_norm_path(&norm))
}

fn is_android_selinux_blocked_stat_path(
    cfg: &RunnerCfg,
    pid: libc::pid_t,
    dirfd: libc::c_int,
    guest_path: &[u8],
) -> bool {
    let Some(norm) = resolve_android_pseudo_norm_path(pid, dirfd, guest_path) else {
        return false;
    };
    is_android_selinux_blocked_stat_norm_path(&norm) && !cfg.lock_paths().has_override_bind(&norm)
}

#[cfg(test)]
fn is_android_cgroup_path(guest_path: &[u8]) -> bool {
    let Ok(norm) = path_translate::path_normalize(guest_path) else {
        return false;
    };
    is_android_cgroup_norm_path(&norm)
}

fn is_android_selinux_blocked_static_path(norm_path: &[u8]) -> bool {
    if matches!(
        norm_path,
        b"/dev"
            | b"/dev/udmabuf"
            | b"/proc/sys/vm/overcommit_memory"
            | b"/proc/sys/vm/mmap_min_addr"
            | b"/proc/sys/fs/pipe-max-size"
            | b"/proc/sys/kernel/cap_last_cap"
            | b"/proc/sys/kernel/core_pattern"
            | b"/proc/sys/kernel/osrelease"
            | b"/proc/sys/kernel/overflowuid"
            | b"/proc/sys/kernel/overflowgid"
            | b"/sys/bus"
            | b"/sys/class"
            | b"/proc/self/root"
    ) {
        return true;
    }
    if norm_path == b"/proc/pressure"
        || norm_path.starts_with(b"/proc/pressure/")
        || norm_path == b"/proc/sys/fs/inotify/max_user_watches"
        || norm_path == b"/sys/devices/virtual/dmi"
        || norm_path.starts_with(b"/sys/devices/virtual/dmi/")
        || norm_path == b"/sys/class/dmi"
        || norm_path.starts_with(b"/sys/class/dmi/")
        || norm_path == b"/sys/firmware/dmi"
        || norm_path.starts_with(b"/sys/firmware/dmi/")
        || is_android_selinux_blocked_stat_norm_path(norm_path)
    {
        return true;
    }
    if let Some(pid_part) = norm_path
        .strip_prefix(b"/proc/")
        .and_then(|s| s.strip_suffix(b"/root"))
    {
        if !pid_part.is_empty() && pid_part.iter().all(|b| b.is_ascii_digit()) {
            return true;
        }
    }
    false
}

fn is_android_selinux_blocked_open(
    cfg: &RunnerCfg,
    pid: libc::pid_t,
    dirfd: libc::c_int,
    guest_path: &[u8],
) -> bool {
    let Some(norm) = resolve_android_pseudo_norm_path(pid, dirfd, guest_path) else {
        return false;
    };
    if is_android_selinux_blocked_static_path(&norm) && !cfg.lock_paths().has_override_bind(&norm) {
        return true;
    }
    if guest_path[0] == b'/' {
        if let Some(fd) = parse_proc_fd_num(&norm).and_then(|f| libc::c_int::try_from(f).ok()) {
            if let Some(target) = readlink_proc_fd(pid, fd) {
                return target.starts_with(b"/memfd:");
            }
        }
    }
    false
}

const MAX_EXEC_MMAP_ENTRIES: usize = 128;
const MAX_EXEC_MMAP_TOTAL_BYTES: usize = 256 * 1024 * 1024;
const MAX_EXEC_MMAP_SINGLE_BYTES: usize = 64 * 1024 * 1024;
const STATX_UID: u64 = 0x0000_0008;
const STATX_GID: u64 = 0x0000_0010;

fn effective_stat_owner(cfg: &RunnerCfg, owner: (u32, u32)) -> Option<(u32, u32)> {
    (owner.0 != cfg.host_uid || owner.1 != cfg.host_gid).then_some(owner)
}

fn statx_requests_owner(mask: u64) -> bool {
    (mask & (STATX_UID | STATX_GID)) != 0
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct ExecMmapKey {
    dev: u64,
    ino: u64,
    file_size: i64,
    mtime_sec: i64,
    mtime_nsec: i64,
    off: u64,
    len: usize,
}

impl ExecMmapKey {
    #[allow(clippy::unnecessary_cast)]
    fn from_stat(st: &libc::stat, off: u64, len: usize) -> Self {
        Self {
            dev: st.st_dev as u64,
            ino: st.st_ino as u64,
            file_size: st.st_size as i64,
            mtime_sec: st.st_mtime as i64,
            mtime_nsec: st.st_mtime_nsec as i64,
            off,
            len,
        }
    }
}

struct CachedExecMap {
    ptr: *mut u8,
    len: usize,
    seq: u64,
}

// SAFETY: Mapping is read-only (PROT_READ) and only accessed/unmapped under Mutex.
unsafe impl Send for CachedExecMap {}

impl Drop for CachedExecMap {
    fn drop(&mut self) {
        if !self.ptr.is_null() && self.len > 0 {
            unsafe {
                libc::munmap(self.ptr.cast(), self.len);
            }
            self.ptr = std::ptr::null_mut();
            self.len = 0;
        }
    }
}

#[derive(Default)]
struct ExecMmapCache {
    entries: HashMap<ExecMmapKey, CachedExecMap>,
    total_bytes: usize,
    next_seq: u64,
    max_entries: usize,
    max_total_bytes: usize,
    hits: u64,
    misses: u64,
}

impl ExecMmapCache {
    fn new() -> Self {
        Self::with_limits(MAX_EXEC_MMAP_ENTRIES, MAX_EXEC_MMAP_TOTAL_BYTES)
    }

    fn with_limits(max_entries: usize, max_total_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            total_bytes: 0,
            next_seq: 0,
            max_entries,
            max_total_bytes,
            hits: 0,
            misses: 0,
        }
    }

    fn bump_seq(&mut self) -> u64 {
        self.next_seq = self.next_seq.wrapping_add(1);
        self.next_seq
    }

    fn evict_for(&mut self, incoming_len: usize) {
        while self.entries.len() >= self.max_entries
            || self.total_bytes.saturating_add(incoming_len) > self.max_total_bytes
        {
            let Some((&victim_key, _)) = self.entries.iter().min_by_key(|(_, v)| v.seq) else {
                break;
            };
            if let Some(removed) = self.entries.remove(&victim_key) {
                self.total_bytes = self.total_bytes.saturating_sub(removed.len);
            }
        }
    }

    fn map_or_get(
        &mut self,
        fd: libc::c_int,
        st: &libc::stat,
        off: u64,
        copy_len: usize,
    ) -> Option<(*const u8, bool)> {
        let key = ExecMmapKey::from_stat(st, off, copy_len);
        if self.entries.contains_key(&key) {
            let seq = self.bump_seq();
            let entry = self.entries.get_mut(&key).unwrap();
            entry.seq = seq;
            self.hits = self.hits.saturating_add(1);
            return Some((entry.ptr as *const u8, true));
        }

        let mut src = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                copy_len,
                libc::PROT_READ,
                libc::MAP_SHARED,
                fd,
                off as libc::off_t,
            )
        };
        if src == libc::MAP_FAILED {
            src = unsafe {
                libc::mmap(
                    std::ptr::null_mut(),
                    copy_len,
                    libc::PROT_READ,
                    libc::MAP_PRIVATE,
                    fd,
                    off as libc::off_t,
                )
            };
        }
        if src == libc::MAP_FAILED {
            return None;
        }
        self.misses = self.misses.saturating_add(1);
        self.evict_for(copy_len);
        let seq = self.bump_seq();
        let ptr = src.cast::<u8>();
        self.entries.insert(
            key,
            CachedExecMap {
                ptr,
                len: copy_len,
                seq,
            },
        );
        self.total_bytes = self.total_bytes.saturating_add(copy_len);
        Some((ptr as *const u8, true))
    }

    fn copy_into_tracee(
        &mut self,
        pid: libc::pid_t,
        dst: u64,
        fd: libc::c_int,
        st: &libc::stat,
        off: u64,
        copy_len: usize,
    ) -> bool {
        if copy_len == 0 {
            return true;
        }
        if copy_len <= MAX_EXEC_MMAP_SINGLE_BYTES {
            if let Some((ptr, _cached)) = self.map_or_get(fd, st, off, copy_len) {
                let slice = unsafe { std::slice::from_raw_parts(ptr, copy_len) };
                let _ = mem_write(pid, dst, slice);
                return true;
            }
            return false;
        }
        let src = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                copy_len,
                libc::PROT_READ,
                libc::MAP_PRIVATE,
                fd,
                off as libc::off_t,
            )
        };
        if src == libc::MAP_FAILED {
            return false;
        }
        let slice = unsafe { std::slice::from_raw_parts(src.cast::<u8>(), copy_len) };
        let _ = mem_write(pid, dst, slice);
        unsafe {
            libc::munmap(src, copy_len);
        }
        true
    }
}

struct RunnerCfg {
    paths: Arc<Mutex<PathCtx>>,
    rootfs_bytes: Vec<u8>,
    v4l2: v4l2::V4l2Manager,
    sysv_ipc: sysv_ipc::SysvIpcManager,
    passcred_seen: AtomicBool,
    vlinks: Mutex<VirtualLinks>,
    vlinks_nonempty: AtomicBool,
    exec_mmap_cache: Mutex<ExecMmapCache>,
    loader_path: Vec<u8>,
    _cwd: Vec<u8>,
    cred: VirtCred,
    host_uid: u32,
    host_gid: u32,
    landlock_profile: landlock::LandlockProfile,
    allow_net: bool,
    anon_exec: bool,
    verbose: bool,
    profile_traps: bool,
}

impl RunnerCfg {
    fn lock_paths(&self) -> MutexGuard<'_, PathCtx> {
        self.paths.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn vlinks_is_empty(&self) -> bool {
        !self.vlinks_nonempty.load(Ordering::Relaxed)
    }

    fn vlinks_record(&self, old_host: &[u8], new_host: &[u8]) {
        self.vlinks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .record_link(old_host, new_host);
        self.vlinks_nonempty.store(true, Ordering::Relaxed);
    }

    fn vlinks_live_nlink(&self, host: &[u8]) -> Option<u32> {
        if self.vlinks_is_empty() {
            return None;
        }
        self.vlinks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .live_nlink(host)
    }
}

fn patch_stat_nlink(pid: libc::pid_t, buf_addr: u64, is_statx: bool, nlink: u32) {
    if is_statx {
        // struct statx: stx_mask(0..4), stx_blksize(4..8), stx_attributes(8..16), stx_nlink(16..20).
        let _ = mem_write(pid, buf_addr + 16, &nlink.to_ne_bytes());
    } else {
        #[cfg(target_arch = "aarch64")]
        {
            // asm-generic/stat.h: st_dev(0..8), st_ino(8..16), st_mode(16..20), st_nlink(20..24).
            let _ = mem_write(pid, buf_addr + 20, &nlink.to_ne_bytes());
        }
        #[cfg(target_arch = "x86_64")]
        {
            // x86_64 struct stat: st_dev(0..8), st_ino(8..16), st_nlink(16..24).
            let _ = mem_write(pid, buf_addr + 16, &u64::from(nlink).to_ne_bytes());
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn patch_stat_owner(
    pid: libc::pid_t,
    buf_addr: u64,
    is_statx: bool,
    host_uid: u32,
    host_gid: u32,
    virt_uid: u32,
    virt_gid: u32,
    assume_host_owner: bool,
) {
    let uid_off = if is_statx {
        // struct statx: stx_mask(0..4), stx_blksize(4..8), stx_attributes(8..16),
        // stx_nlink(16..20), stx_uid(20..24), stx_gid(24..28).
        20u64
    } else {
        offset_of!(libc::stat, st_uid) as u64
    };
    if assume_host_owner {
        let mut out = [0u8; 8];
        out[0..4].copy_from_slice(&virt_uid.to_ne_bytes());
        out[4..8].copy_from_slice(&virt_gid.to_ne_bytes());
        let _ = mem_write(pid, buf_addr + uid_off, &out);
        return;
    }
    let mut ids = [0u8; 8];
    if mem_read(pid, buf_addr + uid_off, &mut ids).is_err() {
        return;
    }
    let cur_uid = u32::from_ne_bytes([ids[0], ids[1], ids[2], ids[3]]);
    let cur_gid = u32::from_ne_bytes([ids[4], ids[5], ids[6], ids[7]]);
    let new_uid = if cur_uid == host_uid {
        virt_uid
    } else {
        cur_uid
    };
    let new_gid = if cur_gid == host_gid {
        virt_gid
    } else {
        cur_gid
    };
    if new_uid != cur_uid || new_gid != cur_gid {
        let mut out = [0u8; 8];
        out[0..4].copy_from_slice(&new_uid.to_ne_bytes());
        out[4..8].copy_from_slice(&new_gid.to_ne_bytes());
        let _ = mem_write(pid, buf_addr + uid_off, &out);
    }
}

fn is_write_open_flags(flags: u64) -> bool {
    if (flags & (libc::O_PATH as u64)) != 0 {
        return false;
    }
    let acc = flags & (libc::O_ACCMODE as u64);
    acc != (libc::O_RDONLY as u64)
        || (flags & ((libc::O_CREAT | libc::O_TRUNC | libc::O_APPEND) as u64)) != 0
}

// Linux __O_TMPFILE (0o20000000) | O_DIRECTORY across x86_64 and aarch64.
const O_TMPFILE_MASK: u64 = 0o2000_0000 | (libc::O_DIRECTORY as u64);

fn is_o_tmpfile_flags(flags: u64) -> bool {
    (flags & O_TMPFILE_MASK) == O_TMPFILE_MASK
}

fn is_open_nofollow(flags: u64) -> bool {
    let excl = (libc::O_CREAT | libc::O_EXCL) as u64;
    (flags & (libc::O_NOFOLLOW as u64)) != 0 || (flags & excl) == excl
}

fn single_at_follow_symlink(
    nr: libc::c_long,
    open2_flags: u64,
    arg2: u64,
    arg3: u64,
    arg4: u64,
) -> bool {
    let nofollow = libc::AT_SYMLINK_NOFOLLOW as u64;
    match nr {
        libc::SYS_unlinkat | libc::SYS_mkdirat | libc::SYS_mknodat => false,
        libc::SYS_openat => !is_open_nofollow(arg2),
        SYS_OPENAT2 => !is_open_nofollow(open2_flags),
        libc::SYS_newfstatat | libc::SYS_utimensat | SYS_FACCESSAT2 | SYS_FCHMODAT2 => {
            (arg3 & nofollow) == 0
        }
        SYS_STATX => (arg2 & nofollow) == 0,
        libc::SYS_fchownat => (arg4 & nofollow) == 0,
        _ => true,
    }
}

fn align_up_u64(v: u64, pg: u64) -> u64 {
    (v.wrapping_add(pg - 1)) & !(pg - 1)
}

fn host_page_size() -> u64 {
    static PAGE_SIZE: OnceLock<u64> = OnceLock::new();
    *PAGE_SIZE.get_or_init(|| {
        let ps = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        if ps > 0 {
            ps as u64
        } else {
            4096
        }
    })
}

fn access_exists(path: &[u8]) -> Result<(), i32> {
    let cpath = CString::new(path).map_err(|_| -libc::ENOENT)?;
    if unsafe { libc::access(cpath.as_ptr(), libc::F_OK) } != 0 {
        Err(-mem_io::errno())
    } else {
        Ok(())
    }
}

fn write_dec_i64(out: &mut [u8], pos: usize, val: i64) -> Option<usize> {
    if val < 0 {
        return None;
    }
    let mut v = val as u64;
    let mut tmp = [0u8; 20];
    let mut n = 0usize;
    loop {
        tmp[n] = b'0' + (v % 10) as u8;
        n += 1;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    if pos + n > out.len() {
        return None;
    }
    for i in 0..n {
        out[pos + i] = tmp[n - 1 - i];
    }
    Some(pos + n)
}

fn format_proc_fd_cstr(pid: libc::pid_t, fd: libc::c_int, out: &mut [u8; 48]) -> Option<usize> {
    let prefix = b"/proc/";
    out[..prefix.len()].copy_from_slice(prefix);
    let mut pos = write_dec_i64(out, prefix.len(), i64::from(pid))?;
    let mid = b"/fd/";
    if pos + mid.len() > out.len() {
        return None;
    }
    out[pos..pos + mid.len()].copy_from_slice(mid);
    pos += mid.len();
    pos = write_dec_i64(out, pos, i64::from(fd))?;
    if pos >= out.len() {
        return None;
    }
    out[pos] = 0;
    Some(pos + 1)
}

fn readlink_proc_fd_into(pid: libc::pid_t, fd: libc::c_int, out: &mut Vec<u8>) -> bool {
    out.clear();
    let mut p = [0u8; 48];
    let Some(len) = format_proc_fd_cstr(pid, fd, &mut p) else {
        return false;
    };
    if out.capacity() < PATH_MAX {
        out.reserve(PATH_MAX - out.capacity());
    }
    let buf_len = out.capacity().min(PATH_MAX);
    let n = unsafe {
        libc::readlink(
            p[..len].as_ptr().cast(),
            out.as_mut_ptr().cast(),
            buf_len - 1,
        )
    };
    if n > 0 {
        unsafe {
            out.set_len(n as usize);
        }
        true
    } else {
        false
    }
}

fn virtual_owner_for_host_fd_path(
    cred: &VirtCred,
    rootfs_bytes: &[u8],
    host_path: Option<&[u8]>,
) -> (u32, u32) {
    if cred.uid == 0 {
        return (0, 0);
    }
    let Some(host) = host_path else {
        return (cred.uid, cred.gid);
    };
    let Some(rest) = host.strip_prefix(rootfs_bytes) else {
        return (cred.uid, cred.gid);
    };
    let guest_rel = if rest.is_empty() {
        b"/".as_slice()
    } else if rest[0] == b'/' {
        rest
    } else {
        return (cred.uid, cred.gid);
    };
    if matches!(guest_rel, b"/" | b"/tmp" | b"/tmp/.X11-unix" | b"/var/tmp") {
        return (0, 0);
    }
    let sys_roots: &[&[u8]] = &[
        b"/usr", b"/bin", b"/sbin", b"/lib", b"/lib64", b"/etc", b"/opt",
    ];
    let has_prefix = |path: &[u8], prefix: &[u8]| {
        path.starts_with(prefix)
            && (path.len() == prefix.len() || path.get(prefix.len()) == Some(&b'/'))
    };
    if sys_roots.iter().any(|p| has_prefix(guest_rel, p))
        || (has_prefix(guest_rel, b"/var") && !guest_rel.starts_with(b"/var/tmp/"))
    {
        return (0, 0);
    }
    (cred.uid, cred.gid)
}

fn readlink_proc_fd(pid: libc::pid_t, fd: libc::c_int) -> Option<Vec<u8>> {
    let mut p = [0u8; 48];
    let len = format_proc_fd_cstr(pid, fd, &mut p)?;
    let mut buf = [0u8; PATH_MAX];
    let n = unsafe {
        libc::readlink(
            p[..len].as_ptr().cast(),
            buf.as_mut_ptr().cast(),
            buf.len() - 1,
        )
    };
    if n > 0 {
        Some(buf[..n as usize].to_vec())
    } else {
        None
    }
}

fn readlink_raw(path: &str) -> Option<Vec<u8>> {
    let cpath = CString::new(path).ok()?;
    let mut buf = [0u8; PATH_MAX];
    let n = unsafe { libc::readlink(cpath.as_ptr(), buf.as_mut_ptr().cast(), buf.len() - 1) };
    if n > 0 {
        Some(buf[..n as usize].to_vec())
    } else {
        None
    }
}

fn realpath_bytes(path: &[u8]) -> Result<Vec<u8>, i32> {
    let cpath = CString::new(path).map_err(|_| -libc::EINVAL)?;
    let mut resolved = [0u8; PATH_MAX];
    let ptr = unsafe { libc::realpath(cpath.as_ptr(), resolved.as_mut_ptr().cast()) };
    if ptr.is_null() {
        return Err(-mem_io::errno());
    }
    let len = unsafe { libc::strlen(resolved.as_ptr().cast()) };
    Ok(resolved[..len].to_vec())
}

fn pread_exact(fd: libc::c_int, buf: &mut [u8], off: u64) -> bool {
    let mut done = 0usize;
    while done < buf.len() {
        let n = unsafe {
            libc::pread(
                fd,
                buf[done..].as_mut_ptr().cast(),
                buf.len() - done,
                (off + done as u64) as libc::off_t,
            )
        };
        if n <= 0 {
            return false;
        }
        done += n as usize;
    }
    true
}

enum ExecTarget {
    Shebang(Vec<u8>, Option<Vec<u8>>),
    Elf(Vec<u8>),
}

fn parse_shebang_bytes(buf: &[u8]) -> Option<(Vec<u8>, Option<Vec<u8>>)> {
    if buf.len() < 3 || buf[0] != b'#' || buf[1] != b'!' {
        return None;
    }
    let mut slice = &buf[2..buf.len().min(513)];
    if let Some(nl) = slice.iter().position(|&b| b == b'\n') {
        slice = &slice[..nl];
    }
    while let Some(&b) = slice.first() {
        if b == b' ' || b == b'\t' {
            slice = &slice[1..];
        } else {
            break;
        }
    }
    if slice.is_empty() {
        return None;
    }
    let split = slice
        .iter()
        .position(|&b| b == b' ' || b == b'\t')
        .unwrap_or(slice.len());
    let interp = slice[..split].to_vec();
    if interp.len() >= PATH_MAX {
        return None;
    }
    let mut rest = &slice[split..];
    while let Some(&b) = rest.first() {
        if b == b' ' || b == b'\t' {
            rest = &rest[1..];
        } else {
            break;
        }
    }
    while let Some(&b) = rest.last() {
        if b == b' ' || b == b'\t' {
            rest = &rest[..rest.len() - 1];
        } else {
            break;
        }
    }
    let opt = if !rest.is_empty() && rest.len() < PATH_MAX {
        Some(rest.to_vec())
    } else {
        None
    };
    Some((interp, opt))
}

fn inspect_exec_target(host_path: &[u8]) -> Result<ExecTarget, i32> {
    let cpath = CString::new(host_path).map_err(|_| -libc::ENOENT)?;
    let fd = unsafe { libc::open(cpath.as_ptr(), libc::O_RDONLY | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(-mem_io::errno());
    }

    let result = (|| {
        let mut head = [0u8; 4096];
        let n = unsafe { libc::pread(fd, head.as_mut_ptr().cast(), head.len(), 0) };
        if n <= 0 {
            return Err(-libc::ENOEXEC);
        }
        let avail = &head[..n as usize];
        if let Some((interp, opt)) = parse_shebang_bytes(avail) {
            return Ok(ExecTarget::Shebang(interp, opt));
        }
        if avail.len() < size_of::<Elf64Ehdr>() {
            return Err(-libc::ENOEXEC);
        }
        // SAFETY: avail.len() >= size_of::<Elf64Ehdr>().
        let eh: Elf64Ehdr = unsafe { std::ptr::read_unaligned(avail.as_ptr().cast()) };
        if eh.e_ident[0..4] != ELFMAG || eh.e_ident[4] != ELFCLASS64 {
            return Err(-libc::ENOEXEC);
        }

        let mut interp = Vec::new();
        let limit = eh.e_phnum.min(64);
        let ph_sz = size_of::<Elf64Phdr>();
        for i in 0..limit {
            let ph_off = eh.e_phoff + u64::from(i) * u64::from(eh.e_phentsize);
            let mut ph_bytes = [0u8; size_of::<Elf64Phdr>()];
            let ph_end = ph_off.saturating_add(ph_sz as u64);
            if (ph_end as usize) <= avail.len() && ph_off <= avail.len() as u64 {
                ph_bytes.copy_from_slice(&avail[ph_off as usize..ph_end as usize]);
            } else if !pread_exact(fd, &mut ph_bytes, ph_off) {
                break;
            }
            // SAFETY: ph_bytes is sized exactly to Elf64Phdr.
            let ph: Elf64Phdr = unsafe { std::ptr::read_unaligned(ph_bytes.as_ptr().cast()) };
            if ph.p_type == PT_INTERP && ph.p_filesz > 0 && (ph.p_filesz as usize) < PATH_MAX {
                let fsz = ph.p_filesz as usize;
                let end_off = ph.p_offset.saturating_add(ph.p_filesz);
                if (end_off as usize) <= avail.len() && ph.p_offset <= avail.len() as u64 {
                    let raw = &avail[ph.p_offset as usize..end_off as usize];
                    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
                    interp = raw[..end].to_vec();
                } else {
                    let mut raw = vec![0u8; fsz];
                    if pread_exact(fd, &mut raw, ph.p_offset) {
                        let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
                        interp = raw[..end].to_vec();
                    }
                }
                break;
            }
        }
        Ok(ExecTarget::Elf(interp))
    })();

    unsafe {
        libc::close(fd);
    }
    result
}

#[allow(clippy::too_many_arguments)]
fn resolve_host_path_ex_for_arg(
    cfg: &RunnerCfg,
    pid: libc::pid_t,
    cr: &CaracalRegs,
    arg_idx: usize,
    dirfd: libc::c_int,
    follow_last: bool,
    allow_empty_dirfd: bool,
) -> Option<(Vec<u8>, bool)> {
    let ptr = regs_get_arg(cr, arg_idx);
    if ptr == 0 {
        return None;
    }
    let guest_path = mem_read_cstr(pid, ptr, PATH_MAX).ok()?;
    if guest_path.is_empty() && allow_empty_dirfd {
        return readlink_proc_fd(pid, dirfd).map(|p| (p, false));
    }
    cfg.lock_paths()
        .guest_to_host_ex(pid, dirfd, &guest_path, follow_last)
        .ok()
}

fn resolve_host_path_for_arg(
    cfg: &RunnerCfg,
    pid: libc::pid_t,
    cr: &CaracalRegs,
    arg_idx: usize,
    dirfd: libc::c_int,
    follow_last: bool,
    allow_empty_dirfd: bool,
) -> Option<Vec<u8>> {
    resolve_host_path_ex_for_arg(cfg, pid, cr, arg_idx, dirfd, follow_last, allow_empty_dirfd)
        .map(|(p, _)| p)
}

fn io_err_to_neg_errno(err: &std::io::Error, fallback: i32) -> i64 {
    -(err.raw_os_error().unwrap_or(fallback) as i64)
}

fn emulate_hardlink_fallback(old_host: &[u8], new_host: &[u8], follow: bool) -> i64 {
    use std::ffi::OsStr;
    use std::fs;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    use std::path::Path;

    let old_path = Path::new(OsStr::from_bytes(old_host));
    let new_path = Path::new(OsStr::from_bytes(new_host));
    if fs::symlink_metadata(new_path).is_ok() {
        return -(libc::EEXIST as i64);
    }
    let meta = match if follow {
        fs::metadata(old_path)
    } else {
        fs::symlink_metadata(old_path)
    } {
        Ok(m) => m,
        Err(e) => return io_err_to_neg_errno(&e, libc::ENOENT),
    };
    if meta.is_dir() {
        return -(libc::EPERM as i64);
    }
    if meta.file_type().is_symlink() {
        let target = match fs::read_link(old_path) {
            Ok(t) => t,
            Err(e) => return io_err_to_neg_errno(&e, libc::ENOENT),
        };
        return match std::os::unix::fs::symlink(&target, new_path) {
            Ok(()) => 0,
            Err(e) => io_err_to_neg_errno(&e, libc::EACCES),
        };
    }
    let mut src = match fs::File::open(old_path) {
        Ok(f) => f,
        Err(e) => return io_err_to_neg_errno(&e, libc::ENOENT),
    };
    let mode = meta.permissions().mode() & 0o7777;
    let mut dst = match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(new_path)
    {
        Ok(f) => f,
        Err(e) => return io_err_to_neg_errno(&e, libc::EACCES),
    };
    if let Err(e) = std::io::copy(&mut src, &mut dst) {
        let _ = fs::remove_file(new_path);
        return io_err_to_neg_errno(&e, libc::EIO);
    }
    let _ = dst.set_permissions(meta.permissions());
    0
}

#[allow(clippy::too_many_arguments)]
fn rewrite_path_arg(
    cfg: &RunnerCfg,
    pid: libc::pid_t,
    cr: &mut CaracalRegs,
    arg_idx: usize,
    dirfd: libc::c_int,
    follow_last: bool,
    scratch_addr: u64,
    deny_readonly: bool,
) -> Result<Option<u64>, i32> {
    let orig_ptr = regs_get_arg(cr, arg_idx);
    if orig_ptr == 0 {
        return Ok(None);
    }
    let Ok(guest_path) = mem_read_cstr(pid, orig_ptr, PATH_MAX) else {
        return Ok(None);
    };
    rewrite_guest_path_arg(
        cfg,
        pid,
        cr,
        arg_idx,
        orig_ptr,
        &guest_path,
        dirfd,
        follow_last,
        scratch_addr,
        deny_readonly,
    )
    .map(|(opt, _)| opt)
}

#[allow(clippy::too_many_arguments)]
fn rewrite_guest_path_arg_into(
    cfg: &RunnerCfg,
    pid: libc::pid_t,
    cr: &mut CaracalRegs,
    arg_idx: usize,
    orig_ptr: u64,
    guest_path: &[u8],
    dirfd: libc::c_int,
    follow_last: bool,
    scratch_addr: u64,
    deny_readonly: bool,
    host_out: &mut Vec<u8>,
) -> Result<(Option<u64>, bool), i32> {
    rewrite_guest_path_arg_resolved_into(
        cfg,
        pid,
        cr,
        arg_idx,
        orig_ptr,
        guest_path,
        dirfd,
        follow_last,
        scratch_addr,
        deny_readonly,
        host_out,
        None,
    )
    .map(|(orig, has_host, _in_rootfs)| (orig, has_host))
}

#[allow(clippy::too_many_arguments)]
fn rewrite_guest_path_arg_resolved_into(
    cfg: &RunnerCfg,
    pid: libc::pid_t,
    cr: &mut CaracalRegs,
    arg_idx: usize,
    orig_ptr: u64,
    guest_path: &[u8],
    dirfd: libc::c_int,
    follow_last: bool,
    scratch_addr: u64,
    deny_readonly: bool,
    host_out: &mut Vec<u8>,
    resolved_guest_out: Option<&mut Vec<u8>>,
) -> Result<(Option<u64>, bool, bool), i32> {
    if guest_path.is_empty() {
        host_out.clear();
        return Ok((None, false, false));
    }
    let check_protected = deny_readonly && cfg.cred.is_virt_user();
    let meta = {
        let paths = cfg.lock_paths();
        let mut local_rg = Vec::new();
        let (res, checked_rg): (Result<path_translate::PathRewriteMeta, i32>, Option<&[u8]>) =
            if let Some(rg_out) = resolved_guest_out {
                let r = paths.guest_to_host_fast_into(
                    pid,
                    dirfd,
                    guest_path,
                    follow_last,
                    host_out,
                    Some(rg_out),
                );
                let sl = check_protected.then_some(rg_out.as_slice());
                (r, sl)
            } else if check_protected {
                let r = paths.guest_to_host_fast_into(
                    pid,
                    dirfd,
                    guest_path,
                    follow_last,
                    host_out,
                    Some(&mut local_rg),
                );
                (r, Some(local_rg.as_slice()))
            } else {
                (
                    paths.guest_to_host_fast_into(
                        pid,
                        dirfd,
                        guest_path,
                        follow_last,
                        host_out,
                        None,
                    ),
                    None,
                )
            };
        let Ok(meta) = res else {
            host_out.clear();
            return Ok((None, false, false));
        };
        if let Some(rg) = checked_rg {
            if !rg.is_empty() && is_protected_normalized_system_path(rg) {
                return Err(-libc::EACCES);
            }
        }
        meta
    };
    if deny_readonly && meta.readonly {
        return Err(-libc::EROFS);
    }
    if meta.can_keep_unmodified || guest_path == host_out.as_slice() {
        return Ok((None, true, meta.in_rootfs));
    }
    if mem_write_cstr(pid, scratch_addr, host_out).is_err() {
        return Ok((None, true, meta.in_rootfs));
    }
    regs_set_arg(cr, arg_idx, scratch_addr);
    Ok((Some(orig_ptr), true, meta.in_rootfs))
}

#[allow(clippy::too_many_arguments)]
fn rewrite_guest_path_arg(
    cfg: &RunnerCfg,
    pid: libc::pid_t,
    cr: &mut CaracalRegs,
    arg_idx: usize,
    orig_ptr: u64,
    guest_path: &[u8],
    dirfd: libc::c_int,
    follow_last: bool,
    scratch_addr: u64,
    deny_readonly: bool,
) -> Result<(Option<u64>, Option<Vec<u8>>), i32> {
    let mut host_path = Vec::new();
    let (orig_opt, has_host) = rewrite_guest_path_arg_into(
        cfg,
        pid,
        cr,
        arg_idx,
        orig_ptr,
        guest_path,
        dirfd,
        follow_last,
        scratch_addr,
        deny_readonly,
        &mut host_path,
    )?;
    Ok((orig_opt, has_host.then_some(host_path)))
}

fn fnv1a_64_bytes(seed: u64, bytes: &[u8]) -> u64 {
    let mut hash = seed;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn unix_sock_alias_paths(rootfs: &[u8], host_sock: &[u8]) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
    let h1 = fnv1a_64_bytes(0xcbf2_9ce4_8422_2325, host_sock);
    let h2 = fnv1a_64_bytes(fnv1a_64_bytes(0x8422_2325_cbf2_9ce4, &[0x01]), host_sock);
    let tag = format!("{h1:016x}{:08x}", h2 & 0xffff_ffff);
    let trimmed = if rootfs.len() > 1 && rootfs.last() == Some(&b'/') {
        &rootfs[..rootfs.len() - 1]
    } else {
        rootfs
    };
    let base = if trimmed == b"/" { &[][..] } else { trimmed };
    let mut alias_dir_host = Vec::with_capacity(base.len() + 3);
    alias_dir_host.extend_from_slice(base);
    alias_dir_host.extend_from_slice(b"/.s");

    let mut alias_host = Vec::with_capacity(alias_dir_host.len() + 1 + tag.len());
    alias_host.extend_from_slice(&alias_dir_host);
    alias_host.push(b'/');
    alias_host.extend_from_slice(tag.as_bytes());

    let mut alias_guest = Vec::with_capacity(4 + tag.len());
    alias_guest.extend_from_slice(b"/.s/");
    alias_guest.extend_from_slice(tag.as_bytes());

    (alias_dir_host, alias_host, alias_guest)
}

fn prepare_long_unix_bind(
    rootfs: &[u8],
    host_sock: &[u8],
    sun_path_len: usize,
) -> Result<(Vec<u8>, Vec<u8>), i32> {
    let parent = match host_sock.iter().rposition(|&b| b == b'/') {
        Some(0) => b"/".as_slice(),
        Some(pos) => &host_sock[..pos],
        None => return Err(-libc::EINVAL),
    };
    let parent_c = CString::new(parent).map_err(|_| -libc::EINVAL)?;
    let mut parent_st = unsafe { std::mem::zeroed::<libc::stat>() };
    if unsafe { libc::stat(parent_c.as_ptr(), &mut parent_st) } != 0 {
        return Err(-mem_io::errno());
    }
    if (parent_st.st_mode & libc::S_IFMT) != libc::S_IFDIR {
        return Err(-libc::ENOTDIR);
    }

    let host_c = CString::new(host_sock).map_err(|_| -libc::EINVAL)?;
    let mut existing_st = unsafe { std::mem::zeroed::<libc::stat>() };
    if unsafe { libc::lstat(host_c.as_ptr(), &mut existing_st) } == 0 {
        return Err(-libc::EADDRINUSE);
    }
    let lerr = mem_io::errno();
    if lerr != libc::ENOENT {
        return Err(-lerr);
    }

    let (alias_dir_host, alias_host, alias_guest) = unix_sock_alias_paths(rootfs, host_sock);
    if alias_host.len() >= sun_path_len {
        return Err(-libc::ENAMETOOLONG);
    }
    let alias_dir_c = CString::new(alias_dir_host).map_err(|_| -libc::EINVAL)?;
    if unsafe { libc::mkdir(alias_dir_c.as_ptr(), 0o777) } != 0 {
        let merr = mem_io::errno();
        if merr != libc::EEXIST {
            return Err(-merr);
        }
    }
    let alias_host_c = CString::new(alias_host.as_slice()).map_err(|_| -libc::EINVAL)?;
    if unsafe { libc::unlink(alias_host_c.as_ptr()) } != 0 {
        let uerr = mem_io::errno();
        if uerr != libc::ENOENT {
            return Err(-uerr);
        }
    }
    Ok((alias_host, alias_guest))
}

fn resolve_long_unix_connect_err(host_sock: &[u8]) -> i32 {
    let Ok(host_c) = CString::new(host_sock) else {
        return -libc::EINVAL;
    };
    let mut st = unsafe { std::mem::zeroed::<libc::stat>() };
    if unsafe { libc::lstat(host_c.as_ptr(), &mut st) } < 0 {
        -mem_io::errno()
    } else {
        -libc::ECONNREFUSED
    }
}

fn handle_emulate_ret(ps: &mut ProcState, cr: &mut CaracalRegs, ret: i64) {
    ps.pend = Pend::EmuRet;
    ps.emu_ret = ret;
    let _ = regs_skip_syscall(ps.pid, cr);
}

fn handle_execve(
    cfg: &RunnerCfg,
    ps: &mut ProcState,
    cr: &mut CaracalRegs,
    is_execveat: bool,
    exe_lookup: &dyn Fn(libc::pid_t) -> Option<Vec<u8>>,
) {
    let dirfd = if is_execveat {
        regs_get_arg(cr, 0) as libc::c_int
    } else {
        libc::AT_FDCWD
    };
    let path_ptr = regs_get_arg(cr, usize::from(is_execveat));
    let argv_ptr = regs_get_arg(cr, if is_execveat { 2 } else { 1 });
    let envp_ptr = regs_get_arg(cr, if is_execveat { 3 } else { 2 });
    let flags = if is_execveat {
        regs_get_arg(cr, 4) as libc::c_int
    } else {
        0
    };

    let raw_guest_path = match mem_read_cstr(ps.pid, path_ptr, PATH_MAX) {
        Ok(p) => p,
        Err(_) => {
            handle_emulate_ret(ps, cr, -(libc::EFAULT as i64));
            return;
        }
    };

    // Allow our own direct redirect to the loader.
    if raw_guest_path == cfg.loader_path {
        ps.in_exec_redirect = true;
        return;
    }

    let guest_path = if let Some(target_pid) = parse_proc_exe_target_pid(&raw_guest_path, ps.pid) {
        if target_pid == ps.pid && !ps.guest_exe.is_empty() {
            ps.guest_exe.clone()
        } else if let Some(exe) = exe_lookup(target_pid).filter(|e| !e.is_empty()) {
            exe
        } else {
            raw_guest_path
        }
    } else {
        raw_guest_path
    };

    let follow = (flags & libc::AT_SYMLINK_NOFOLLOW) == 0;
    let mut host_exec = Vec::new();
    let mut resolved_exec = Vec::new();
    if let Err(e) = cfg.lock_paths().guest_to_host_with_resolved_into(
        ps.pid,
        dirfd,
        &guest_path,
        follow,
        &mut host_exec,
        Some(&mut resolved_exec),
    ) {
        handle_emulate_ret(ps, cr, e as i64);
        return;
    }

    if let Err(e) = access_exists(&host_exec) {
        handle_emulate_ret(ps, cr, e as i64);
        return;
    }

    // Read original argv pointers/strings in page-clamped batches.
    let mut orig_argv: Vec<Vec<u8>> = Vec::new();
    if argv_ptr != 0 {
        const ARGV_BATCH_WORDS: usize = 32;
        let max_args = MAX_EXEC_ARGS - 8;
        let mut ptr_buf = [0u8; ARGV_BATCH_WORDS * 8];
        let mut idx = 0usize;
        'argv_loop: while idx < max_args {
            let cur_addr = argv_ptr + (idx as u64) * 8;
            let page_rem = 4096usize - (cur_addr as usize & 4095usize);
            let max_words = (max_args - idx).min(ARGV_BATCH_WORDS).min(page_rem / 8);
            let batch_bytes = max_words.max(1) * 8;
            let n_words = if max_words >= 1
                && mem_read(ps.pid, cur_addr, &mut ptr_buf[..batch_bytes]).is_ok()
            {
                max_words
            } else {
                if let Err(e) = mem_read(ps.pid, cur_addr, &mut ptr_buf[..8]) {
                    handle_emulate_ret(ps, cr, e as i64);
                    return;
                }
                1
            };
            for w in 0..n_words {
                let off = w * 8;
                let ap =
                    u64::from_ne_bytes(ptr_buf[off..off + 8].try_into().expect("8-byte argv slot"));
                if ap == 0 {
                    break 'argv_loop;
                }
                match mem_read_cstr(ps.pid, ap, MAX_EXEC_SCRATCH) {
                    Ok(s) => orig_argv.push(s),
                    Err(e) => {
                        let ret = if e == -libc::ENAMETOOLONG {
                            -(libc::E2BIG as i64)
                        } else {
                            e as i64
                        };
                        handle_emulate_ret(ps, cr, ret);
                        return;
                    }
                }
                idx += 1;
            }
        }
    }

    // Handle #! scripts up to MAX_SHEBANG_DEPTH levels and read ELF PT_INTERP in one pass.
    let mut cur_guest = guest_path;
    let mut cur_host = host_exec;
    let mut cur_resolved = resolved_exec;
    let mut extra_args: Vec<Vec<u8>> = Vec::new();
    let mut depth = 0usize;
    let mut guest_interp = Vec::new();

    loop {
        match inspect_exec_target(&cur_host) {
            Ok(ExecTarget::Elf(interp)) => {
                guest_interp = interp;
                break;
            }
            Ok(ExecTarget::Shebang(interp, opt))
                if depth < MAX_SHEBANG_DEPTH && extra_args.len() + 3 < MAX_SHEBANG_DEPTH * 2 =>
            {
                let mut interp_host = Vec::new();
                let mut interp_resolved = Vec::new();
                if cfg
                    .lock_paths()
                    .guest_to_host_with_resolved_into(
                        ps.pid,
                        libc::AT_FDCWD,
                        &interp,
                        true,
                        &mut interp_host,
                        Some(&mut interp_resolved),
                    )
                    .is_err()
                {
                    handle_emulate_ret(ps, cr, -(libc::ENOENT as i64));
                    return;
                }
                // Keep script path as the last argument before original argv[1..].
                extra_args.push(interp.clone());
                if let Some(o) = opt {
                    extra_args.push(o);
                }
                extra_args.push(cur_guest);
                cur_guest = interp;
                cur_host = interp_host;
                cur_resolved = interp_resolved;
                depth += 1;
            }
            Ok(ExecTarget::Shebang(_, _)) => {
                // Reached max shebang depth; validate final target as ELF.
                break;
            }
            Err(_) => {
                handle_emulate_ret(ps, cr, -(libc::ENOEXEC as i64));
                return;
            }
        }
    }
    if !guest_interp.is_empty() {
        let host_interp =
            cfg.lock_paths()
                .guest_to_host(ps.pid, libc::AT_FDCWD, &guest_interp, true);
        let ok = host_interp.as_ref().is_ok_and(|p| access_exists(p).is_ok());
        if !ok {
            if cfg.verbose {
                safe_eprintln!(
                    "caracal-tracebox: missing PT_INTERP {} -> {}",
                    String::from_utf8_lossy(&guest_interp),
                    host_interp
                        .as_deref()
                        .map(|p| String::from_utf8_lossy(p).into_owned())
                        .unwrap_or_default()
                );
            }
            handle_emulate_ret(ps, cr, -(libc::ENOENT as i64));
            return;
        }
    }

    // Construct new argv: [CARACAL_LOAD, abs_guest_exec, guest_interp, ...final_argv...].
    // Passing guest paths lets libcaracal_loader.so open them cleanly through
    // our own seccomp path translator without double-prefixing rootfs.
    let abs_guest_exec = cur_resolved;
    let mut final_argv: Vec<&[u8]> = Vec::with_capacity(orig_argv.len() + extra_args.len() + 4);
    final_argv.push(b"CARACAL_LOAD");
    final_argv.push(&abs_guest_exec);
    final_argv.push(&guest_interp);
    if !extra_args.is_empty() {
        for a in &extra_args {
            if final_argv.len() >= MAX_EXEC_ARGS - 1 {
                break;
            }
            final_argv.push(a);
        }
        for a in orig_argv.iter().skip(1) {
            if final_argv.len() >= MAX_EXEC_ARGS - 1 {
                break;
            }
            final_argv.push(a);
        }
    } else if !orig_argv.is_empty() {
        for a in &orig_argv {
            if final_argv.len() >= MAX_EXEC_ARGS - 1 {
                break;
            }
            final_argv.push(a);
        }
    } else {
        final_argv.push(&cur_guest);
    }

    // Compute total scratch bytes needed below tracee SP.
    let ptrs_bytes = (final_argv.len() + 1) * 8;
    let loader_len = cfg.loader_path.len() + 1;
    let mut strs_bytes = loader_len;
    for a in &final_argv {
        strs_bytes += a.len() + 1;
    }
    let total = (ptrs_bytes + strs_bytes + 15) & !15usize;
    if total > MAX_EXEC_SCRATCH {
        handle_emulate_ret(ps, cr, -(libc::E2BIG as i64));
        return;
    }

    let scratch = regs_get_sp(cr)
        .wrapping_sub(total as u64)
        .wrapping_sub(1024)
        & !15u64;
    let mut blob = vec![0u8; total];
    let mut off = ptrs_bytes;
    let loader_remote = scratch + off as u64;
    blob[off..off + cfg.loader_path.len()].copy_from_slice(&cfg.loader_path);
    off += loader_len;

    for (i, a) in final_argv.iter().enumerate() {
        let ptr_val = (scratch + off as u64).to_ne_bytes();
        blob[i * 8..(i + 1) * 8].copy_from_slice(&ptr_val);
        blob[off..off + a.len()].copy_from_slice(a);
        off += a.len() + 1;
    }
    // Trailing NULL pointer is already zeroed.

    if let Err(e) = mem_write(ps.pid, scratch, &blob) {
        handle_emulate_ret(ps, cr, e as i64);
        return;
    }

    ps.pending_guest_exe = Some(abs_guest_exec);
    ps.in_exec_redirect = true;

    // Rewrite to execve(loader_path, new_argv, envp).
    regs_set_nr(cr, libc::SYS_execve as u64);
    regs_set_arg(cr, 0, loader_remote);
    regs_set_arg(cr, 1, scratch);
    regs_set_arg(cr, 2, envp_ptr);
    let _ = regs_set(ps.pid, cr);
}

fn handle_readlink_proc_exe_bytes(
    ps: &mut ProcState,
    cr: &mut CaracalRegs,
    buf_addr: u64,
    buf_len: u64,
    guest_exe: &[u8],
) -> bool {
    if guest_exe.is_empty() {
        return false;
    }
    let copy_len = guest_exe.len().min(buf_len as usize);
    if mem_write(ps.pid, buf_addr, &guest_exe[..copy_len]).is_err() {
        handle_emulate_ret(ps, cr, -(libc::EFAULT as i64));
    } else {
        handle_emulate_ret(ps, cr, copy_len as i64);
    }
    true
}

fn parse_proc_exe_target_pid(path: &[u8], self_pid: libc::pid_t) -> Option<libc::pid_t> {
    if path == b"/proc/self/exe" || path == b"/proc/thread-self/exe" {
        return Some(self_pid);
    }
    let rest = path.strip_prefix(b"/proc/")?.strip_suffix(b"/exe")?;
    if rest.is_empty() || !rest.iter().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut val = 0i64;
    for &b in rest {
        val = val.checked_mul(10)?.checked_add(i64::from(b - b'0'))?;
        if val > i64::from(i32::MAX) {
            return None;
        }
    }
    libc::pid_t::try_from(val).ok().filter(|&p| p > 0)
}

fn parse_pid_field_bytes(bytes: &[u8]) -> Option<libc::pid_t> {
    let mut i = 0usize;
    while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    let start = i;
    let mut val = 0i64;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        val = val
            .checked_mul(10)?
            .checked_add(i64::from(bytes[i] - b'0'))?;
        if val > i64::from(i32::MAX) {
            return None;
        }
        i += 1;
    }
    if i == start || val <= 0 {
        return None;
    }
    libc::pid_t::try_from(val).ok()
}

fn parse_proc_status_tgid_ppid_bytes(buf: &[u8]) -> (Option<libc::pid_t>, Option<libc::pid_t>) {
    let mut tgid = None;
    let mut ppid = None;
    for line in buf.split(|&b| b == b'\n') {
        if let Some(rest) = line.strip_prefix(b"Tgid:") {
            tgid = parse_pid_field_bytes(rest);
        } else if let Some(rest) = line.strip_prefix(b"PPid:") {
            ppid = parse_pid_field_bytes(rest);
        }
        if tgid.is_some() && ppid.is_some() {
            break;
        }
    }
    (tgid, ppid)
}

fn read_proc_status_tgid_ppid(pid: libc::pid_t) -> (Option<libc::pid_t>, Option<libc::pid_t>) {
    let mut p = [0u8; 48];
    let prefix = b"/proc/";
    p[..prefix.len()].copy_from_slice(prefix);
    let Some(mut pos) = write_dec_i64(&mut p, prefix.len(), i64::from(pid)) else {
        return (None, None);
    };
    let suffix = b"/status\0";
    if pos + suffix.len() > p.len() {
        return (None, None);
    }
    p[pos..pos + suffix.len()].copy_from_slice(suffix);
    pos += suffix.len();
    let fd = unsafe { libc::open(p[..pos].as_ptr().cast(), libc::O_RDONLY | libc::O_CLOEXEC) };
    if fd < 0 {
        return (None, None);
    }
    let mut buf = [0u8; 1024];
    let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
    unsafe {
        libc::close(fd);
    }
    if n <= 0 {
        return (None, None);
    }
    parse_proc_status_tgid_ppid_bytes(&buf[..n as usize])
}

fn rewind_sigsys_enter_regs(cr: &mut CaracalRegs) {
    let orig_nr = regs_get_nr(cr);
    regs_set_nr(cr, orig_nr);
    regs_rewind_syscall(cr);
}

fn handle_mmap_anon_exec_enter(ps: &mut ProcState, cr: &mut CaracalRegs) {
    let len = regs_get_arg(cr, 1);
    let prot = regs_get_arg(cr, 2);
    let flags = regs_get_arg(cr, 3);
    let fd = regs_get_arg(cr, 4) as libc::c_int;
    let off = regs_get_arg(cr, 5);

    if (prot & (libc::PROT_EXEC as u64)) == 0
        || (flags & (libc::MAP_ANONYMOUS as u64)) != 0
        || fd < 0
    {
        return;
    }

    let mut procfd_buf = [0u8; 48];
    let Some(procfd_len) = format_proc_fd_cstr(ps.pid, fd, &mut procfd_buf) else {
        return;
    };
    let procfd_ptr = procfd_buf[..procfd_len].as_ptr().cast();
    let mut target_buf = [0u8; PATH_MAX];
    let n = unsafe {
        libc::readlink(
            procfd_ptr,
            target_buf.as_mut_ptr().cast(),
            target_buf.len() - 1,
        )
    };
    if n <= 0 {
        return;
    }
    let target = &target_buf[..n as usize];
    if !target.starts_with(b"/") || target.starts_with(b"/memfd:") {
        return;
    }
    let dup_fd = unsafe { libc::open(procfd_ptr, libc::O_RDONLY | libc::O_CLOEXEC) };
    if dup_fd < 0 {
        return;
    }

    ps.close_mmap_fd();
    ps.saved_regs = *cr;
    ps.mmap_fd_copy = dup_fd;
    ps.mmap_off = off;
    ps.mmap_len = len;
    ps.mmap_orig_prot = prot;
    ps.pend = Pend::MmapExecExit;

    // Map as RW anonymous first so pages are never simultaneously W+X.
    regs_set_arg(cr, 2, (libc::PROT_READ | libc::PROT_WRITE) as u64);
    regs_set_arg(cr, 3, flags | (libc::MAP_ANONYMOUS as u64));
    regs_set_arg(cr, 4, u64::MAX);
    regs_set_arg(cr, 5, 0);
    let _ = regs_set(ps.pid, cr);
}

fn populate_and_protect_mmap(cfg: &RunnerCfg, ps: &mut ProcState, cr: &mut CaracalRegs) -> bool {
    let mapped = regs_get_ret(cr);
    let fd = ps.mmap_fd_copy;
    ps.mmap_fd_copy = -1;

    if mapped < 0 && mapped > -4096 {
        if fd >= 0 {
            unsafe {
                libc::close(fd);
            }
        }
        ps.pend = Pend::None;
        return false;
    }

    let pg = host_page_size();
    let aligned_len = align_up_u64(ps.mmap_len, pg);

    if fd >= 0 {
        let mut copied_via_mmap = false;
        let mut st = unsafe { std::mem::zeroed::<libc::stat>() };
        if unsafe { libc::fstat(fd, &mut st) } == 0
            && (st.st_mode & libc::S_IFMT) == libc::S_IFREG
            && st.st_size >= 0
            && ps.mmap_off.is_multiple_of(pg)
        {
            let file_rem = (st.st_size as u64).saturating_sub(ps.mmap_off);
            let copy_len = ps.mmap_len.min(file_rem) as usize;
            copied_via_mmap = cfg
                .exec_mmap_cache
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .copy_into_tracee(ps.pid, mapped as u64, fd, &st, ps.mmap_off, copy_len);
        }
        if !copied_via_mmap {
            let mut chunk = [0u8; 32768];
            let mut done = 0u64;
            while done < ps.mmap_len {
                let want = (ps.mmap_len - done).min(chunk.len() as u64) as usize;
                let n = unsafe {
                    libc::pread(
                        fd,
                        chunk.as_mut_ptr().cast(),
                        want,
                        (ps.mmap_off + done) as libc::off_t,
                    )
                };
                if n <= 0 {
                    break;
                }
                if mem_write(ps.pid, (mapped as u64) + done, &chunk[..n as usize]).is_err() {
                    break;
                }
                done += n as u64;
            }
        }
        unsafe {
            libc::close(fd);
        }
    }

    // Inject mprotect(mapped, aligned_len, orig_prot) by rewinding syscall PC.
    ps.mmap_mapped_addr = mapped as u64;
    ps.pend = Pend::MmapMprotectEnter;
    regs_rewind_syscall(cr);
    regs_set_nr(cr, libc::SYS_mprotect as u64);
    regs_set_arg(cr, 0, mapped as u64);
    regs_set_arg(cr, 1, aligned_len);
    regs_set_arg(cr, 2, ps.mmap_orig_prot);
    regs_set_arg(cr, 3, u64::from(seccomp::CARACAL_ANON_MPROTECT_MAGIC));
    let _ = regs_set(ps.pid, cr);
    true // resume with PTRACE_SYSCALL (will stop at mprotect entry, then exit)
}

fn maps_file_needs_anon_mprotect(pid: libc::pid_t, start: u64, end: u64) -> bool {
    use std::io::BufRead;
    let Ok(file) = std::fs::File::open(format!("/proc/{pid}/maps")) else {
        return false;
    };
    let mut reader = std::io::BufReader::new(file);
    let mut line = String::with_capacity(192);
    let mut saw_private_path = false;
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let mut parts = line.split_whitespace();
        let (Some(range), Some(perms)) = (parts.next(), parts.next()) else {
            continue;
        };
        let Some((lo_s, hi_s)) = range.split_once('-') else {
            continue;
        };
        let (Ok(vma_start), Ok(vma_end)) =
            (u64::from_str_radix(lo_s, 16), u64::from_str_radix(hi_s, 16))
        else {
            continue;
        };
        if vma_start >= end {
            break;
        }
        if vma_end <= start {
            continue;
        }
        if perms.as_bytes().get(3) != Some(&b'p') {
            return false;
        }
        let _ = parts.next();
        let _ = parts.next();
        let _ = parts.next();
        if parts.next().is_some_and(|path| path.starts_with('/')) {
            saw_private_path = true;
        }
    }
    saw_private_path
}

#[cfg(test)]
fn parse_maps_needs_anon_mprotect(maps_text: &str, start: u64, end: u64) -> bool {
    let mut saw_private_path = false;
    for line in maps_text.lines() {
        let mut parts = line.split_whitespace();
        let (Some(range), Some(perms)) = (parts.next(), parts.next()) else {
            continue;
        };
        let Some((lo_s, hi_s)) = range.split_once('-') else {
            continue;
        };
        let (Ok(vma_start), Ok(vma_end)) =
            (u64::from_str_radix(lo_s, 16), u64::from_str_radix(hi_s, 16))
        else {
            continue;
        };
        if vma_start >= end {
            break;
        }
        if vma_end <= start {
            continue;
        }
        if perms.as_bytes().get(3) != Some(&b'p') {
            return false;
        }
        // Skip offset, dev, inode to inspect optional pathname.
        let _ = parts.next();
        let _ = parts.next();
        let _ = parts.next();
        if let Some(path) = parts.next() {
            if path.starts_with('/') {
                saw_private_path = true;
            }
        }
    }
    saw_private_path
}

fn handle_mprotect_anon_exec_enter(ps: &mut ProcState, cr: &mut CaracalRegs) {
    const MAX_ANON_MPROTECT_LEN: u64 = 64 * 1024 * 1024;
    let addr = regs_get_arg(cr, 0);
    let len = regs_get_arg(cr, 1);
    let prot = regs_get_arg(cr, 2);

    if (prot & (libc::PROT_EXEC as u64)) == 0 || len == 0 || len > MAX_ANON_MPROTECT_LEN {
        return;
    }
    let pg = host_page_size();
    let start = addr & !(pg - 1);
    let end = align_up_u64(addr.saturating_add(len), pg);
    let aligned_len = end.saturating_sub(start);
    if aligned_len == 0 || aligned_len > MAX_ANON_MPROTECT_LEN {
        return;
    }
    if !maps_file_needs_anon_mprotect(ps.pid, start, end) {
        return;
    }
    let mut saved = vec![0u8; aligned_len as usize];
    if mem_read(ps.pid, start, &mut saved).is_err() {
        return;
    }

    ps.saved_regs = *cr;
    ps.mmap_off = start;
    ps.mmap_len = aligned_len;
    ps.mmap_orig_prot = prot;
    ps.mprotect_saved_bytes = saved;
    ps.pend = Pend::MprotectAnonCopyExit;

    regs_set_nr(cr, libc::SYS_mmap as u64);
    regs_set_arg(cr, 0, start);
    regs_set_arg(cr, 1, aligned_len);
    regs_set_arg(cr, 2, (libc::PROT_READ | libc::PROT_WRITE) as u64);
    regs_set_arg(
        cr,
        3,
        (libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_FIXED) as u64,
    );
    regs_set_arg(cr, 4, u64::MAX);
    regs_set_arg(cr, 5, 0);
    let _ = regs_set(ps.pid, cr);
}

fn finish_mprotect_anon_copy(ps: &mut ProcState, cr: &mut CaracalRegs) -> bool {
    let mapped = regs_get_ret(cr);
    let saved = std::mem::take(&mut ps.mprotect_saved_bytes);
    if mapped < 0 && mapped > -4096 {
        *cr = ps.saved_regs;
        regs_set_ret(cr, mapped);
        let _ = regs_set(ps.pid, cr);
        return false;
    }
    let _ = mem_write(ps.pid, ps.mmap_off, &saved);
    regs_rewind_syscall(cr);
    regs_set_nr(cr, libc::SYS_mprotect as u64);
    regs_set_arg(cr, 0, ps.mmap_off);
    regs_set_arg(cr, 1, ps.mmap_len);
    regs_set_arg(cr, 2, ps.mmap_orig_prot);
    regs_set_arg(cr, 3, u64::from(seccomp::CARACAL_ANON_MPROTECT_MAGIC));
    ps.pend = Pend::MprotectAnonFinalEnter;
    let _ = regs_set(ps.pid, cr);
    true
}

fn handle_sysv_syscall(
    cfg: &RunnerCfg,
    ps: &mut ProcState,
    cr: &mut CaracalRegs,
    nr: libc::c_long,
    from_sigsys: bool,
) -> bool {
    let finish_imm = |ps: &mut ProcState, cr: &mut CaracalRegs, ret: i64| -> bool {
        if from_sigsys {
            regs_set_ret(cr, ret);
            let _ = regs_set(ps.pid, cr);
            false
        } else {
            handle_emulate_ret(ps, cr, ret);
            true
        }
    };

    match nr {
        sysv_ipc::SYS_SHMGET => {
            let key = regs_get_arg(cr, 0) as i32;
            let size = regs_get_arg(cr, 1) as usize;
            let shmflg = regs_get_arg(cr, 2) as i32;
            let ret = {
                let paths = cfg.lock_paths();
                cfg.sysv_ipc.shmget(ps.pid, &paths, key, size, shmflg)
            };
            finish_imm(ps, cr, ret)
        }
        sysv_ipc::SYS_SHMCTL => {
            let shmid = regs_get_arg(cr, 0) as i32;
            let cmd = regs_get_arg(cr, 1) as i32;
            let buf = regs_get_arg(cr, 2);
            let (uid, gid) = if cfg.cred.enabled {
                (cfg.cred.uid, cfg.cred.gid)
            } else {
                (cfg.host_uid, cfg.host_gid)
            };
            let ret = {
                let paths = cfg.lock_paths();
                cfg.sysv_ipc
                    .shmctl(ps.pid, &paths, shmid, cmd, buf, uid, gid)
            };
            finish_imm(ps, cr, ret)
        }
        sysv_ipc::SYS_SHMAT => {
            let shmid = regs_get_arg(cr, 0) as i32;
            let shmaddr = regs_get_arg(cr, 1);
            let shmflg = regs_get_arg(cr, 2) as i32;
            let prep = {
                let paths = cfg.lock_paths();
                cfg.sysv_ipc.prepare_shmat(ps.pid, &paths, shmid, shmflg)
            };
            let (host_path, size, prot) = match prep {
                Ok(v) => v,
                Err(e) => return finish_imm(ps, cr, -(e as i64)),
            };
            let scratch = regs_get_sp(cr).wrapping_sub(8192) & !15u64;
            if mem_write_cstr(ps.pid, scratch, &host_path).is_err() {
                return finish_imm(ps, cr, -(libc::EFAULT as i64));
            }
            ps.saved_regs = *cr;
            ps.shmat_shmid = shmid;
            ps.shmat_size = size;
            ps.shmat_prot = prot;
            ps.shmat_flags = shmflg;
            ps.shmat_shmaddr = shmaddr;
            ps.shmat_fd = -1;
            ps.shmat_mapped_addr = 0;
            if from_sigsys {
                ps.pend = Pend::ShmatOpenSeccomp;
                regs_rewind_syscall(cr);
            } else {
                ps.pend = Pend::ShmatOpenExit;
            }
            regs_set_nr(cr, libc::SYS_openat as u64);
            regs_set_arg(cr, 0, libc::AT_FDCWD as i64 as u64);
            regs_set_arg(cr, 1, scratch);
            regs_set_arg(cr, 2, (libc::O_RDWR | libc::O_CLOEXEC) as u64);
            regs_set_arg(cr, 3, 0);
            let _ = regs_set(ps.pid, cr);
            !from_sigsys
        }
        sysv_ipc::SYS_SHMDT => {
            let addr = regs_get_arg(cr, 0);
            let Some((_shmid, size)) = cfg.sysv_ipc.lookup_shmdt(ps.tgid, addr) else {
                return finish_imm(ps, cr, -(libc::EINVAL as i64));
            };
            ps.saved_regs = *cr;
            ps.shmdt_addr = addr;
            if from_sigsys {
                ps.pend = Pend::ShmdtEnter;
                regs_rewind_syscall(cr);
            } else {
                ps.pend = Pend::ShmdtExit;
            }
            regs_set_nr(cr, libc::SYS_munmap as u64);
            regs_set_arg(cr, 0, addr);
            regs_set_arg(cr, 1, size as u64);
            let _ = regs_set(ps.pid, cr);
            true
        }
        sysv_ipc::SYS_SEMGET => {
            let key = regs_get_arg(cr, 0) as i32;
            let nsems = regs_get_arg(cr, 1) as i32;
            let semflg = regs_get_arg(cr, 2) as i32;
            let ret = {
                let paths = cfg.lock_paths();
                cfg.sysv_ipc.semget(ps.pid, &paths, key, nsems, semflg)
            };
            finish_imm(ps, cr, ret)
        }
        sysv_ipc::SYS_SEMCTL => {
            let semid = regs_get_arg(cr, 0) as i32;
            let semnum = regs_get_arg(cr, 1) as i32;
            let cmd = regs_get_arg(cr, 2) as i32;
            let arg = regs_get_arg(cr, 3) as usize;
            let (uid, gid) = if cfg.cred.enabled {
                (cfg.cred.uid, cfg.cred.gid)
            } else {
                (cfg.host_uid, cfg.host_gid)
            };
            let ret = {
                let paths = cfg.lock_paths();
                cfg.sysv_ipc
                    .semctl(ps.pid, &paths, semid, semnum, cmd, arg, uid, gid)
            };
            finish_imm(ps, cr, ret)
        }
        sysv_ipc::SYS_SEMOP | sysv_ipc::SYS_SEMTIMEDOP => {
            let semid = regs_get_arg(cr, 0) as i32;
            let sops_addr = regs_get_arg(cr, 1);
            let nsops = regs_get_arg(cr, 2) as usize;
            let timeout_addr = if nr == sysv_ipc::SYS_SEMTIMEDOP {
                regs_get_arg(cr, 3)
            } else {
                0
            };
            let sops = match sysv_ipc::SysvIpcManager::read_semops(ps.pid, sops_addr, nsops) {
                Ok(v) => v,
                Err(e) => return finish_imm(ps, cr, -(e as i64)),
            };
            if sops.is_empty() {
                return finish_imm(ps, cr, 0);
            }
            let deadline = match sysv_ipc::SysvIpcManager::read_sem_timeout(ps.pid, timeout_addr) {
                Ok(v) => v,
                Err(e) => return finish_imm(ps, cr, -(e as i64)),
            };
            let try_res = {
                let paths = cfg.lock_paths();
                cfg.sysv_ipc
                    .try_apply_semops(ps.pid, ps.tgid, &paths, semid, &sops)
            };
            match try_res {
                Ok(true) => return finish_imm(ps, cr, 0),
                Err(e) => return finish_imm(ps, cr, -(e as i64)),
                Ok(false) => {}
            }
            let nonblock = sops
                .iter()
                .any(|op| (i32::from(op.sem_flg) & sysv_ipc::IPC_NOWAIT) != 0);
            if nonblock {
                return finish_imm(ps, cr, -(libc::EAGAIN as i64));
            }
            let scratch_ts = regs_get_sp(cr).wrapping_sub(4096) & !15u64;
            let mut ws = sysv_ipc::SemWaitState {
                semid,
                sops,
                deadline,
                slice_ms: 1,
                scratch_ts_addr: scratch_ts,
            };
            let Some(ts) = ws.next_timespec() else {
                return finish_imm(ps, cr, -(libc::EAGAIN as i64));
            };
            let ts_bytes = unsafe {
                std::slice::from_raw_parts(
                    (&ts as *const libc::timespec).cast::<u8>(),
                    size_of::<libc::timespec>(),
                )
            };
            if mem_write(ps.pid, scratch_ts, ts_bytes).is_err() {
                return finish_imm(ps, cr, -(libc::EFAULT as i64));
            }
            ps.saved_regs = *cr;
            ps.sem_wait = Some(ws);
            if from_sigsys {
                ps.pend = Pend::SemWaitEnter;
                regs_rewind_syscall(cr);
            } else {
                ps.pend = Pend::SemWaitExit;
            }
            regs_set_nr(cr, libc::SYS_clock_nanosleep as u64);
            regs_set_arg(cr, 0, libc::CLOCK_MONOTONIC as u64);
            regs_set_arg(cr, 1, 0);
            regs_set_arg(cr, 2, scratch_ts);
            regs_set_arg(cr, 3, 0);
            let _ = regs_set(ps.pid, cr);
            true
        }
        _ => false,
    }
}

fn handle_seccomp_stop(
    cfg: &RunnerCfg,
    ps: &mut ProcState,
    exe_lookup: &dyn Fn(libc::pid_t) -> Option<Vec<u8>>,
) -> libc::c_long {
    let mut cr = CaracalRegs::default();
    if regs_get(ps.pid, &mut cr).is_err() {
        return -1;
    }
    let nr = regs_get_nr(&cr) as libc::c_long;
    if ps.pend == Pend::ShmatOpenSeccomp {
        ps.pend = Pend::ShmatOpenExit;
        return nr;
    }
    handle_seccomp_stop_inner(cfg, ps, cr, nr, exe_lookup);
    if ps.pend == Pend::None && ps.sigsys_restore_regs.is_some() {
        ps.pend = Pend::SigsysRestore;
    }
    nr
}

fn handle_seccomp_stop_inner(
    cfg: &RunnerCfg,
    ps: &mut ProcState,
    mut cr: CaracalRegs,
    nr: libc::c_long,
    exe_lookup: &dyn Fn(libc::pid_t) -> Option<Vec<u8>>,
) {
    if matches!(
        ps.pend,
        Pend::MmapMprotectEnter
            | Pend::MmapMprotectExit
            | Pend::MprotectAnonFinalEnter
            | Pend::MprotectAnonFinalExit
    ) {
        return;
    }

    // Node 24 / V8 on 39-bit ARM64 Android kernels passes an EmptyBackingStoreBuffer
    // pointer >= 0x80_0000_0000 with count == 0, which the kernel rejects with -EFAULT.
    // Rewriting buf to NULL makes write(fd, NULL, 0) return 0 cleanly.
    #[cfg(all(target_os = "android", target_arch = "aarch64"))]
    if nr == libc::SYS_write && regs_get_arg(&cr, 2) == 0 && regs_get_arg(&cr, 1) >= 0x80_0000_0000
    {
        regs_set_arg(&mut cr, 1, 0);
        let _ = regs_set(ps.pid, &cr);
        return;
    }

    let scratch = regs_get_sp(&cr).wrapping_sub(4096) & !15u64;
    let scratch2 = scratch.wrapping_sub(4096) & !15u64;

    if nr == libc::SYS_execve {
        handle_execve(cfg, ps, &mut cr, false, exe_lookup);
        return;
    }
    if nr == libc::SYS_execveat {
        handle_execve(cfg, ps, &mut cr, true, exe_lookup);
        return;
    }

    if cfg.anon_exec && nr == libc::SYS_mmap {
        handle_mmap_anon_exec_enter(ps, &mut cr);
        return;
    }
    if cfg.anon_exec && nr == libc::SYS_mprotect {
        handle_mprotect_anon_exec_enter(ps, &mut cr);
        return;
    }

    if sysv_ipc::SysvIpcManager::is_sysv_syscall(nr) {
        let _ = handle_sysv_syscall(cfg, ps, &mut cr, nr, false);
        return;
    }

    if nr == libc::SYS_ioctl {
        let fd = regs_get_arg(&cr, 0) as libc::c_int;
        let cmd = regs_get_arg(&cr, 1) as u32;
        let arg = regs_get_arg(&cr, 2);
        if let Some(ret) = cfg.v4l2.handle_ioctl(ps.pid, fd, cmd, arg) {
            handle_emulate_ret(ps, &mut cr, ret);
        }
        return;
    }

    if cfg!(target_os = "android") && nr == libc::SYS_fchmod {
        let fd = regs_get_arg(&cr, 0) as libc::c_int;
        if is_android_devpts_fd(ps.pid, fd) {
            handle_emulate_ret(ps, &mut cr, 0);
        }
        return;
    }

    if nr == libc::SYS_prctl
        && regs_get_arg(&cr, 0) == libc::PR_SET_DUMPABLE as u64
        && regs_get_arg(&cr, 1) == 0
    {
        handle_emulate_ret(ps, &mut cr, 0);
        return;
    }

    if cfg.cred.enabled {
        match nr {
            libc::SYS_getuid | libc::SYS_geteuid => {
                handle_emulate_ret(ps, &mut cr, cfg.cred.uid as i64);
                return;
            }
            libc::SYS_getgid | libc::SYS_getegid => {
                handle_emulate_ret(ps, &mut cr, cfg.cred.gid as i64);
                return;
            }
            libc::SYS_getresuid => {
                let uid_bytes = cfg.cred.uid.to_ne_bytes();
                for idx in 0..3 {
                    let a = regs_get_arg(&cr, idx);
                    if a != 0 {
                        let _ = mem_write(ps.pid, a, &uid_bytes);
                    }
                }
                handle_emulate_ret(ps, &mut cr, 0);
                return;
            }
            libc::SYS_getresgid => {
                let gid_bytes = cfg.cred.gid.to_ne_bytes();
                for idx in 0..3 {
                    let a = regs_get_arg(&cr, idx);
                    if a != 0 {
                        let _ = mem_write(ps.pid, a, &gid_bytes);
                    }
                }
                handle_emulate_ret(ps, &mut cr, 0);
                return;
            }
            libc::SYS_getgroups => {
                let sz = regs_get_arg(&cr, 0) as libc::c_int;
                let list = regs_get_arg(&cr, 1);
                let len = cfg.cred.groups.len();
                if sz == 0 {
                    handle_emulate_ret(ps, &mut cr, len as i64);
                    return;
                }
                if sz < 0 || (sz as usize) < len {
                    handle_emulate_ret(ps, &mut cr, -(libc::EINVAL as i64));
                    return;
                }
                if list != 0 {
                    for (idx, &gid) in cfg.cred.groups.iter().enumerate() {
                        let _ = mem_write(ps.pid, list + (idx as u64) * 4, &gid.to_ne_bytes());
                    }
                }
                handle_emulate_ret(ps, &mut cr, len as i64);
                return;
            }
            libc::SYS_setuid
            | libc::SYS_setgid
            | libc::SYS_setreuid
            | libc::SYS_setregid
            | libc::SYS_setresuid
            | libc::SYS_setresgid
            | libc::SYS_setfsuid
            | libc::SYS_setfsgid
            | libc::SYS_setgroups
            | libc::SYS_fchown
            | libc::SYS_capset
            | libc::SYS_capget => {
                let ret = if let Some(r) = sigsys::emulate_cred_set_syscall(
                    cfg.cred.is_fake_root(),
                    cfg.cred.uid,
                    cfg.cred.gid,
                    ps.pid,
                    nr,
                    &cr,
                ) {
                    r
                } else if cfg.cred.is_fake_root() {
                    0
                } else {
                    let own_uid = cfg.cred.uid;
                    let own_gid = cfg.cred.gid;
                    let id_ok = |val: u64, own: u32| {
                        let v = val as u32;
                        v == own || v == u32::MAX
                    };
                    if nr == libc::SYS_fchown
                        && id_ok(regs_get_arg(&cr, 1), own_uid)
                        && id_ok(regs_get_arg(&cr, 2), own_gid)
                    {
                        0
                    } else {
                        -(libc::EPERM as i64)
                    }
                };
                handle_emulate_ret(ps, &mut cr, ret);
                return;
            }
            libc::SYS_fstat => {
                let owner = if cfg.cred.is_fake_root() {
                    (0, 0)
                } else {
                    let fd = regs_get_arg(&cr, 0) as libc::c_int;
                    let mut host_buf = std::mem::take(&mut ps.host_path_buf);
                    let got = readlink_proc_fd_into(ps.pid, fd, &mut host_buf);
                    let owner = virtual_owner_for_host_fd_path(
                        &cfg.cred,
                        &cfg.rootfs_bytes,
                        got.then_some(host_buf.as_slice()),
                    );
                    ps.host_path_buf = host_buf;
                    owner
                };
                if let Some(eff_owner) = effective_stat_owner(cfg, owner) {
                    ps.restore_arg0_idx = None;
                    ps.restore_arg0_val = 0;
                    ps.stat_buf_addr = regs_get_arg(&cr, 1);
                    ps.stat_is_statx = false;
                    ps.stat_nlink = None;
                    ps.stat_owner = Some(eff_owner);
                    ps.pend = Pend::StatFixup;
                }
                return;
            }
            libc::SYS_fchdir => {
                ps.restore_arg0_idx = None;
                ps.restore_arg0_val = 0;
                ps.pend = Pend::ChdirInvalidate;
                return;
            }
            libc::SYS_getsockopt => {
                if regs_get_arg(&cr, 1) == libc::SOL_SOCKET as u64
                    && regs_get_arg(&cr, 2) == libc::SO_PEERCRED as u64
                {
                    ps.peercred_buf_addr = regs_get_arg(&cr, 3);
                    ps.peercred_len_addr = regs_get_arg(&cr, 4);
                    ps.pend = Pend::PeerCred;
                }
                return;
            }
            libc::SYS_setsockopt => {
                if regs_get_arg(&cr, 1) == libc::SOL_SOCKET as u64
                    && regs_get_arg(&cr, 2) == libc::SO_PASSCRED as u64
                {
                    cfg.passcred_seen.store(true, Ordering::Release);
                }
                return;
            }
            libc::SYS_sendmsg => {
                if cfg.cred.uid != cfg.host_uid || cfg.cred.gid != cfg.host_gid {
                    let msg_addr = regs_get_arg(&cr, 1);
                    if msg_addr != 0 {
                        let mut mh_bytes = [0u8; size_of::<libc::msghdr>()];
                        if mem_read(ps.pid, msg_addr, &mut mh_bytes).is_ok() {
                            let mut mh: libc::msghdr = unsafe {
                                std::ptr::read_unaligned(mh_bytes.as_ptr().cast::<libc::msghdr>())
                            };
                            #[allow(clippy::unnecessary_cast)]
                            let ctrl_len = mh.msg_controllen as usize;
                            if !mh.msg_control.is_null()
                                && ctrl_len >= size_of::<libc::cmsghdr>()
                                && ctrl_len <= sysv_ipc::MAX_CTRL_COPY
                            {
                                let mut stack_ctrl = [0u8; 256];
                                let mut heap_ctrl = Vec::new();
                                let ctrl: &mut [u8] = if ctrl_len <= stack_ctrl.len() {
                                    &mut stack_ctrl[..ctrl_len]
                                } else {
                                    heap_ctrl.resize(ctrl_len, 0);
                                    &mut heap_ctrl
                                };
                                if mem_read(ps.pid, mh.msg_control as usize as u64, ctrl).is_ok()
                                    && sysv_ipc::has_scm_credentials(ctrl)
                                    && sysv_ipc::rewrite_cmsg_ucreds(
                                        ctrl,
                                        cfg.cred.uid,
                                        cfg.host_uid,
                                        cfg.cred.gid,
                                        cfg.host_gid,
                                    )
                                {
                                    let hdr_scratch = scratch2;
                                    let ctrl_scratch =
                                        (hdr_scratch.wrapping_sub(ctrl_len as u64)) & !15u64;
                                    mh.msg_control = ctrl_scratch as usize as *mut libc::c_void;
                                    let new_mh_bytes = unsafe {
                                        std::slice::from_raw_parts(
                                            (&mh as *const libc::msghdr).cast::<u8>(),
                                            size_of::<libc::msghdr>(),
                                        )
                                    };
                                    if mem_write(ps.pid, ctrl_scratch, ctrl).is_ok()
                                        && mem_write(ps.pid, hdr_scratch, new_mh_bytes).is_ok()
                                    {
                                        regs_set_arg(&mut cr, 1, hdr_scratch);
                                        let _ = regs_set(ps.pid, &cr);
                                        ps.restore_arg0_idx = Some(1);
                                        ps.restore_arg0_val = msg_addr;
                                        ps.pend = Pend::RestoreOne;
                                    }
                                }
                            }
                        }
                    }
                }
                return;
            }
            libc::SYS_recvmsg => {
                if cfg.passcred_seen.load(Ordering::Acquire)
                    && (cfg.cred.uid != cfg.host_uid || cfg.cred.gid != cfg.host_gid)
                {
                    let msg_addr = regs_get_arg(&cr, 1);
                    if msg_addr != 0 {
                        let mut mh_bytes = [0u8; size_of::<libc::msghdr>()];
                        if mem_read(ps.pid, msg_addr, &mut mh_bytes).is_ok() {
                            let mh: libc::msghdr = unsafe {
                                std::ptr::read_unaligned(mh_bytes.as_ptr().cast::<libc::msghdr>())
                            };
                            #[allow(clippy::unnecessary_cast)]
                            let ctrl_len = mh.msg_controllen as usize;
                            if !mh.msg_control.is_null()
                                && ctrl_len >= size_of::<libc::cmsghdr>()
                                && ctrl_len <= sysv_ipc::MAX_CTRL_COPY
                            {
                                ps.recvmsg_hdr_addr = msg_addr;
                                ps.pend = Pend::RecvmsgCred;
                            }
                        }
                    }
                }
                return;
            }
            _ => {}
        }
    }

    if nr == libc::SYS_getcwd {
        ps.out_buf_addr = regs_get_arg(&cr, 0);
        ps.out_buf_len = regs_get_arg(&cr, 1);
        ps.pend = Pend::Getcwd;
        return;
    }

    if nr == libc::SYS_bind || nr == libc::SYS_connect {
        let addr_ptr = regs_get_arg(&cr, 1);
        let addr_len = regs_get_arg(&cr, 2);
        let sun_path_off = offset_of!(libc::sockaddr_un, sun_path);
        let sun_size = size_of::<libc::sockaddr_un>();
        let sun_path_len = sun_size - sun_path_off;
        if addr_ptr != 0 && addr_len > sun_path_off as u64 {
            let mut sun_in = [0u8; size_of::<libc::sockaddr_un>()];
            let read_len = (addr_len as usize).min(sun_size);
            if mem_read(ps.pid, addr_ptr, &mut sun_in[..read_len]).is_ok() {
                let family = libc::sa_family_t::from_ne_bytes(
                    sun_in[..size_of::<libc::sa_family_t>()]
                        .try_into()
                        .unwrap_or([0; size_of::<libc::sa_family_t>()]),
                );
                // Rewrite filesystem AF_UNIX sockets; skip abstract sockets (sun_path[0] == 0).
                if family == libc::AF_UNIX as libc::sa_family_t && sun_in[sun_path_off] != 0 {
                    let max_bytes = (read_len - sun_path_off).min(sun_path_len - 1);
                    let raw = &sun_in[sun_path_off..sun_path_off + max_bytes];
                    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
                    let guest_sock = &raw[..end];
                    let is_bind = nr == libc::SYS_bind;
                    let follow_last = nr == libc::SYS_connect;
                    let translated = {
                        let paths = cfg.lock_paths();
                        paths
                            .guest_to_host_ex(ps.pid, libc::AT_FDCWD, guest_sock, follow_last)
                            .ok()
                            .map(|(hp, ro)| {
                                let rg = if is_bind && cfg.cred.is_virt_user() {
                                    Some(paths.host_to_guest(&hp))
                                } else {
                                    None
                                };
                                (hp, ro, rg, paths.rootfs.clone())
                            })
                    };
                    if let Some((host_sock, is_ro, resolved_guest, rootfs)) = translated {
                        if is_bind {
                            if is_ro {
                                handle_emulate_ret(ps, &mut cr, -(libc::EROFS as i64));
                                return;
                            }
                            if let Some(rg) = resolved_guest {
                                if is_protected_system_path(&rg) {
                                    handle_emulate_ret(ps, &mut cr, -(libc::EACCES as i64));
                                    return;
                                }
                            }
                        }
                        if guest_sock != host_sock.as_slice() {
                            let (target_sock, bind_alias) = if host_sock.len() >= sun_path_len {
                                if is_bind {
                                    match prepare_long_unix_bind(&rootfs, &host_sock, sun_path_len)
                                    {
                                        Ok((alias_host, alias_guest)) => {
                                            (alias_host.clone(), Some((alias_host, alias_guest)))
                                        }
                                        Err(e) => {
                                            if cfg.verbose {
                                                safe_eprintln!(
                                                    "caracal-tracebox: unix socket alias failed ({}): {} (err={})",
                                                    host_sock.len(),
                                                    String::from_utf8_lossy(&host_sock),
                                                    -e
                                                );
                                            }
                                            handle_emulate_ret(ps, &mut cr, e as i64);
                                            return;
                                        }
                                    }
                                } else {
                                    let err = resolve_long_unix_connect_err(&host_sock);
                                    if cfg.verbose {
                                        safe_eprintln!(
                                            "caracal-tracebox: unix socket connect path too long ({}): {} (err={})",
                                            host_sock.len(),
                                            String::from_utf8_lossy(&host_sock),
                                            -err
                                        );
                                    }
                                    handle_emulate_ret(ps, &mut cr, err as i64);
                                    return;
                                }
                            } else {
                                (host_sock.clone(), None)
                            };
                            let mut sun_out = [0u8; size_of::<libc::sockaddr_un>()];
                            let fam_bytes = (libc::AF_UNIX as libc::sa_family_t).to_ne_bytes();
                            sun_out[..fam_bytes.len()].copy_from_slice(&fam_bytes);
                            sun_out[sun_path_off..sun_path_off + target_sock.len()]
                                .copy_from_slice(&target_sock);
                            let new_len = sun_path_off + target_sock.len() + 1;
                            if mem_write(ps.pid, scratch, &sun_out[..new_len]).is_ok() {
                                regs_set_arg(&mut cr, 1, scratch);
                                regs_set_arg(&mut cr, 2, new_len as u64);
                                let _ = regs_set(ps.pid, &cr);
                                ps.restore_arg0_idx = Some(1);
                                ps.restore_arg0_val = addr_ptr;
                                ps.restore_arg1_idx = Some(2);
                                ps.restore_arg1_val = addr_len;
                                if let Some((alias_host, alias_guest)) = bind_alias {
                                    ps.bind_alias_link_host = host_sock;
                                    ps.bind_alias_target_guest = alias_guest;
                                    ps.bind_alias_sock_host = alias_host;
                                    ps.pend = Pend::BindAlias;
                                } else {
                                    ps.pend = Pend::RestoreTwo;
                                }
                            }
                        }
                    }
                }
            }
        }
        return;
    }

    let is_readlink = nr == libc::SYS_readlinkat || {
        #[cfg(target_arch = "x86_64")]
        {
            nr == libc::SYS_readlink
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            false
        }
    };
    if is_readlink {
        let is_at = nr == libc::SYS_readlinkat;
        let dirfd = if is_at {
            regs_get_arg(&cr, 0) as libc::c_int
        } else {
            libc::AT_FDCWD
        };
        let p_idx = usize::from(is_at);
        let b_idx = if is_at { 2 } else { 1 };
        let l_idx = if is_at { 3 } else { 2 };
        let orig_ptr = regs_get_arg(&cr, p_idx);
        let mut guest_buf = std::mem::take(&mut ps.guest_path_buf);
        let mut host_buf = std::mem::take(&mut ps.host_path_buf);
        let has_gp =
            orig_ptr != 0 && mem_read_cstr_into(ps.pid, orig_ptr, PATH_MAX, &mut guest_buf).is_ok();
        if has_gp {
            if let Some(target_pid) = parse_proc_exe_target_pid(&guest_buf, ps.pid) {
                let buf_addr = regs_get_arg(&cr, b_idx);
                let buf_len = regs_get_arg(&cr, l_idx);
                if target_pid == ps.pid {
                    let exe = std::mem::take(&mut ps.guest_exe);
                    let handled =
                        handle_readlink_proc_exe_bytes(ps, &mut cr, buf_addr, buf_len, &exe);
                    ps.guest_exe = exe;
                    if handled {
                        ps.guest_path_buf = guest_buf;
                        ps.host_path_buf = host_buf;
                        return;
                    }
                } else if let Some(exe) = exe_lookup(target_pid) {
                    if handle_readlink_proc_exe_bytes(ps, &mut cr, buf_addr, buf_len, &exe) {
                        ps.guest_path_buf = guest_buf;
                        ps.host_path_buf = host_buf;
                        return;
                    }
                }
            }
            if cfg!(target_os = "android")
                && is_android_selinux_blocked_stat_path(cfg, ps.pid, dirfd, &guest_buf)
            {
                ps.guest_path_buf = guest_buf;
                ps.host_path_buf = host_buf;
                handle_emulate_ret(ps, &mut cr, -(libc::ENOENT as i64));
                return;
            }
        }
        let orig0 = if has_gp {
            match rewrite_guest_path_arg_into(
                cfg,
                ps.pid,
                &mut cr,
                p_idx,
                orig_ptr,
                &guest_buf,
                dirfd,
                false,
                scratch,
                false,
                &mut host_buf,
            ) {
                Ok((v, _)) => v,
                Err(e) => {
                    ps.guest_path_buf = guest_buf;
                    ps.host_path_buf = host_buf;
                    handle_emulate_ret(ps, &mut cr, e as i64);
                    return;
                }
            }
        } else {
            None
        };
        if orig0.is_some() {
            let _ = regs_set(ps.pid, &cr);
        }
        ps.guest_path_buf = guest_buf;
        ps.host_path_buf = host_buf;
        ps.out_buf_addr = regs_get_arg(&cr, b_idx);
        ps.out_buf_len = regs_get_arg(&cr, l_idx);
        ps.restore_arg0_idx = Some(p_idx);
        ps.restore_arg0_val = orig0.unwrap_or(0);
        ps.pend = Pend::Readlink;
        return;
    }

    // Single-path *at syscalls: arg0 = dirfd, arg1 = path.
    if matches!(
        nr,
        libc::SYS_openat
            | SYS_OPENAT2
            | libc::SYS_newfstatat
            | libc::SYS_faccessat
            | SYS_FACCESSAT2
            | libc::SYS_mkdirat
            | libc::SYS_mknodat
            | libc::SYS_unlinkat
            | libc::SYS_fchmodat
            | SYS_FCHMODAT2
            | libc::SYS_fchownat
            | libc::SYS_utimensat
            | SYS_STATX
    ) {
        let dirfd = regs_get_arg(&cr, 0) as libc::c_int;
        let arg2 = regs_get_arg(&cr, 2);
        let arg3 = regs_get_arg(&cr, 3);
        let arg4 = regs_get_arg(&cr, 4);
        let open2_flags = if nr == SYS_OPENAT2 {
            let mut fbytes = [0u8; 8];
            if arg2 != 0 && mem_read(ps.pid, arg2, &mut fbytes).is_ok() {
                u64::from_ne_bytes(fbytes)
            } else {
                0
            }
        } else {
            0
        };
        let open_flags = match nr {
            libc::SYS_openat => arg2,
            SYS_OPENAT2 => open2_flags,
            _ => 0,
        };
        if matches!(nr, libc::SYS_openat | SYS_OPENAT2) && is_o_tmpfile_flags(open_flags) {
            handle_emulate_ret(ps, &mut cr, -(libc::EOPNOTSUPP as i64));
            return;
        }
        let follow = single_at_follow_symlink(nr, open2_flags, arg2, arg3, arg4);
        let deny_ro = match nr {
            libc::SYS_openat => is_write_open_flags(arg2),
            SYS_OPENAT2 => is_write_open_flags(open2_flags),
            libc::SYS_mkdirat
            | libc::SYS_mknodat
            | libc::SYS_unlinkat
            | libc::SYS_fchmodat
            | SYS_FCHMODAT2
            | libc::SYS_fchownat
            | libc::SYS_utimensat => true,
            _ => false,
        };
        let chown_fallback =
            nr == libc::SYS_fchownat && should_emulate_chown_eperm(&cfg.cred, arg2, arg3);
        let allow_empty_path = match nr {
            libc::SYS_newfstatat => (arg3 & (libc::AT_EMPTY_PATH as u64)) != 0,
            SYS_STATX => (arg2 & (libc::AT_EMPTY_PATH as u64)) != 0,
            libc::SYS_fchownat => (arg4 & (libc::AT_EMPTY_PATH as u64)) != 0,
            _ => false,
        };
        let orig_ptr = regs_get_arg(&cr, 1);
        let mut guest_buf = std::mem::take(&mut ps.guest_path_buf);
        let mut host_buf = std::mem::take(&mut ps.host_path_buf);
        if orig_ptr == 0 {
            guest_buf.clear();
        } else if mem_read_cstr_into(ps.pid, orig_ptr, PATH_MAX, &mut guest_buf).is_err() {
            ps.guest_path_buf = guest_buf;
            ps.host_path_buf = host_buf;
            return;
        }
        if matches!(nr, libc::SYS_openat | SYS_OPENAT2)
            && is_v4l2_video0_guest_path(cfg, ps.pid, dirfd, &guest_buf)
        {
            match cfg
                .v4l2
                .prepare_open(ps.pid, &cfg.rootfs_bytes, &cfg.lock_paths())
            {
                Ok(pending) => {
                    let fifo_flags = (open_flags
                        & !((libc::O_ACCMODE
                            | libc::O_CREAT
                            | libc::O_TRUNC
                            | libc::O_APPEND
                            | libc::O_EXCL) as u64))
                        | (libc::O_RDONLY as u64);
                    let write_ok = mem_write_cstr(ps.pid, scratch, &pending.fifo_path).is_ok();
                    if nr == libc::SYS_openat {
                        if write_ok {
                            regs_set_arg(&mut cr, 1, scratch);
                            regs_set_arg(&mut cr, 2, fifo_flags);
                            let _ = regs_set(ps.pid, &cr);
                            ps.restore_arg0_idx = Some(1);
                            ps.restore_arg0_val = orig_ptr;
                            ps.restore_arg1_idx = Some(2);
                            ps.restore_arg1_val = arg2;
                            ps.v4l2_pending_open = Some(pending);
                            ps.pend = Pend::V4l2Open;
                        } else {
                            handle_emulate_ret(ps, &mut cr, -(libc::EFAULT as i64));
                        }
                    } else {
                        let mut how = [0u8; 24];
                        how[0..8].copy_from_slice(&fifo_flags.to_ne_bytes());
                        if write_ok && mem_write(ps.pid, scratch2, &how).is_ok() {
                            regs_set_arg(&mut cr, 1, scratch);
                            regs_set_arg(&mut cr, 2, scratch2);
                            let _ = regs_set(ps.pid, &cr);
                            ps.restore_arg0_idx = Some(1);
                            ps.restore_arg0_val = orig_ptr;
                            ps.restore_arg1_idx = Some(2);
                            ps.restore_arg1_val = arg2;
                            ps.v4l2_pending_open = Some(pending);
                            ps.pend = Pend::V4l2Open;
                        } else {
                            handle_emulate_ret(ps, &mut cr, -(libc::EFAULT as i64));
                        }
                    }
                }
                Err(e) => handle_emulate_ret(ps, &mut cr, e as i64),
            }
            ps.guest_path_buf = guest_buf;
            ps.host_path_buf = host_buf;
            return;
        }
        if cfg!(target_os = "android")
            && matches!(
                nr,
                libc::SYS_fchmodat | SYS_FCHMODAT2 | libc::SYS_fchownat | libc::SYS_utimensat
            )
            && is_android_devpts_target(
                ps.pid,
                dirfd,
                &guest_buf,
                allow_empty_path || (nr == libc::SYS_utimensat && orig_ptr == 0),
            )
        {
            ps.guest_path_buf = guest_buf;
            ps.host_path_buf = host_buf;
            handle_emulate_ret(ps, &mut cr, 0);
            return;
        }
        let rel_dirfd_check = cfg!(target_os = "android")
            && dirfd >= 0
            && guest_buf.first().is_some_and(|&b| b != b'/');
        if cfg!(target_os = "android")
            && !rel_dirfd_check
            && matches!(nr, libc::SYS_openat | SYS_OPENAT2)
            && is_android_selinux_blocked_open(cfg, ps.pid, dirfd, &guest_buf)
        {
            ps.guest_path_buf = guest_buf;
            ps.host_path_buf = host_buf;
            handle_emulate_ret(ps, &mut cr, -(libc::EACCES as i64));
            return;
        }
        if cfg!(target_os = "android")
            && !rel_dirfd_check
            && matches!(
                nr,
                libc::SYS_newfstatat | SYS_STATX | libc::SYS_faccessat | SYS_FACCESSAT2
            )
            && is_android_selinux_blocked_stat_path(cfg, ps.pid, dirfd, &guest_buf)
        {
            ps.guest_path_buf = guest_buf;
            ps.host_path_buf = host_buf;
            handle_emulate_ret(ps, &mut cr, -(libc::ENOENT as i64));
            return;
        }
        let need_nlink = matches!(nr, libc::SYS_newfstatat | SYS_STATX) && !cfg.vlinks_is_empty();
        let need_owner = cfg.cred.enabled
            && matches!(nr, libc::SYS_newfstatat | SYS_STATX)
            && (nr != SYS_STATX || statx_requests_owner(arg3));
        let skip_rewrite = orig_ptr == 0 || (allow_empty_path && guest_buf.is_empty());
        if skip_rewrite {
            let empty_host = if (need_nlink || (need_owner && !cfg.cred.is_fake_root()))
                && allow_empty_path
                && guest_buf.is_empty()
            {
                readlink_proc_fd(ps.pid, dirfd)
            } else {
                None
            };
            let stat_nlink = if need_nlink {
                empty_host.as_deref().and_then(|h| cfg.vlinks_live_nlink(h))
            } else {
                None
            };
            let stat_owner = if need_owner && allow_empty_path && guest_buf.is_empty() {
                let raw = if cfg.cred.is_fake_root() {
                    (0, 0)
                } else {
                    let gp = empty_host
                        .as_deref()
                        .map(|h| cfg.lock_paths().host_to_guest(h));
                    virtual_owner_for_guest_path(&cfg.cred, gp.as_deref())
                };
                effective_stat_owner(cfg, raw)
            } else {
                None
            };
            if chown_fallback {
                ps.restore_arg0_idx = None;
                ps.restore_arg0_val = 0;
                ps.pend = Pend::ChownFallback;
            } else if stat_nlink.is_some() || stat_owner.is_some() {
                ps.restore_arg0_idx = None;
                ps.restore_arg0_val = 0;
                ps.stat_buf_addr = if nr == SYS_STATX { arg4 } else { arg2 };
                ps.stat_is_statx = nr == SYS_STATX;
                ps.stat_nlink = stat_nlink;
                ps.stat_owner = stat_owner;
                ps.pend = Pend::StatFixup;
            }
            ps.guest_path_buf = guest_buf;
            ps.host_path_buf = host_buf;
            return;
        }
        if nr == libc::SYS_unlinkat {
            cfg.lock_paths().invalidate_symlink_cache();
        }
        let mut resolved_guest_buf = std::mem::take(&mut ps.resolved_guest_buf);
        resolved_guest_buf.clear();
        let want_resolved = need_owner && !cfg.cred.is_fake_root();
        let rw_res = rewrite_guest_path_arg_resolved_into(
            cfg,
            ps.pid,
            &mut cr,
            1,
            orig_ptr,
            &guest_buf,
            dirfd,
            follow,
            scratch,
            deny_ro,
            &mut host_buf,
            want_resolved.then_some(&mut resolved_guest_buf),
        );
        match rw_res {
            Ok((orig_opt, has_host, in_rootfs)) => {
                // For relative dirfd>=0 lookups, check Android SELinux blocks against the
                // already-resolved host path to avoid a redundant readlink(/proc/pid/fd/dirfd).
                if rel_dirfd_check
                    && has_host
                    && (host_buf.starts_with(b"/proc")
                        || host_buf.starts_with(b"/sys")
                        || host_buf.starts_with(b"/dev"))
                {
                    if matches!(nr, libc::SYS_openat | SYS_OPENAT2)
                        && is_android_selinux_blocked_static_path(&host_buf)
                    {
                        handle_emulate_ret(ps, &mut cr, -(libc::EACCES as i64));
                        ps.guest_path_buf = guest_buf;
                        ps.host_path_buf = host_buf;
                        ps.resolved_guest_buf = resolved_guest_buf;
                        return;
                    }
                    if matches!(
                        nr,
                        libc::SYS_newfstatat | SYS_STATX | libc::SYS_faccessat | SYS_FACCESSAT2
                    ) && is_android_selinux_blocked_stat_norm_path(&host_buf)
                    {
                        handle_emulate_ret(ps, &mut cr, -(libc::ENOENT as i64));
                        ps.guest_path_buf = guest_buf;
                        ps.host_path_buf = host_buf;
                        ps.resolved_guest_buf = resolved_guest_buf;
                        return;
                    }
                }
                let stat_nlink = if need_nlink && has_host {
                    cfg.vlinks_live_nlink(&host_buf)
                } else {
                    None
                };
                let stat_owner = if need_owner {
                    let raw = if cfg.cred.is_fake_root() {
                        (0, 0)
                    } else if has_host && !resolved_guest_buf.is_empty() {
                        virtual_owner_for_normalized_guest_path(&cfg.cred, &resolved_guest_buf)
                    } else if has_host {
                        cfg.lock_paths()
                            .host_to_guest_into(&host_buf, &mut resolved_guest_buf);
                        virtual_owner_for_normalized_guest_path(&cfg.cred, &resolved_guest_buf)
                    } else {
                        virtual_owner_for_guest_path(&cfg.cred, Some(&guest_buf))
                    };
                    effective_stat_owner(cfg, raw)
                } else {
                    None
                };
                let assume_host = cfg!(target_os = "android") && in_rootfs;
                if let Some(orig0) = orig_opt {
                    let _ = regs_set(ps.pid, &cr);
                    ps.restore_arg0_idx = Some(1);
                    ps.restore_arg0_val = orig0;
                    ps.pend = if chown_fallback {
                        Pend::ChownFallback
                    } else if stat_nlink.is_some() || stat_owner.is_some() {
                        ps.stat_buf_addr = if nr == SYS_STATX { arg4 } else { arg2 };
                        ps.stat_is_statx = nr == SYS_STATX;
                        ps.stat_nlink = stat_nlink;
                        ps.stat_owner = stat_owner;
                        ps.stat_assume_host_owner = assume_host;
                        Pend::StatFixup
                    } else {
                        Pend::RestoreOne
                    };
                } else if chown_fallback {
                    ps.restore_arg0_idx = None;
                    ps.restore_arg0_val = 0;
                    ps.pend = Pend::ChownFallback;
                } else if stat_nlink.is_some() || stat_owner.is_some() {
                    ps.restore_arg0_idx = None;
                    ps.restore_arg0_val = 0;
                    ps.stat_buf_addr = if nr == SYS_STATX { arg4 } else { arg2 };
                    ps.stat_is_statx = nr == SYS_STATX;
                    ps.stat_nlink = stat_nlink;
                    ps.stat_owner = stat_owner;
                    ps.stat_assume_host_owner = assume_host;
                    ps.pend = Pend::StatFixup;
                }
            }
            Err(e) => handle_emulate_ret(ps, &mut cr, e as i64),
        }
        ps.guest_path_buf = guest_buf;
        ps.host_path_buf = host_buf;
        ps.resolved_guest_buf = resolved_guest_buf;
        return;
    }

    if nr == libc::SYS_symlinkat {
        cfg.lock_paths().invalidate_symlink_cache();
        let newdirfd = regs_get_arg(&cr, 1) as libc::c_int;
        match rewrite_path_arg(cfg, ps.pid, &mut cr, 2, newdirfd, false, scratch, true) {
            Ok(Some(orig0)) => {
                let _ = regs_set(ps.pid, &cr);
                ps.restore_arg0_idx = Some(2);
                ps.restore_arg0_val = orig0;
                ps.pend = Pend::RestoreOne;
            }
            Ok(None) => {}
            Err(e) => handle_emulate_ret(ps, &mut cr, e as i64),
        }
        return;
    }

    if matches!(nr, libc::SYS_renameat | SYS_RENAMEAT2 | libc::SYS_linkat) {
        cfg.lock_paths().invalidate_symlink_cache();
        let is_linkat = nr == libc::SYS_linkat;
        let d0 = regs_get_arg(&cr, 0) as libc::c_int;
        let d1 = regs_get_arg(&cr, 2) as libc::c_int;
        let link_flags = if is_linkat { regs_get_arg(&cr, 4) } else { 0 };
        let follow0 = is_linkat && (link_flags & (libc::AT_SYMLINK_FOLLOW as u64)) != 0;
        let allow_empty0 = is_linkat && (link_flags & (libc::AT_EMPTY_PATH as u64)) != 0;
        let skip_rewrite0 = allow_empty0
            && mem_read_cstr(ps.pid, regs_get_arg(&cr, 1), PATH_MAX)
                .map(|p| p.is_empty())
                .unwrap_or(false);
        let (old_host, new_host_ex) = if is_linkat {
            (
                resolve_host_path_for_arg(cfg, ps.pid, &cr, 1, d0, follow0, allow_empty0),
                resolve_host_path_ex_for_arg(cfg, ps.pid, &cr, 3, d1, false, false),
            )
        } else {
            (None, None)
        };
        if cfg!(target_os = "android") && is_linkat && !skip_rewrite0 {
            if let (Some(old_p), Some((new_p, new_ro))) = (&old_host, &new_host_ex) {
                if *new_ro {
                    handle_emulate_ret(ps, &mut cr, -(libc::EROFS as i64));
                    return;
                }
                if cfg.cred.is_virt_user() {
                    let rg = cfg.lock_paths().host_to_guest(new_p);
                    if is_protected_system_path(&rg) {
                        handle_emulate_ret(ps, &mut cr, -(libc::EACCES as i64));
                        return;
                    }
                }
                let fallback = emulate_hardlink_fallback(old_p, new_p, follow0);
                if fallback == 0 {
                    cfg.vlinks_record(old_p, new_p);
                }
                handle_emulate_ret(ps, &mut cr, fallback);
                return;
            }
        }
        let new_host = new_host_ex.map(|(p, _)| p);
        let deny_ro0 = !is_linkat;
        let saved_cr = cr;
        let orig0 = if skip_rewrite0 {
            None
        } else {
            match rewrite_path_arg(cfg, ps.pid, &mut cr, 1, d0, follow0, scratch, deny_ro0) {
                Ok(v) => v,
                Err(e) => {
                    cr = saved_cr;
                    handle_emulate_ret(ps, &mut cr, e as i64);
                    return;
                }
            }
        };
        let orig1 = match rewrite_path_arg(cfg, ps.pid, &mut cr, 3, d1, false, scratch2, true) {
            Ok(v) => v,
            Err(e) => {
                cr = saved_cr;
                handle_emulate_ret(ps, &mut cr, e as i64);
                return;
            }
        };
        if orig0.is_some() || orig1.is_some() {
            let _ = regs_set(ps.pid, &cr);
            ps.restore_arg0_idx = orig0.map(|_| 1);
            ps.restore_arg0_val = orig0.unwrap_or(0);
            ps.restore_arg1_idx = orig1.map(|_| 3);
            ps.restore_arg1_val = orig1.unwrap_or(0);
            ps.pend = Pend::RestoreTwo;
        }
        if is_linkat {
            ps.link_old_host = old_host.unwrap_or_default();
            ps.link_new_host = new_host.unwrap_or_default();
            ps.link_follow = follow0;
            ps.pend = Pend::LinkFallback;
        }
        return;
    }

    #[cfg(target_arch = "x86_64")]
    if nr == libc::SYS_open && is_o_tmpfile_flags(regs_get_arg(&cr, 1)) {
        handle_emulate_ret(ps, &mut cr, -(libc::EOPNOTSUPP as i64));
        return;
    }

    #[cfg(target_arch = "x86_64")]
    if nr == libc::SYS_open {
        let orig_ptr = regs_get_arg(&cr, 0);
        if orig_ptr != 0 {
            if let Ok(gp) = mem_read_cstr(ps.pid, orig_ptr, PATH_MAX) {
                if is_v4l2_video0_guest_path(cfg, ps.pid, libc::AT_FDCWD, &gp) {
                    let orig_flags = regs_get_arg(&cr, 1);
                    match cfg
                        .v4l2
                        .prepare_open(ps.pid, &cfg.rootfs_bytes, &cfg.lock_paths())
                    {
                        Ok(pending) => {
                            let fifo_flags = (orig_flags
                                & !((libc::O_ACCMODE
                                    | libc::O_CREAT
                                    | libc::O_TRUNC
                                    | libc::O_APPEND
                                    | libc::O_EXCL) as u64))
                                | (libc::O_RDONLY as u64);
                            if mem_write_cstr(ps.pid, scratch, &pending.fifo_path).is_ok() {
                                regs_set_arg(&mut cr, 0, scratch);
                                regs_set_arg(&mut cr, 1, fifo_flags);
                                let _ = regs_set(ps.pid, &cr);
                                ps.restore_arg0_idx = Some(0);
                                ps.restore_arg0_val = orig_ptr;
                                ps.restore_arg1_idx = Some(1);
                                ps.restore_arg1_val = orig_flags;
                                ps.v4l2_pending_open = Some(pending);
                                ps.pend = Pend::V4l2Open;
                            } else {
                                handle_emulate_ret(ps, &mut cr, -(libc::EFAULT as i64));
                            }
                        }
                        Err(e) => handle_emulate_ret(ps, &mut cr, e as i64),
                    }
                    return;
                }
                if cfg!(target_os = "android")
                    && is_android_selinux_blocked_open(cfg, ps.pid, libc::AT_FDCWD, &gp)
                {
                    handle_emulate_ret(ps, &mut cr, -(libc::EACCES as i64));
                    return;
                }
            }
        }
    }

    if nr == libc::SYS_inotify_add_watch {
        match rewrite_path_arg(
            cfg,
            ps.pid,
            &mut cr,
            1,
            libc::AT_FDCWD,
            true,
            scratch,
            false,
        ) {
            Ok(Some(orig1)) => {
                let _ = regs_set(ps.pid, &cr);
                ps.restore_arg0_idx = Some(1);
                ps.restore_arg0_val = orig1;
                ps.pend = Pend::RestoreOne;
            }
            Ok(None) => {}
            Err(e) => handle_emulate_ret(ps, &mut cr, e as i64),
        }
        return;
    }

    let (is_single_arg0, follow_arg0, deny_ro0) = match nr {
        libc::SYS_chdir | libc::SYS_statfs => (true, true, false),
        libc::SYS_truncate => (true, true, true),
        libc::SYS_getxattr | libc::SYS_listxattr => (true, true, false),
        libc::SYS_lgetxattr | libc::SYS_llistxattr => (true, false, false),
        libc::SYS_setxattr | libc::SYS_removexattr => (true, true, true),
        libc::SYS_lsetxattr | libc::SYS_lremovexattr => (true, false, true),
        #[cfg(target_arch = "x86_64")]
        libc::SYS_open => (
            true,
            !is_open_nofollow(regs_get_arg(&cr, 1)),
            is_write_open_flags(regs_get_arg(&cr, 1)),
        ),
        #[cfg(target_arch = "x86_64")]
        libc::SYS_mkdir | libc::SYS_mknod | libc::SYS_rmdir => (true, false, true),
        #[cfg(target_arch = "x86_64")]
        libc::SYS_creat | libc::SYS_chmod | libc::SYS_chown => (true, true, true),
        #[cfg(target_arch = "x86_64")]
        libc::SYS_stat | libc::SYS_access => (true, true, false),
        #[cfg(target_arch = "x86_64")]
        libc::SYS_lstat => (true, false, false),
        #[cfg(target_arch = "x86_64")]
        libc::SYS_unlink | libc::SYS_lchown => (true, false, true),
        _ => (false, true, false),
    };

    if is_single_arg0 {
        let orig_ptr = regs_get_arg(&cr, 0);
        let mut guest_buf = std::mem::take(&mut ps.guest_path_buf);
        let mut host_buf = std::mem::take(&mut ps.host_path_buf);
        let mut resolved_guest_buf = std::mem::take(&mut ps.resolved_guest_buf);
        resolved_guest_buf.clear();
        let has_gp =
            orig_ptr != 0 && mem_read_cstr_into(ps.pid, orig_ptr, PATH_MAX, &mut guest_buf).is_ok();
        if has_gp
            && cfg!(target_os = "android")
            && nr == libc::SYS_statfs
            && is_android_selinux_blocked_stat_path(cfg, ps.pid, libc::AT_FDCWD, &guest_buf)
        {
            ps.guest_path_buf = guest_buf;
            ps.host_path_buf = host_buf;
            ps.resolved_guest_buf = resolved_guest_buf;
            handle_emulate_ret(ps, &mut cr, -(libc::ENOENT as i64));
            return;
        }
        #[cfg(target_arch = "x86_64")]
        if has_gp
            && cfg!(target_os = "android")
            && matches!(nr, libc::SYS_chmod | libc::SYS_chown | libc::SYS_lchown)
            && is_android_devpts_target(ps.pid, libc::AT_FDCWD, &guest_buf, false)
        {
            ps.guest_path_buf = guest_buf;
            ps.host_path_buf = host_buf;
            ps.resolved_guest_buf = resolved_guest_buf;
            handle_emulate_ret(ps, &mut cr, 0);
            return;
        }
        #[cfg(target_arch = "x86_64")]
        if has_gp
            && cfg!(target_os = "android")
            && matches!(nr, libc::SYS_stat | libc::SYS_lstat | libc::SYS_access)
            && is_android_selinux_blocked_stat_path(cfg, ps.pid, libc::AT_FDCWD, &guest_buf)
        {
            ps.guest_path_buf = guest_buf;
            ps.host_path_buf = host_buf;
            ps.resolved_guest_buf = resolved_guest_buf;
            handle_emulate_ret(ps, &mut cr, -(libc::ENOENT as i64));
            return;
        }
        #[cfg(target_arch = "x86_64")]
        if matches!(nr, libc::SYS_unlink | libc::SYS_rmdir) {
            cfg.lock_paths().invalidate_symlink_cache();
        }
        #[cfg(target_arch = "x86_64")]
        let chown_fallback = matches!(nr, libc::SYS_chown | libc::SYS_lchown)
            && should_emulate_chown_eperm(&cfg.cred, regs_get_arg(&cr, 1), regs_get_arg(&cr, 2));
        #[cfg(not(target_arch = "x86_64"))]
        let chown_fallback = false;
        #[cfg(target_arch = "x86_64")]
        let is_legacy_stat = matches!(nr, libc::SYS_stat | libc::SYS_lstat);
        #[cfg(not(target_arch = "x86_64"))]
        let is_legacy_stat = false;
        let want_resolved = is_legacy_stat && cfg.cred.enabled && !cfg.cred.is_fake_root();
        let rewrite_res = if has_gp {
            rewrite_guest_path_arg_resolved_into(
                cfg,
                ps.pid,
                &mut cr,
                0,
                orig_ptr,
                &guest_buf,
                libc::AT_FDCWD,
                follow_arg0,
                scratch,
                deny_ro0,
                &mut host_buf,
                want_resolved.then_some(&mut resolved_guest_buf),
            )
        } else {
            Ok((None, false, false))
        };
        match rewrite_res {
            Ok((orig_opt, has_host, in_rootfs)) => {
                let (stat_nlink, stat_owner) = if is_legacy_stat {
                    let nlink = if !cfg.vlinks_is_empty() && has_host {
                        cfg.vlinks_live_nlink(&host_buf)
                    } else {
                        None
                    };
                    let owner = if cfg.cred.enabled {
                        let raw = if cfg.cred.is_fake_root() {
                            (0, 0)
                        } else if has_host && !resolved_guest_buf.is_empty() {
                            virtual_owner_for_normalized_guest_path(&cfg.cred, &resolved_guest_buf)
                        } else if has_host {
                            cfg.lock_paths()
                                .host_to_guest_into(&host_buf, &mut resolved_guest_buf);
                            virtual_owner_for_normalized_guest_path(&cfg.cred, &resolved_guest_buf)
                        } else {
                            virtual_owner_for_guest_path(&cfg.cred, None)
                        };
                        effective_stat_owner(cfg, raw)
                    } else {
                        None
                    };
                    (nlink, owner)
                } else {
                    (None, None)
                };
                let assume_host = cfg!(target_os = "android") && in_rootfs;
                if let Some(orig0) = orig_opt {
                    let _ = regs_set(ps.pid, &cr);
                    ps.restore_arg0_idx = Some(0);
                    ps.restore_arg0_val = orig0;
                    ps.pend = if nr == libc::SYS_chdir {
                        Pend::ChdirInvalidate
                    } else if chown_fallback {
                        Pend::ChownFallback
                    } else if stat_nlink.is_some() || stat_owner.is_some() {
                        ps.stat_buf_addr = regs_get_arg(&cr, 1);
                        ps.stat_is_statx = false;
                        ps.stat_nlink = stat_nlink;
                        ps.stat_owner = stat_owner;
                        ps.stat_assume_host_owner = assume_host;
                        Pend::StatFixup
                    } else {
                        Pend::RestoreOne
                    };
                } else if nr == libc::SYS_chdir {
                    ps.restore_arg0_idx = None;
                    ps.restore_arg0_val = 0;
                    ps.pend = Pend::ChdirInvalidate;
                } else if chown_fallback {
                    ps.restore_arg0_idx = None;
                    ps.restore_arg0_val = 0;
                    ps.pend = Pend::ChownFallback;
                } else if stat_nlink.is_some() || stat_owner.is_some() {
                    ps.restore_arg0_idx = None;
                    ps.restore_arg0_val = 0;
                    ps.stat_buf_addr = regs_get_arg(&cr, 1);
                    ps.stat_is_statx = false;
                    ps.stat_nlink = stat_nlink;
                    ps.stat_owner = stat_owner;
                    ps.stat_assume_host_owner = assume_host;
                    ps.pend = Pend::StatFixup;
                }
            }
            Err(e) => handle_emulate_ret(ps, &mut cr, e as i64),
        }
        ps.guest_path_buf = guest_buf;
        ps.host_path_buf = host_buf;
        ps.resolved_guest_buf = resolved_guest_buf;
        return;
    }

    #[cfg(target_arch = "x86_64")]
    {
        if nr == libc::SYS_symlink {
            cfg.lock_paths().invalidate_symlink_cache();
            match rewrite_path_arg(
                cfg,
                ps.pid,
                &mut cr,
                1,
                libc::AT_FDCWD,
                false,
                scratch,
                true,
            ) {
                Ok(Some(orig0)) => {
                    let _ = regs_set(ps.pid, &cr);
                    ps.restore_arg0_idx = Some(1);
                    ps.restore_arg0_val = orig0;
                    ps.pend = Pend::RestoreOne;
                }
                Ok(None) => {}
                Err(e) => handle_emulate_ret(ps, &mut cr, e as i64),
            }
            return;
        }
        if nr == libc::SYS_rename || nr == libc::SYS_link {
            cfg.lock_paths().invalidate_symlink_cache();
            let is_link = nr == libc::SYS_link;
            let (old_host, new_host_ex) = if is_link {
                (
                    resolve_host_path_for_arg(cfg, ps.pid, &cr, 0, libc::AT_FDCWD, false, false),
                    resolve_host_path_ex_for_arg(cfg, ps.pid, &cr, 1, libc::AT_FDCWD, false, false),
                )
            } else {
                (None, None)
            };
            if cfg!(target_os = "android") && is_link {
                if let (Some(old_p), Some((new_p, new_ro))) = (&old_host, &new_host_ex) {
                    if *new_ro {
                        handle_emulate_ret(ps, &mut cr, -(libc::EROFS as i64));
                        return;
                    }
                    if cfg.cred.is_virt_user() {
                        let rg = cfg.lock_paths().host_to_guest(new_p);
                        if is_protected_system_path(&rg) {
                            handle_emulate_ret(ps, &mut cr, -(libc::EACCES as i64));
                            return;
                        }
                    }
                    let fallback = emulate_hardlink_fallback(old_p, new_p, false);
                    if fallback == 0 {
                        cfg.vlinks_record(old_p, new_p);
                    }
                    handle_emulate_ret(ps, &mut cr, fallback);
                    return;
                }
            }
            let new_host = new_host_ex.map(|(p, _)| p);
            let saved_cr = cr;
            let deny_ro0 = !is_link;
            let orig0 = match rewrite_path_arg(
                cfg,
                ps.pid,
                &mut cr,
                0,
                libc::AT_FDCWD,
                false,
                scratch,
                deny_ro0,
            ) {
                Ok(v) => v,
                Err(e) => {
                    cr = saved_cr;
                    handle_emulate_ret(ps, &mut cr, e as i64);
                    return;
                }
            };
            let orig1 = match rewrite_path_arg(
                cfg,
                ps.pid,
                &mut cr,
                1,
                libc::AT_FDCWD,
                false,
                scratch2,
                true,
            ) {
                Ok(v) => v,
                Err(e) => {
                    cr = saved_cr;
                    handle_emulate_ret(ps, &mut cr, e as i64);
                    return;
                }
            };
            if orig0.is_some() || orig1.is_some() {
                let _ = regs_set(ps.pid, &cr);
                ps.restore_arg0_idx = orig0.map(|_| 0);
                ps.restore_arg0_val = orig0.unwrap_or(0);
                ps.restore_arg1_idx = orig1.map(|_| 1);
                ps.restore_arg1_val = orig1.unwrap_or(0);
                ps.pend = Pend::RestoreTwo;
            }
            if is_link {
                ps.link_old_host = old_host.unwrap_or_default();
                ps.link_new_host = new_host.unwrap_or_default();
                ps.link_follow = false;
                ps.pend = Pend::LinkFallback;
            }
        }
    }
}

fn is_v4l2_video0_guest_path(
    cfg: &RunnerCfg,
    pid: libc::pid_t,
    dirfd: libc::c_int,
    guest_buf: &[u8],
) -> bool {
    if guest_buf == b"/dev/video0" {
        return true;
    }
    if !guest_buf.ends_with(b"video0") {
        return false;
    }
    let resolved = if guest_buf.first() == Some(&b'/') {
        path_translate::path_normalize(guest_buf).ok()
    } else if dirfd == libc::AT_FDCWD {
        readlink_raw(&format!("/proc/{pid}/cwd")).and_then(|cwd| {
            let mut joined = cfg.lock_paths().host_to_guest(&cwd);
            if joined.last() != Some(&b'/') {
                joined.push(b'/');
            }
            joined.extend_from_slice(guest_buf);
            path_translate::path_normalize(&joined).ok()
        })
    } else {
        readlink_proc_fd(pid, dirfd).and_then(|base| {
            let mut joined = cfg.lock_paths().host_to_guest(&base);
            if joined.last() != Some(&b'/') {
                joined.push(b'/');
            }
            joined.extend_from_slice(guest_buf);
            path_translate::path_normalize(&joined).ok()
        })
    };
    resolved.as_deref() == Some(b"/dev/video0".as_slice())
}

fn can_skip_exit_regs_get(kind: Pend, has_sigsys_restore: bool) -> bool {
    match kind {
        Pend::MmapMprotectEnter
        | Pend::MprotectAnonFinalEnter
        | Pend::SigsysEnter
        | Pend::ShmatMmapEnter
        | Pend::ShmatCloseEnter
        | Pend::ShmdtEnter
        | Pend::SemWaitEnter => true,
        Pend::None | Pend::MmapMprotectExit => !has_sigsys_restore,
        // Pend::SigsysRestore and all other exit states must fall through to restore
        // `sigsys_restore_regs` or read/patch stopped registers.
        _ => false,
    }
}

fn handle_syscall_exit(cfg: &RunnerCfg, ps: &mut ProcState) -> bool {
    let kind = ps.pend;
    if kind == Pend::ShmatOpenSeccomp {
        // Keep waiting for the rewound openat PTRACE_EVENT_SECCOMP stop.
        return false;
    }
    ps.pend = Pend::None;

    // Skip regs_get for exit states that neither read stopped regs nor restore SIGSYS regs.
    if can_skip_exit_regs_get(kind, ps.sigsys_restore_regs.is_some()) {
        return match kind {
            Pend::None => false,
            Pend::MmapMprotectEnter => {
                ps.pend = Pend::MmapMprotectExit;
                true
            }
            Pend::MmapMprotectExit => {
                let mut cr = ps.saved_regs;
                regs_set_ret(&mut cr, ps.mmap_mapped_addr as i64);
                let _ = regs_set(ps.pid, &cr);
                false
            }
            Pend::MprotectAnonFinalEnter => {
                ps.pend = Pend::MprotectAnonFinalExit;
                true
            }
            Pend::SigsysEnter => {
                ps.pend = Pend::SigsysExit;
                true
            }
            Pend::ShmatMmapEnter => {
                ps.pend = Pend::ShmatMmapExit;
                true
            }
            Pend::ShmatCloseEnter => {
                ps.pend = Pend::ShmatCloseExit;
                true
            }
            Pend::ShmdtEnter => {
                ps.pend = Pend::ShmdtExit;
                true
            }
            Pend::SemWaitEnter => {
                ps.pend = Pend::SemWaitExit;
                true
            }
            _ => unreachable!(),
        };
    }

    let mut cr = CaracalRegs::default();
    if regs_get(ps.pid, &mut cr).is_err() {
        return false;
    }

    let need_more = match kind {
        Pend::None
        | Pend::SigsysRestore
        | Pend::MmapMprotectEnter
        | Pend::MprotectAnonFinalEnter
        | Pend::SigsysEnter
        | Pend::ShmatOpenSeccomp
        | Pend::ShmatMmapEnter
        | Pend::ShmatCloseEnter
        | Pend::ShmdtEnter
        | Pend::SemWaitEnter => false,
        Pend::MmapMprotectExit => {
            let mut restored = ps.saved_regs;
            regs_set_ret(&mut restored, ps.mmap_mapped_addr as i64);
            let _ = regs_set(ps.pid, &restored);
            false
        }
        Pend::EmuRet => {
            regs_set_ret(&mut cr, ps.emu_ret);
            let _ = regs_set(ps.pid, &cr);
            false
        }
        Pend::MmapExecExit => populate_and_protect_mmap(cfg, ps, &mut cr),
        Pend::MprotectAnonCopyExit => finish_mprotect_anon_copy(ps, &mut cr),
        Pend::MprotectAnonFinalExit => {
            let ret = regs_get_ret(&cr);
            cr = ps.saved_regs;
            regs_set_ret(&mut cr, ret);
            let _ = regs_set(ps.pid, &cr);
            false
        }
        Pend::SigsysExit => {
            let ret = regs_get_ret(&cr);
            cr = ps.saved_regs;
            regs_set_ret(&mut cr, ret);
            let _ = regs_set(ps.pid, &cr);
            false
        }
        Pend::Getcwd => {
            let ret = regs_get_ret(&cr);
            if ret > 0 && ps.out_buf_addr != 0 {
                if let Ok(hbuf) = mem_read_cstr(ps.pid, ps.out_buf_addr, PATH_MAX) {
                    let gbuf = cfg.lock_paths().host_to_guest(&hbuf);
                    let gl = gbuf.len() + 1;
                    if (gl as u64) <= ps.out_buf_len
                        && mem_write_cstr(ps.pid, ps.out_buf_addr, &gbuf).is_ok()
                    {
                        regs_set_ret(&mut cr, gl as i64);
                        let _ = regs_set(ps.pid, &cr);
                    }
                }
            }
            false
        }
        Pend::Readlink => {
            let ret = regs_get_ret(&cr);
            let mut dirty = false;
            if ps.restore_arg0_val != 0 {
                if let Some(idx) = ps.restore_arg0_idx {
                    if !(cfg!(target_arch = "aarch64") && idx == 0) {
                        regs_set_arg(&mut cr, idx, ps.restore_arg0_val);
                        dirty = true;
                    }
                    ps.restore_arg0_val = 0;
                }
            }
            if ret > 0 && (ret as usize) < PATH_MAX && ps.out_buf_addr != 0 {
                let mut hbuf = std::mem::take(&mut ps.host_path_buf);
                hbuf.resize(ret as usize, 0);
                if mem_read(ps.pid, ps.out_buf_addr, &mut hbuf).is_ok()
                    && hbuf.first() == Some(&b'/')
                {
                    let mut gbuf = std::mem::take(&mut ps.resolved_guest_buf);
                    cfg.lock_paths().host_to_guest_into(&hbuf, &mut gbuf);
                    if gbuf != hbuf {
                        let gl = gbuf.len().min(ps.out_buf_len as usize);
                        let _ = mem_write(ps.pid, ps.out_buf_addr, &gbuf[..gl]);
                        regs_set_ret(&mut cr, gl as i64);
                        dirty = true;
                    }
                    ps.resolved_guest_buf = gbuf;
                }
                ps.host_path_buf = hbuf;
            }
            if dirty {
                let _ = regs_set(ps.pid, &cr);
            }
            false
        }
        Pend::RestoreOne => {
            if ps.restore_arg0_val != 0 {
                if let Some(idx) = ps.restore_arg0_idx {
                    // On aarch64, x0 carries both arg0 and the syscall return value;
                    // restoring arg0 would clobber the return value with the caller's pointer.
                    if !(cfg!(target_arch = "aarch64") && idx == 0) {
                        regs_set_arg(&mut cr, idx, ps.restore_arg0_val);
                        let _ = regs_set(ps.pid, &cr);
                    }
                    ps.restore_arg0_val = 0;
                }
            }
            false
        }
        Pend::RestoreTwo => {
            let mut dirty = false;
            if let Some(idx) = ps.restore_arg0_idx.take() {
                if !(cfg!(target_arch = "aarch64") && idx == 0) {
                    regs_set_arg(&mut cr, idx, ps.restore_arg0_val);
                    dirty = true;
                }
            }
            if let Some(idx) = ps.restore_arg1_idx.take() {
                if !(cfg!(target_arch = "aarch64") && idx == 0) {
                    regs_set_arg(&mut cr, idx, ps.restore_arg1_val);
                    dirty = true;
                }
            }
            if dirty {
                let _ = regs_set(ps.pid, &cr);
            }
            false
        }
        Pend::BindAlias => {
            let mut dirty = false;
            if let Some(idx) = ps.restore_arg0_idx.take() {
                if !(cfg!(target_arch = "aarch64") && idx == 0) {
                    regs_set_arg(&mut cr, idx, ps.restore_arg0_val);
                    dirty = true;
                }
            }
            if let Some(idx) = ps.restore_arg1_idx.take() {
                if !(cfg!(target_arch = "aarch64") && idx == 0) {
                    regs_set_arg(&mut cr, idx, ps.restore_arg1_val);
                    dirty = true;
                }
            }
            let link_host = std::mem::take(&mut ps.bind_alias_link_host);
            let target_guest = std::mem::take(&mut ps.bind_alias_target_guest);
            let sock_host = std::mem::take(&mut ps.bind_alias_sock_host);
            if regs_get_ret(&cr) == 0 && !link_host.is_empty() {
                let link_ok = (|| -> Result<(), i32> {
                    let target_c = CString::new(target_guest).map_err(|_| libc::EINVAL)?;
                    let link_c = CString::new(link_host).map_err(|_| libc::EINVAL)?;
                    if unsafe { libc::symlink(target_c.as_ptr(), link_c.as_ptr()) } != 0 {
                        return Err(mem_io::errno());
                    }
                    cfg.lock_paths().invalidate_symlink_cache();
                    Ok(())
                })();
                if let Err(err) = link_ok {
                    if let Ok(sock_c) = CString::new(sock_host) {
                        unsafe {
                            libc::unlink(sock_c.as_ptr());
                        }
                    }
                    let ret = if err == libc::EEXIST {
                        -(libc::EADDRINUSE as i64)
                    } else {
                        -(err as i64)
                    };
                    regs_set_ret(&mut cr, ret);
                    dirty = true;
                }
            }
            if dirty {
                let _ = regs_set(ps.pid, &cr);
            }
            false
        }
        Pend::ChdirInvalidate => {
            if let Some(idx) = ps.restore_arg0_idx.take() {
                if !(cfg!(target_arch = "aarch64") && idx == 0) {
                    regs_set_arg(&mut cr, idx, ps.restore_arg0_val);
                    let _ = regs_set(ps.pid, &cr);
                }
                ps.restore_arg0_val = 0;
            }
            if regs_get_ret(&cr) == 0 {
                cfg.lock_paths().invalidate_all_cwds();
            }
            false
        }
        Pend::LinkFallback => {
            let mut dirty = false;
            if let Some(idx) = ps.restore_arg0_idx.take() {
                if !(cfg!(target_arch = "aarch64") && idx == 0) {
                    regs_set_arg(&mut cr, idx, ps.restore_arg0_val);
                    dirty = true;
                }
            }
            if let Some(idx) = ps.restore_arg1_idx.take() {
                if !(cfg!(target_arch = "aarch64") && idx == 0) {
                    regs_set_arg(&mut cr, idx, ps.restore_arg1_val);
                    dirty = true;
                }
            }
            let ret = regs_get_ret(&cr);
            if (ret == -(libc::EACCES as i64) || ret == -(libc::EPERM as i64))
                && !ps.link_old_host.is_empty()
                && !ps.link_new_host.is_empty()
            {
                let fallback =
                    emulate_hardlink_fallback(&ps.link_old_host, &ps.link_new_host, ps.link_follow);
                if fallback == 0 {
                    cfg.vlinks_record(&ps.link_old_host, &ps.link_new_host);
                }
                regs_set_ret(&mut cr, fallback);
                dirty = true;
            }
            ps.link_old_host.clear();
            ps.link_new_host.clear();
            if dirty {
                let _ = regs_set(ps.pid, &cr);
            }
            false
        }
        Pend::ChownFallback => {
            let mut dirty = false;
            if let Some(idx) = ps.restore_arg0_idx.take() {
                if !(cfg!(target_arch = "aarch64") && idx == 0) {
                    regs_set_arg(&mut cr, idx, ps.restore_arg0_val);
                    dirty = true;
                }
                ps.restore_arg0_val = 0;
            }
            if regs_get_ret(&cr) == -(libc::EPERM as i64) {
                regs_set_ret(&mut cr, 0);
                dirty = true;
            }
            if dirty {
                let _ = regs_set(ps.pid, &cr);
            }
            false
        }
        Pend::StatFixup => {
            let mut dirty = false;
            if let Some(idx) = ps.restore_arg0_idx.take() {
                if !(cfg!(target_arch = "aarch64") && idx == 0) {
                    regs_set_arg(&mut cr, idx, ps.restore_arg0_val);
                    dirty = true;
                }
                ps.restore_arg0_val = 0;
            }
            if regs_get_ret(&cr) == 0 && ps.stat_buf_addr != 0 {
                if let Some(nlink) = ps.stat_nlink {
                    if nlink >= 2 {
                        patch_stat_nlink(ps.pid, ps.stat_buf_addr, ps.stat_is_statx, nlink);
                    }
                }
                if let Some((vuid, vgid)) = ps.stat_owner {
                    patch_stat_owner(
                        ps.pid,
                        ps.stat_buf_addr,
                        ps.stat_is_statx,
                        cfg.host_uid,
                        cfg.host_gid,
                        vuid,
                        vgid,
                        ps.stat_assume_host_owner,
                    );
                }
            }
            ps.stat_buf_addr = 0;
            ps.stat_is_statx = false;
            ps.stat_nlink = None;
            ps.stat_owner = None;
            ps.stat_assume_host_owner = false;
            if dirty {
                let _ = regs_set(ps.pid, &cr);
            }
            false
        }
        Pend::PeerCred => {
            if regs_get_ret(&cr) == 0 && ps.peercred_buf_addr != 0 {
                let mut len_ok = true;
                if ps.peercred_len_addr != 0 {
                    let mut len_bytes = [0u8; 4];
                    if mem_read(ps.pid, ps.peercred_len_addr, &mut len_bytes).is_ok() {
                        len_ok = u32::from_ne_bytes(len_bytes) >= 12;
                    } else {
                        len_ok = false;
                    }
                }
                if len_ok {
                    // struct ucred { pid_t pid; uid_t uid; gid_t gid; }
                    let mut ids = [0u8; 8];
                    if mem_read(ps.pid, ps.peercred_buf_addr + 4, &mut ids).is_ok() {
                        let cur_uid = u32::from_ne_bytes([ids[0], ids[1], ids[2], ids[3]]);
                        let cur_gid = u32::from_ne_bytes([ids[4], ids[5], ids[6], ids[7]]);
                        let new_uid = if cur_uid == cfg.host_uid {
                            cfg.cred.uid
                        } else {
                            cur_uid
                        };
                        let new_gid = if cur_gid == cfg.host_gid {
                            cfg.cred.gid
                        } else {
                            cur_gid
                        };
                        if new_uid != cur_uid || new_gid != cur_gid {
                            let mut out = [0u8; 8];
                            out[0..4].copy_from_slice(&new_uid.to_ne_bytes());
                            out[4..8].copy_from_slice(&new_gid.to_ne_bytes());
                            let _ = mem_write(ps.pid, ps.peercred_buf_addr + 4, &out);
                        }
                    }
                }
            }
            ps.peercred_buf_addr = 0;
            ps.peercred_len_addr = 0;
            false
        }
        Pend::V4l2Open => {
            let mut dirty = false;
            if let Some(idx) = ps.restore_arg0_idx.take() {
                if !(cfg!(target_arch = "aarch64") && idx == 0) {
                    regs_set_arg(&mut cr, idx, ps.restore_arg0_val);
                    dirty = true;
                }
                ps.restore_arg0_val = 0;
            }
            if let Some(idx) = ps.restore_arg1_idx.take() {
                if !(cfg!(target_arch = "aarch64") && idx == 0) {
                    regs_set_arg(&mut cr, idx, ps.restore_arg1_val);
                    dirty = true;
                }
                ps.restore_arg1_val = 0;
            }
            if dirty {
                let _ = regs_set(ps.pid, &cr);
            }
            if let Some(pending) = ps.v4l2_pending_open.take() {
                cfg.v4l2.finish_open(pending, regs_get_ret(&cr));
            }
            false
        }
        Pend::ShmatOpenExit => {
            let fd = regs_get_ret(&cr);
            if fd < 0 {
                let mut restored = ps.saved_regs;
                regs_set_ret(&mut restored, fd);
                let _ = regs_set(ps.pid, &restored);
                return false;
            }
            ps.shmat_fd = fd as libc::c_int;
            let mflags = libc::MAP_SHARED
                | if ps.shmat_shmaddr != 0 {
                    libc::MAP_FIXED
                } else {
                    0
                };
            let align_addr = if (ps.shmat_flags & sysv_ipc::SHM_RND) != 0 && ps.shmat_shmaddr != 0 {
                ps.shmat_shmaddr & !(host_page_size().saturating_sub(1))
            } else {
                ps.shmat_shmaddr
            };
            ps.pend = Pend::ShmatMmapEnter;
            regs_rewind_syscall(&mut cr);
            regs_set_nr(&mut cr, libc::SYS_mmap as u64);
            regs_set_arg(&mut cr, 0, align_addr);
            regs_set_arg(&mut cr, 1, ps.shmat_size as u64);
            regs_set_arg(&mut cr, 2, ps.shmat_prot as u64);
            regs_set_arg(&mut cr, 3, mflags as u64);
            regs_set_arg(&mut cr, 4, fd as u64);
            regs_set_arg(&mut cr, 5, 0);
            let _ = regs_set(ps.pid, &cr);
            true
        }
        Pend::ShmatMmapExit => {
            let mapped = regs_get_ret(&cr);
            ps.shmat_mapped_addr = mapped as u64;
            let fd = ps.shmat_fd;
            ps.shmat_fd = -1;
            ps.pend = Pend::ShmatCloseEnter;
            regs_rewind_syscall(&mut cr);
            regs_set_nr(&mut cr, libc::SYS_close as u64);
            regs_set_arg(&mut cr, 0, fd as u64);
            let _ = regs_set(ps.pid, &cr);
            true
        }
        Pend::ShmatCloseExit => {
            let mapped = ps.shmat_mapped_addr as i64;
            if !(-4095..0).contains(&mapped) {
                cfg.sysv_ipc.record_shmat(
                    ps.tgid,
                    ps.pid,
                    ps.shmat_mapped_addr,
                    ps.shmat_shmid,
                    ps.shmat_size,
                );
            }
            let mut restored = ps.saved_regs;
            regs_set_ret(&mut restored, mapped);
            let _ = regs_set(ps.pid, &restored);
            false
        }
        Pend::ShmdtExit => {
            let ret = regs_get_ret(&cr);
            if ret == 0 {
                cfg.sysv_ipc.finish_shmdt(ps.tgid, ps.pid, ps.shmdt_addr);
            }
            let mut restored = ps.saved_regs;
            regs_set_ret(&mut restored, ret);
            let _ = regs_set(ps.pid, &restored);
            false
        }
        Pend::SemWaitExit => {
            let sleep_ret = regs_get_ret(&cr);
            let Some(mut ws) = ps.sem_wait.take() else {
                let mut restored = ps.saved_regs;
                regs_set_ret(&mut restored, -(libc::EINTR as i64));
                let _ = regs_set(ps.pid, &restored);
                return false;
            };
            if sleep_ret == -(libc::EINTR as i64) {
                let mut restored = ps.saved_regs;
                regs_set_ret(&mut restored, -(libc::EINTR as i64));
                let _ = regs_set(ps.pid, &restored);
                return false;
            }
            let try_res = {
                let paths = cfg.lock_paths();
                cfg.sysv_ipc
                    .try_apply_semops(ps.pid, ps.tgid, &paths, ws.semid, &ws.sops)
            };
            match try_res {
                Ok(true) => {
                    let mut restored = ps.saved_regs;
                    regs_set_ret(&mut restored, 0);
                    let _ = regs_set(ps.pid, &restored);
                    false
                }
                Err(e) => {
                    let mut restored = ps.saved_regs;
                    regs_set_ret(&mut restored, -(e as i64));
                    let _ = regs_set(ps.pid, &restored);
                    false
                }
                Ok(false) => {
                    let Some(ts) = ws.next_timespec() else {
                        let mut restored = ps.saved_regs;
                        regs_set_ret(&mut restored, -(libc::EAGAIN as i64));
                        let _ = regs_set(ps.pid, &restored);
                        return false;
                    };
                    let ts_bytes = unsafe {
                        std::slice::from_raw_parts(
                            (&ts as *const libc::timespec).cast::<u8>(),
                            size_of::<libc::timespec>(),
                        )
                    };
                    if mem_write(ps.pid, ws.scratch_ts_addr, ts_bytes).is_err() {
                        let mut restored = ps.saved_regs;
                        regs_set_ret(&mut restored, -(libc::EFAULT as i64));
                        let _ = regs_set(ps.pid, &restored);
                        return false;
                    }
                    let scratch_ts = ws.scratch_ts_addr;
                    ps.sem_wait = Some(ws);
                    ps.pend = Pend::SemWaitEnter;
                    regs_rewind_syscall(&mut cr);
                    regs_set_nr(&mut cr, libc::SYS_clock_nanosleep as u64);
                    regs_set_arg(&mut cr, 0, libc::CLOCK_MONOTONIC as u64);
                    regs_set_arg(&mut cr, 1, 0);
                    regs_set_arg(&mut cr, 2, scratch_ts);
                    regs_set_arg(&mut cr, 3, 0);
                    let _ = regs_set(ps.pid, &cr);
                    true
                }
            }
        }
        Pend::RecvmsgCred => {
            let hdr_addr = ps.recvmsg_hdr_addr;
            ps.recvmsg_hdr_addr = 0;
            if regs_get_ret(&cr) >= 0 && hdr_addr != 0 {
                let mut mh_bytes = [0u8; size_of::<libc::msghdr>()];
                if mem_read(ps.pid, hdr_addr, &mut mh_bytes).is_ok() {
                    let mh: libc::msghdr = unsafe {
                        std::ptr::read_unaligned(mh_bytes.as_ptr().cast::<libc::msghdr>())
                    };
                    #[allow(clippy::unnecessary_cast)]
                    let ctrl_len = mh.msg_controllen as usize;
                    if !mh.msg_control.is_null()
                        && ctrl_len >= size_of::<libc::cmsghdr>()
                        && ctrl_len <= sysv_ipc::MAX_CTRL_COPY
                    {
                        let mut stack_ctrl = [0u8; 256];
                        let mut heap_ctrl = Vec::new();
                        let ctrl: &mut [u8] = if ctrl_len <= stack_ctrl.len() {
                            &mut stack_ctrl[..ctrl_len]
                        } else {
                            heap_ctrl.resize(ctrl_len, 0);
                            &mut heap_ctrl
                        };
                        if mem_read(ps.pid, mh.msg_control as usize as u64, ctrl).is_ok()
                            && sysv_ipc::has_scm_credentials(ctrl)
                            && sysv_ipc::rewrite_cmsg_ucreds(
                                ctrl,
                                cfg.host_uid,
                                cfg.cred.uid,
                                cfg.host_gid,
                                cfg.cred.gid,
                            )
                        {
                            let _ = mem_write(ps.pid, mh.msg_control as usize as u64, ctrl);
                        }
                    }
                }
            }
            false
        }
    };
    if !need_more {
        if let Some(mut saved) = ps.sigsys_restore_regs.take() {
            if regs_get(ps.pid, &mut cr).is_ok() {
                let ret = regs_get_ret(&cr);
                regs_set_ret(&mut saved, ret);
                let _ = regs_set(ps.pid, &saved);
            }
        }
    }
    need_more
}

fn usage(prog: &str) {
    safe_eprintln!(
        "Usage: {prog} -r <rootfs> -l <loader> [-0] [--uid <u32>] [--gid <u32>] [--groups <g1,g2,...>] [--landlock-profile <none|user|compositor|admin>] [--no-net] [-w <cwd>] [-b host:guest[:ro|rw]] [--ro-bind host:guest] [--late-binds-sock <path>] [--anon-exec] [--profile-traps] [-v] [--probe] -- <cmd> [args...]"
    );
}

fn parse_bind_spec(spec: &[u8], default_ro: bool) -> Option<(&[u8], &[u8], bool)> {
    let colon = spec.iter().position(|&b| b == b':')?;
    let host = &spec[..colon];
    let rest = &spec[colon + 1..];
    if host.is_empty() || rest.is_empty() {
        return None;
    }
    if let Some(opt_colon) = rest.iter().position(|&b| b == b':') {
        let guest = &rest[..opt_colon];
        let mode = &rest[opt_colon + 1..];
        if guest.is_empty() {
            return None;
        }
        let ro = match mode {
            b"ro" => true,
            b"rw" => false,
            _ => return None,
        };
        Some((host, guest, ro))
    } else {
        Some((host, rest, default_ro))
    }
}

fn parse_groups(spec: &str) -> Result<Vec<u32>, ()> {
    if spec.is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for part in spec.split(',') {
        let g = part.parse::<u32>().map_err(|_| ())?;
        out.push(g);
    }
    Ok(out)
}

fn main() -> ExitCode {
    let args: Vec<std::ffi::OsString> = std::env::args_os().collect();
    let prog = args
        .first()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "caracal-tracebox".to_string());

    let mut rootfs: Option<Vec<u8>> = None;
    let mut loader: Option<Vec<u8>> = None;
    let mut cwd: Vec<u8> = b"/".to_vec();
    let mut binds: Vec<(Vec<u8>, bool)> = Vec::new();
    let mut late_binds_sock: Option<PathBuf> = std::env::var_os("CARACAL_LATE_BINDS_SOCK")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let mut cred = VirtCred::disabled();
    let mut landlock_profile = landlock::LandlockProfile::None;
    let mut allow_net = true;
    let mut anon_exec = false;
    let mut verbose = false;
    let mut profile_traps = false;
    let mut print_probe = false;
    let mut cmd_idx: Option<usize> = None;

    let mut i = 1usize;
    while i < args.len() {
        let a = args[i].as_bytes();
        if a == b"--" {
            cmd_idx = Some(i + 1);
            break;
        } else if a == b"-r" && i + 1 < args.len() {
            i += 1;
            rootfs = Some(args[i].as_bytes().to_vec());
        } else if a == b"-l" && i + 1 < args.len() {
            i += 1;
            loader = Some(args[i].as_bytes().to_vec());
        } else if a == b"-w" && i + 1 < args.len() {
            i += 1;
            cwd = args[i].as_bytes().to_vec();
        } else if a == b"-b" && i + 1 < args.len() {
            i += 1;
            if binds.len() < MAX_BINDS {
                binds.push((args[i].as_bytes().to_vec(), false));
            }
        } else if a == b"--ro-bind" && i + 1 < args.len() {
            i += 1;
            if binds.len() < MAX_BINDS {
                binds.push((args[i].as_bytes().to_vec(), true));
            }
        } else if a == b"--no-net" {
            allow_net = false;
        } else if a == b"--late-binds-sock" && i + 1 < args.len() {
            i += 1;
            late_binds_sock = Some(PathBuf::from(&args[i]));
        } else if a == b"-0" {
            cred = VirtCred::fake_root();
        } else if a == b"--uid" && i + 1 < args.len() {
            i += 1;
            let s = args[i].to_string_lossy();
            let Ok(uid) = s.parse::<u32>() else {
                safe_eprintln!("caracal-tracebox: invalid --uid '{s}'");
                return ExitCode::from(2);
            };
            cred.enabled = true;
            cred.uid = uid;
        } else if a == b"--gid" && i + 1 < args.len() {
            i += 1;
            let s = args[i].to_string_lossy();
            let Ok(gid) = s.parse::<u32>() else {
                safe_eprintln!("caracal-tracebox: invalid --gid '{s}'");
                return ExitCode::from(2);
            };
            cred.enabled = true;
            cred.gid = gid;
        } else if a == b"--groups" && i + 1 < args.len() {
            i += 1;
            let s = args[i].to_string_lossy();
            let Ok(groups) = parse_groups(&s) else {
                safe_eprintln!("caracal-tracebox: invalid --groups '{s}'");
                return ExitCode::from(2);
            };
            cred.enabled = true;
            cred.groups = groups;
        } else if a == b"--landlock-profile" && i + 1 < args.len() {
            i += 1;
            let s = args[i].to_string_lossy();
            let Ok(profile) = landlock::LandlockProfile::parse(&s) else {
                safe_eprintln!(
                    "caracal-tracebox: invalid --landlock-profile '{s}' (expected none|user|compositor|admin)"
                );
                return ExitCode::from(2);
            };
            landlock_profile = profile;
        } else if a == b"--anon-exec" {
            anon_exec = true;
        } else if a == b"--profile-traps" {
            profile_traps = true;
        } else if a == b"-v" {
            verbose = true;
        } else if a == b"--probe" {
            print_probe = true;
        } else {
            usage(&prog);
            return ExitCode::from(2);
        }
        i += 1;
    }

    if print_probe {
        let ll = landlock::landlock_abi();
        let mut out = std::io::stdout().lock();
        let _ = std::io::Write::write_fmt(
            &mut out,
            format_args!("landlock_abi={ll}\npage_size={}\n", host_page_size()),
        );
        return ExitCode::SUCCESS;
    }

    let (Some(rootfs_arg), Some(loader_arg), Some(cmd_start)) = (rootfs, loader, cmd_idx) else {
        usage(&prog);
        return ExitCode::from(2);
    };
    if cmd_start >= args.len() {
        usage(&prog);
        return ExitCode::from(2);
    }

    let mut paths = match PathCtx::new(&rootfs_arg) {
        Ok(p) => p,
        Err(e) => {
            safe_eprintln!(
                "caracal-tracebox: invalid rootfs: {}",
                std::io::Error::from_raw_os_error(-e)
            );
            return ExitCode::from(2);
        }
    };
    let loader_path = match realpath_bytes(&loader_arg) {
        Ok(p) => p,
        Err(e) => {
            safe_eprintln!(
                "caracal-tracebox: invalid loader: {}",
                std::io::Error::from_raw_os_error(-e)
            );
            return ExitCode::from(2);
        }
    };

    paths.add_default_binds();
    let mut ro_binds_for_ll: Vec<Vec<u8>> = Vec::new();
    let mut rw_binds_for_ll: Vec<Vec<u8>> = Vec::new();
    for (spec, default_ro) in &binds {
        if let Some((host, guest, ro)) = parse_bind_spec(spec, *default_ro) {
            let _ = paths.add_bind_with_flags(host, guest, ro);
            if ro {
                ro_binds_for_ll.push(host.to_vec());
            } else {
                rw_binds_for_ll.push(host.to_vec());
            }
        }
    }

    let rootfs_bytes = paths.rootfs.clone();
    let paths = Arc::new(Mutex::new(paths));
    let cfg = RunnerCfg {
        paths,
        rootfs_bytes,
        v4l2: v4l2::V4l2Manager::new(),
        sysv_ipc: sysv_ipc::SysvIpcManager::new(),
        passcred_seen: AtomicBool::new(false),
        vlinks: Mutex::new(VirtualLinks::default()),
        vlinks_nonempty: AtomicBool::new(false),
        exec_mmap_cache: Mutex::new(ExecMmapCache::new()),
        loader_path,
        _cwd: cwd,
        cred,
        host_uid: unsafe { libc::getuid() },
        host_gid: unsafe { libc::getgid() },
        landlock_profile,
        allow_net,
        anon_exec,
        verbose,
        profile_traps,
    };

    if cfg.landlock_profile != landlock::LandlockProfile::None {
        let _ = landlock::landlock_abi();
    }

    if cfg.verbose {
        let rootfs_str = String::from_utf8_lossy(&cfg.lock_paths().rootfs).into_owned();
        safe_eprintln!(
            "caracal-tracebox: rootfs={} loader={} landlock_abi={} landlock_profile={:?} cred_enabled={} uid={} gid={} anon_exec={}",
            rootfs_str,
            String::from_utf8_lossy(&cfg.loader_path),
            landlock::landlock_abi(),
            cfg.landlock_profile,
            i32::from(cfg.cred.enabled),
            cfg.cred.uid,
            cfg.cred.gid,
            i32::from(cfg.anon_exec),
        );
    }

    // Prepare child execve arguments and Landlock paths before fork()
    // so the child avoids heap allocation.
    let rootfs_for_ll = cfg.lock_paths().rootfs.clone();
    {
        let trimmed = if rootfs_for_ll.len() > 1 && rootfs_for_ll.last() == Some(&b'/') {
            &rootfs_for_ll[..rootfs_for_ll.len() - 1]
        } else {
            rootfs_for_ll.as_slice()
        };
        let mut alias_dir = Vec::with_capacity(trimmed.len() + 3);
        if trimmed != b"/" {
            alias_dir.extend_from_slice(trimmed);
        }
        alias_dir.extend_from_slice(b"/.s");
        if let Ok(alias_dir_c) = CString::new(alias_dir) {
            unsafe {
                let _ = libc::mkdir(alias_dir_c.as_ptr(), 0o777);
            }
        }
        if trimmed != b"/" {
            let join = |sub: &[u8]| {
                let mut v = Vec::with_capacity(trimmed.len() + sub.len());
                v.extend_from_slice(trimmed);
                v.extend_from_slice(sub);
                v
            };
            if let Ok(tmp_c) = CString::new(join(b"/tmp")) {
                unsafe {
                    let _ = libc::mkdir(tmp_c.as_ptr(), 0o1777);
                    let _ = libc::chmod(tmp_c.as_ptr(), 0o1777);
                }
            }
            if let Ok(dev_c) = CString::new(join(b"/dev")) {
                unsafe {
                    let _ = libc::mkdir(dev_c.as_ptr(), 0o755);
                }
            }
            if let Ok(shm_c) = CString::new(join(b"/dev/shm")) {
                unsafe {
                    let _ = libc::mkdir(shm_c.as_ptr(), 0o1777);
                    let _ = libc::chmod(shm_c.as_ptr(), 0o1777);
                }
            }
            let var_lib = join(b"/var/lib");
            if PathBuf::from(std::ffi::OsStr::from_bytes(&var_lib)).is_dir() {
                if let Ok(xkb_c) = CString::new(join(b"/var/lib/xkb")) {
                    unsafe {
                        let _ = libc::mkdir(xkb_c.as_ptr(), 0o755);
                    }
                }
            }
        }
    }
    let loader_dir_for_ll: Vec<u8> = PathBuf::from(std::ffi::OsStr::from_bytes(&cfg.loader_path))
        .parent()
        .map(|p| p.as_os_str().as_bytes().to_vec())
        .unwrap_or_else(|| b"/".to_vec());
    let mut cmd_cstrings: Vec<CString> = Vec::with_capacity(args.len() - cmd_start);
    for a in &args[cmd_start..] {
        match CString::new(a.as_bytes()) {
            Ok(cs) => cmd_cstrings.push(cs),
            Err(_) => {
                safe_eprintln!("caracal-tracebox: invalid NUL byte in command argument");
                return ExitCode::from(2);
            }
        }
    }
    let mut cmd_ptrs: Vec<*const libc::c_char> = cmd_cstrings.iter().map(|s| s.as_ptr()).collect();
    cmd_ptrs.push(std::ptr::null());
    let raw_exe = args[cmd_start].as_bytes();
    let initial_guest_exe = if raw_exe.first() == Some(&b'/') {
        let paths = cfg.lock_paths();
        paths
            .guest_to_host(0, libc::AT_FDCWD, raw_exe, true)
            .map(|resolved| paths.host_to_guest(&resolved))
            .unwrap_or_else(|_| raw_exe.to_vec())
    } else {
        raw_exe.to_vec()
    };

    let mut sync_pipe = [0 as libc::c_int; 2];
    if unsafe { libc::pipe2(sync_pipe.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        safe_eprintln!("pipe2: {}", std::io::Error::last_os_error());
        return ExitCode::from(1);
    }

    let child = unsafe { libc::fork() };
    if child < 0 {
        safe_eprintln!("fork: {}", std::io::Error::last_os_error());
        return ExitCode::from(1);
    }

    if child == 0 {
        unsafe {
            libc::close(sync_pipe[1]);
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0);
            let mut b = 0u8;
            if libc::read(sync_pipe[0], (&mut b as *mut u8).cast(), 1) != 1 {
                libc::_exit(127);
            }
            libc::close(sync_pipe[0]);

            if let Err(e) = landlock::apply_profile(
                cfg.landlock_profile,
                &rootfs_for_ll,
                &loader_dir_for_ll,
                &ro_binds_for_ll,
                &rw_binds_for_ll,
                cfg.allow_net,
            ) {
                let msg = format!("caracal-tracebox: landlock failed: errno={}\n", -e);
                libc::write(2, msg.as_ptr().cast(), msg.len());
                libc::_exit(127);
            }

            if let Err(e) = seccomp::install_seccomp(cfg.cred.enabled, cfg.anon_exec) {
                let msg = format!("caracal-tracebox: seccomp failed: errno={}\n", -e);
                libc::write(2, msg.as_ptr().cast(), msg.len());
                libc::_exit(127);
            }

            // execve guest command — our own seccomp filter immediately intercepts it.
            libc::execve(cmd_ptrs[0], cmd_ptrs.as_ptr(), environ);
            let err = mem_io::errno();
            let msg = format!("caracal-tracebox: initial execve failed: errno={err}\n");
            libc::write(2, msg.as_ptr().cast(), msg.len());
            libc::_exit(127);
        }
    }

    unsafe {
        libc::close(sync_pipe[0]);
        // Ignore SIGPIPE only in the tracer parent (never before fork) so guest
        // children keep default SIG_DFL while the V4L2 FIFO pump handles EPIPE.
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
    let ptrace_opts = PTRACE_O_TRACESECCOMP
        | PTRACE_O_TRACEFORK
        | PTRACE_O_TRACEVFORK
        | PTRACE_O_TRACECLONE
        | PTRACE_O_TRACEEXEC
        | PTRACE_O_EXITKILL
        | PTRACE_O_TRACESYSGOOD;
    let seize_rc = unsafe {
        libc::ptrace(
            PTRACE_SEIZE,
            child,
            std::ptr::null_mut::<libc::c_void>(),
            ptrace_opts as usize as *mut libc::c_void,
        )
    };
    if seize_rc != 0 {
        safe_eprintln!(
            "caracal-tracebox: PTRACE_SEIZE: {}",
            std::io::Error::last_os_error()
        );
        unsafe {
            libc::kill(child, libc::SIGKILL);
        }
        return ExitCode::from(1);
    }

    // Start late-binds listener after fork() so we never fork a multithreaded process,
    // and before releasing the child so the socket is live before the first guest syscall.
    let _late_binds = match late_binds_sock {
        Some(sock_path) => match late_binds::LateBindServer::start(
            sock_path.clone(),
            Arc::clone(&cfg.paths),
            cfg.verbose,
        ) {
            Ok(srv) => {
                if cfg.verbose {
                    safe_eprintln!(
                        "caracal-tracebox: late-binds listening on {}",
                        sock_path.display()
                    );
                }
                Some(srv)
            }
            Err(e) => {
                safe_eprintln!(
                    "caracal-tracebox: late-binds listen failed ({}): {}",
                    sock_path.display(),
                    std::io::Error::from_raw_os_error(-e)
                );
                unsafe {
                    libc::close(sync_pipe[1]);
                    libc::kill(child, libc::SIGKILL);
                }
                return ExitCode::from(1);
            }
        },
        None => None,
    };

    let mut procs: HashMap<libc::pid_t, ProcState> = HashMap::new();
    procs.insert(child, ProcState::new(child, initial_guest_exe));

    // Release child so it installs seccomp and performs initial execve.
    let go = 1u8;
    let wn = unsafe { libc::write(sync_pipe[1], (&go as *const u8).cast(), 1) };
    unsafe {
        libc::close(sync_pipe[1]);
    }
    if wn != 1 {
        unsafe {
            libc::kill(child, libc::SIGKILL);
        }
        return ExitCode::from(1);
    }

    let mut profiler = if cfg.profile_traps
        || std::env::var_os("CARACAL_TRACEBOX_PROFILE").is_some_and(|v| v == "1")
    {
        Some(TrapProfiler::default())
    } else {
        None
    };

    let mut exit_code = 0i32;
    let mut alive = 1i32;
    let mut early_exited: HashSet<libc::pid_t> = HashSet::new();
    while alive > 0 {
        let mut status = 0 as libc::c_int;
        let pid = unsafe { libc::waitpid(-1, &mut status, libc::__WALL) };
        if pid < 0 {
            if mem_io::errno() == libc::EINTR {
                continue;
            }
            break;
        }

        if libc::WIFEXITED(status) || libc::WIFSIGNALED(status) {
            if pid == child {
                exit_code = if libc::WIFEXITED(status) {
                    libc::WEXITSTATUS(status)
                } else {
                    128 + libc::WTERMSIG(status)
                };
            }
            let exiting_tgid = procs.get(&pid).map_or(pid, |p| p.tgid);
            reconcile_exit_event(&mut procs, &mut early_exited, &mut alive, child, pid);
            if !procs.values().any(|p| p.tgid == exiting_tgid) {
                cfg.sysv_ipc.on_process_exit(exiting_tgid);
            }
            cfg.lock_paths().remove_pid_cwd(pid);
            if let Some(prof) = profiler.as_mut() {
                prof.last_nr.remove(&pid);
            }
            continue;
        }

        if !libc::WIFSTOPPED(status) {
            continue;
        }

        let sig = libc::WSTOPSIG(status);
        let event = (status >> 16) & 0xFFFF;

        if !procs.contains_key(&pid) {
            let (tgid, ppid) = read_proc_status_tgid_ppid(pid);
            let inherited_exe = tgid
                .and_then(|t| procs.get(&t))
                .map(|p| p.guest_exe.clone())
                .filter(|e| !e.is_empty())
                .or_else(|| {
                    ppid.and_then(|t| procs.get(&t))
                        .map(|p| p.guest_exe.clone())
                        .filter(|e| !e.is_empty())
                })
                .unwrap_or_default();
            let mut ps = ProcState::new_early_with_exe(pid, inherited_exe);
            if let Some(t) = tgid {
                ps.tgid = t;
            }
            procs.insert(pid, ps);
        }

        if event == libc::PTRACE_EVENT_FORK
            || event == libc::PTRACE_EVENT_VFORK
            || event == libc::PTRACE_EVENT_CLONE
        {
            let mut new_pid_val = 0 as libc::c_ulong;
            let rc = unsafe {
                libc::ptrace(
                    libc::PTRACE_GETEVENTMSG,
                    pid,
                    std::ptr::null_mut::<libc::c_void>(),
                    (&mut new_pid_val as *mut libc::c_ulong).cast::<libc::c_void>(),
                )
            };
            if rc == 0 {
                let (parent_exe, parent_tgid) = procs
                    .get(&pid)
                    .map(|p| (p.guest_exe.clone(), p.tgid))
                    .unwrap_or_default();
                let new_pid = new_pid_val as libc::pid_t;
                reconcile_fork_event(
                    &mut procs,
                    &mut early_exited,
                    &mut alive,
                    new_pid,
                    parent_exe,
                );
                if event == libc::PTRACE_EVENT_FORK || event == libc::PTRACE_EVENT_VFORK {
                    cfg.sysv_ipc.on_fork(parent_tgid, new_pid);
                } else if let Some(child_ps) = procs.get_mut(&new_pid) {
                    child_ps.tgid = parent_tgid;
                }
            }
            let req = resume_req_for(procs.get(&pid));
            unsafe {
                libc::ptrace(req, pid, 0, 0);
            }
            continue;
        }

        if event == libc::PTRACE_EVENT_EXEC {
            let mut kill_pid = false;
            if let Some(ps) = procs.get_mut(&pid) {
                if ps.in_exec_redirect {
                    ps.in_exec_redirect = false;
                    if let Some(pending_exe) = ps.pending_guest_exe.take() {
                        ps.guest_exe = pending_exe;
                    }
                } else if let Some(real_exe) = readlink_raw(&format!("/proc/{pid}/exe")) {
                    if real_exe != cfg.loader_path {
                        safe_eprintln!(
                            "caracal-tracebox: pid {pid} exec'd {} bypassing loader; killing",
                            String::from_utf8_lossy(&real_exe)
                        );
                        kill_pid = true;
                    }
                }
            }
            if kill_pid {
                unsafe {
                    libc::kill(pid, libc::SIGKILL);
                }
                continue;
            }
            let req = resume_req_for(procs.get(&pid));
            unsafe {
                libc::ptrace(req, pid, 0, 0);
            }
            continue;
        }

        if event == libc::PTRACE_EVENT_SECCOMP {
            let Some(mut ps) = procs.remove(&pid) else {
                continue;
            };
            let exe_lookup = |target_pid: libc::pid_t| {
                procs
                    .get(&target_pid)
                    .filter(|p| !p.guest_exe.is_empty())
                    .map(|p| p.guest_exe.clone())
            };
            let need_syscall = if let Some(prof) = profiler.as_mut() {
                let t0 = std::time::Instant::now();
                let nr = handle_seccomp_stop(&cfg, &mut ps, &exe_lookup);
                let need = ps.pend != Pend::None;
                prof.record_entry(pid, nr, t0.elapsed().as_nanos() as u64);
                need
            } else {
                handle_seccomp_stop(&cfg, &mut ps, &exe_lookup);
                ps.pend != Pend::None
            };
            procs.insert(pid, ps);
            let req = if need_syscall {
                libc::PTRACE_SYSCALL
            } else {
                libc::PTRACE_CONT
            };
            unsafe {
                libc::ptrace(req, pid, 0, 0);
            }
            continue;
        }

        // Syscall-exit stop from our targeted PTRACE_SYSCALL.
        if sig == (libc::SIGTRAP | 0x80) {
            let need_more = if let Some(prof) = profiler.as_mut() {
                let t0 = std::time::Instant::now();
                let (ran, need) = {
                    let ps = procs.get_mut(&pid).expect("proc entry exists");
                    if ps.pend != Pend::None {
                        (true, handle_syscall_exit(&cfg, ps))
                    } else {
                        (false, false)
                    }
                };
                if ran {
                    prof.record_exit(pid, t0.elapsed().as_nanos() as u64);
                }
                need
            } else {
                let ps = procs.get_mut(&pid).expect("proc entry exists");
                if ps.pend != Pend::None {
                    handle_syscall_exit(&cfg, ps)
                } else {
                    false
                }
            };
            if need_more {
                unsafe {
                    libc::ptrace(libc::PTRACE_SYSCALL, pid, 0, 0);
                }
            } else {
                let first_sig = if let Some(ps) = procs.get_mut(&pid) {
                    if ps.deferred_signals.is_empty() {
                        0
                    } else {
                        let first = ps.deferred_signals.remove(0);
                        for s in ps.deferred_signals.drain(..) {
                            send_thread_signal(pid, s);
                        }
                        first
                    }
                } else {
                    0
                };
                unsafe {
                    libc::ptrace(libc::PTRACE_CONT, pid, 0, first_sig);
                }
            }
            continue;
        }

        // Translate/emulate Android platform seccomp SIGSYS stops.
        if sig == libc::SIGSYS {
            let need_more = {
                let ps = procs.get_mut(&pid).expect("proc entry exists");
                handle_sigsys(
                    ps,
                    cfg.cred.enabled,
                    cfg.cred.is_fake_root(),
                    cfg.cred.uid,
                    cfg.cred.gid,
                    cfg.verbose,
                    &mut |ps_inner, cr_inner, sysv_nr| {
                        handle_sysv_syscall(&cfg, ps_inner, cr_inner, sysv_nr, true)
                    },
                )
            };
            let req = if need_more {
                libc::PTRACE_SYSCALL
            } else {
                libc::PTRACE_CONT
            };
            unsafe {
                libc::ptrace(req, pid, 0, 0);
            }
            continue;
        }

        // PTRACE_SEIZE initial stop on cloned child.
        if event == PTRACE_EVENT_STOP {
            let req = resume_req_for(procs.get(&pid));
            unsafe {
                libc::ptrace(req, pid, 0, 0);
            }
            continue;
        }

        // Forward real signals (ignore benign SIGSTOP generated by tracer),
        // deferring async signals while an injected syscall sequence is active.
        let fwd_sig = if sig == libc::SIGSTOP { 0 } else { sig };
        let (req, deliver_sig) = if let Some(ps) = procs.get_mut(&pid) {
            if ps.pend == Pend::SigsysEnter && fwd_sig != 0 && !is_sync_or_fatal_signal(fwd_sig) {
                let mut cr = ps.saved_regs;
                rewind_sigsys_enter_regs(&mut cr);
                let _ = regs_set(pid, &cr);
                ps.pend = Pend::None;
                (libc::PTRACE_CONT, fwd_sig)
            } else if ps.pend.is_injected_syscall()
                && fwd_sig != 0
                && !is_sync_or_fatal_signal(fwd_sig)
            {
                if ps.deferred_signals.len() < 64 {
                    ps.deferred_signals.push(fwd_sig);
                }
                (libc::PTRACE_SYSCALL, 0)
            } else if ps.pend != Pend::None && ps.pend != Pend::ShmatOpenSeccomp {
                (libc::PTRACE_SYSCALL, fwd_sig)
            } else {
                (libc::PTRACE_CONT, fwd_sig)
            }
        } else {
            (libc::PTRACE_CONT, fwd_sig)
        };
        unsafe {
            libc::ptrace(req, pid, 0, deliver_sig);
        }
    }

    if cfg.verbose && used_ptrace_fallback() {
        safe_eprintln!("caracal-tracebox: used PTRACE_PEEKDATA/POKEDATA fallback");
    }
    if let Some(prof) = profiler {
        safe_eprint!("{}", prof.format_report(20));
    }
    ExitCode::from((exit_code & 0xff) as u8)
}

fn reconcile_exit_event(
    procs: &mut HashMap<libc::pid_t, ProcState>,
    early_exited: &mut HashSet<libc::pid_t>,
    alive: &mut i32,
    root_child: libc::pid_t,
    pid: libc::pid_t,
) {
    let removed = procs.remove(&pid);
    if pid == root_child || removed.as_ref().is_some_and(|ps| ps.known_from_fork) {
        *alive -= 1;
    } else {
        early_exited.insert(pid);
    }
}

fn reconcile_fork_event(
    procs: &mut HashMap<libc::pid_t, ProcState>,
    early_exited: &mut HashSet<libc::pid_t>,
    alive: &mut i32,
    new_pid: libc::pid_t,
    parent_exe: Vec<u8>,
) {
    if early_exited.remove(&new_pid) {
        return;
    }
    if let Some(existing) = procs.get_mut(&new_pid) {
        if existing.guest_exe.is_empty() {
            existing.guest_exe = parent_exe;
        }
        if !existing.known_from_fork {
            existing.known_from_fork = true;
            *alive += 1;
        }
    } else {
        procs.insert(new_pid, ProcState::new(new_pid, parent_exe));
        *alive += 1;
    }
}

fn is_sync_or_fatal_signal(sig: libc::c_int) -> bool {
    matches!(
        sig,
        libc::SIGKILL
            | libc::SIGSEGV
            | libc::SIGBUS
            | libc::SIGILL
            | libc::SIGFPE
            | libc::SIGABRT
            | libc::SIGTRAP
            | libc::SIGSYS
    )
}

#[cfg(target_os = "android")]
type PtraceRequest = libc::c_int;
#[cfg(not(target_os = "android"))]
type PtraceRequest = libc::c_uint;

fn resume_req_for(ps: Option<&ProcState>) -> PtraceRequest {
    if ps.is_some_and(|p| !matches!(p.pend, Pend::None | Pend::ShmatOpenSeccomp)) {
        libc::PTRACE_SYSCALL
    } else {
        libc::PTRACE_CONT
    }
}

fn send_thread_signal(pid: libc::pid_t, sig: libc::c_int) {
    let tgid = std::fs::read_to_string(format!("/proc/{pid}/status"))
        .ok()
        .and_then(|txt| {
            txt.lines().find_map(|line| {
                line.strip_prefix("Tgid:")
                    .and_then(|v| v.trim().parse::<libc::pid_t>().ok())
            })
        });
    unsafe {
        if let Some(tgid) = tgid {
            if libc::syscall(libc::SYS_tgkill, tgid, pid, sig) == 0 {
                return;
            }
        }
        libc::kill(pid, sig);
    }
}

#[derive(Default)]
struct TrapProfiler {
    stats: HashMap<libc::c_long, (u64, u64)>,
    last_nr: HashMap<libc::pid_t, libc::c_long>,
}

impl TrapProfiler {
    fn record_entry(&mut self, pid: libc::pid_t, nr: libc::c_long, ns: u64) {
        if nr < 0 {
            return;
        }
        self.last_nr.insert(pid, nr);
        let entry = self.stats.entry(nr).or_insert((0, 0));
        entry.0 += 1;
        entry.1 = entry.1.saturating_add(ns);
    }

    fn record_exit(&mut self, pid: libc::pid_t, ns: u64) {
        if let Some(&nr) = self.last_nr.get(&pid) {
            let entry = self.stats.entry(nr).or_insert((0, 0));
            entry.1 = entry.1.saturating_add(ns);
        }
    }

    fn format_report(&self, top_n: usize) -> String {
        let mut rows: Vec<(libc::c_long, u64, u64)> = self
            .stats
            .iter()
            .map(|(&nr, &(cnt, ns))| (nr, cnt, ns))
            .collect();
        rows.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.1.cmp(&a.1)));
        let total_traps: u64 = rows.iter().map(|r| r.1).sum();
        let total_ns: u64 = rows.iter().map(|r| r.2).sum();
        let mut out = format!(
            "CARACAL_TRACEBOX_PROFILE total_traps={total_traps} total_ms={:.3}\n",
            total_ns as f64 / 1_000_000.0
        );
        for (nr, cnt, ns) in rows.into_iter().take(top_n) {
            let name = profile_syscall_name(nr);
            let avg_us = if cnt > 0 {
                (ns as f64 / cnt as f64) / 1_000.0
            } else {
                0.0
            };
            let pct = if total_ns > 0 {
                (ns as f64 * 100.0) / total_ns as f64
            } else {
                0.0
            };
            out.push_str(&format!(
                "  {name:<16} nr={nr:<4} count={cnt:<8} total_ms={:<9.3} avg_us={avg_us:<8.2} pct={pct:.1}%\n",
                ns as f64 / 1_000_000.0
            ));
        }
        out
    }
}

fn profile_syscall_name(nr: libc::c_long) -> String {
    let s = match nr {
        libc::SYS_execve => "execve",
        libc::SYS_execveat => "execveat",
        libc::SYS_openat => "openat",
        libc::SYS_newfstatat => "newfstatat",
        libc::SYS_faccessat => "faccessat",
        libc::SYS_readlinkat => "readlinkat",
        libc::SYS_mkdirat => "mkdirat",
        libc::SYS_unlinkat => "unlinkat",
        libc::SYS_symlinkat => "symlinkat",
        libc::SYS_linkat => "linkat",
        libc::SYS_renameat => "renameat",
        libc::SYS_fchmodat => "fchmodat",
        SYS_FCHMODAT2 => "fchmodat2",
        libc::SYS_fchownat => "fchownat",
        libc::SYS_utimensat => "utimensat",
        libc::SYS_statfs => "statfs",
        libc::SYS_inotify_add_watch => "inotify_add_watch",
        libc::SYS_chdir => "chdir",
        libc::SYS_getcwd => "getcwd",
        libc::SYS_truncate => "truncate",
        libc::SYS_mknodat => "mknodat",
        libc::SYS_getxattr => "getxattr",
        libc::SYS_lgetxattr => "lgetxattr",
        libc::SYS_setxattr => "setxattr",
        libc::SYS_lsetxattr => "lsetxattr",
        libc::SYS_listxattr => "listxattr",
        libc::SYS_llistxattr => "llistxattr",
        libc::SYS_removexattr => "removexattr",
        libc::SYS_lremovexattr => "lremovexattr",
        libc::SYS_bind => "bind",
        libc::SYS_connect => "connect",
        libc::SYS_ioctl => "ioctl",
        libc::SYS_fstat => "fstat",
        libc::SYS_mmap => "mmap",
        libc::SYS_mprotect => "mprotect",
        libc::SYS_getuid => "getuid",
        libc::SYS_geteuid => "geteuid",
        libc::SYS_getgid => "getgid",
        libc::SYS_getegid => "getegid",
        libc::SYS_getgroups => "getgroups",
        libc::SYS_setgroups => "setgroups",
        libc::SYS_fchown => "fchown",
        libc::SYS_capget => "capget",
        libc::SYS_capset => "capset",
        SYS_STATX => "statx",
        SYS_OPENAT2 => "openat2",
        SYS_FACCESSAT2 => "faccessat2",
        SYS_RENAMEAT2 => "renameat2",
        #[cfg(target_arch = "x86_64")]
        libc::SYS_open => "open",
        #[cfg(target_arch = "x86_64")]
        libc::SYS_access => "access",
        #[cfg(target_arch = "x86_64")]
        libc::SYS_readlink => "readlink",
        #[cfg(target_arch = "x86_64")]
        libc::SYS_stat => "stat",
        #[cfg(target_arch = "x86_64")]
        libc::SYS_lstat => "lstat",
        _ => return format!("sys_{nr}"),
    };
    s.to_string()
}

#[cfg(test)]
#[path = "../../caracal-loader/src/prot_spans.rs"]
mod loader_prot_spans;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_bind_spec_modes_and_validation() {
        assert_eq!(
            parse_bind_spec(b"/host/dir:/guest/dir", false),
            Some((b"/host/dir".as_slice(), b"/guest/dir".as_slice(), false))
        );
        assert_eq!(
            parse_bind_spec(b"/host/dir:/guest/dir", true),
            Some((b"/host/dir".as_slice(), b"/guest/dir".as_slice(), true))
        );
        assert_eq!(
            parse_bind_spec(b"/host/dir:/guest/dir:ro", false),
            Some((b"/host/dir".as_slice(), b"/guest/dir".as_slice(), true))
        );
        assert_eq!(
            parse_bind_spec(b"/host/dir:/guest/dir:rw", true),
            Some((b"/host/dir".as_slice(), b"/guest/dir".as_slice(), false))
        );
        assert_eq!(parse_bind_spec(b"/host/dir:/guest/dir:bad", false), None);
        assert_eq!(parse_bind_spec(b":/guest/dir", false), None);
        assert_eq!(parse_bind_spec(b"/host/dir:", false), None);
        assert_eq!(parse_bind_spec(b"no-colon", false), None);
    }

    #[test]
    fn trap_profiler_sorts_and_formats() {
        let mut p = TrapProfiler::default();
        p.record_entry(10, libc::SYS_openat, 500_000);
        p.record_exit(10, 500_000);
        p.record_entry(10, libc::SYS_getuid, 200_000);
        let report = p.format_report(5);
        assert!(report.contains("total_traps=2"));
        assert!(report.contains("pct="));
        let open_idx = report.find("openat").unwrap();
        let uid_idx = report.find("getuid").unwrap();
        assert!(open_idx < uid_idx);
    }

    #[test]
    fn virt_cred_modes() {
        let off = VirtCred::disabled();
        assert!(!off.enabled);
        assert!(!off.is_fake_root());
        assert!(!off.is_virt_user());

        let root = VirtCred::fake_root();
        assert!(root.enabled);
        assert!(root.is_fake_root());
        assert!(!root.is_virt_user());
        assert_eq!(root.uid, 0);
        assert_eq!(root.gid, 0);
        assert_eq!(root.groups, vec![0]);

        let user = VirtCred {
            enabled: true,
            uid: 1000,
            gid: 1000,
            groups: vec![1000, 44],
        };
        assert!(user.enabled);
        assert!(!user.is_fake_root());
        assert!(user.is_virt_user());
    }

    #[test]
    fn protected_system_paths() {
        for p in [
            b"/etc".as_slice(),
            b"/etc/passwd",
            b"/usr/bin/env",
            b"/bin/sh",
            b"/sbin/init",
            b"/lib/x86_64-linux-gnu/libc.so.6",
            b"/lib64/ld-linux-x86-64.so.2",
            b"/var/lib/dpkg/status",
            b"/var/lib/apt/lists/foo",
            b"/root",
            b"/root/.bashrc",
            b"/home/caracal/../../etc/shadow",
        ] {
            assert!(
                is_protected_system_path(p),
                "expected protected: {}",
                String::from_utf8_lossy(p)
            );
        }
        for p in [
            b"/home/caracal".as_slice(),
            b"/home/caracal/.config",
            b"/tmp/foo",
            b"/var/tmp/bar",
            b"/var/cache/test",
            b"/etcetera/file",
            b"/rootdir/file",
            b"/usrlocal/bin/app",
        ] {
            assert!(
                !is_protected_system_path(p),
                "expected unprotected: {}",
                String::from_utf8_lossy(p)
            );
        }
    }

    #[test]
    fn write_open_flags_detection() {
        assert!(!is_write_open_flags(libc::O_RDONLY as u64));
        assert!(!is_write_open_flags((libc::O_PATH | libc::O_RDWR) as u64));
        assert!(is_write_open_flags(libc::O_WRONLY as u64));
        assert!(is_write_open_flags(libc::O_RDWR as u64));
        assert!(is_write_open_flags(libc::O_CREAT as u64));
        assert!(is_write_open_flags(libc::O_TRUNC as u64));
        assert!(is_write_open_flags(libc::O_APPEND as u64));
    }

    #[test]
    fn parse_groups_valid_and_invalid() {
        assert_eq!(parse_groups(""), Ok(vec![]));
        assert_eq!(parse_groups("0"), Ok(vec![0]));
        assert_eq!(parse_groups("1000,44,109"), Ok(vec![1000, 44, 109]));
        assert_eq!(parse_groups("1000,bad"), Err(()));
        assert_eq!(parse_groups("1000,"), Err(()));
    }

    #[test]
    fn hardlink_fallback_copies_regular_file_and_mode() {
        use std::os::unix::fs::PermissionsExt;
        let base = std::env::temp_dir().join(format!("caracal-link-reg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let src = base.join("status");
        let dst = base.join("status-old");
        std::fs::write(&src, b"Package: foot\n").unwrap();
        std::fs::set_permissions(&src, std::fs::Permissions::from_mode(0o755)).unwrap();

        let rc = emulate_hardlink_fallback(
            src.as_os_str().as_bytes(),
            dst.as_os_str().as_bytes(),
            false,
        );
        assert_eq!(rc, 0);
        std::fs::remove_file(&src).unwrap();
        assert_eq!(std::fs::read(&dst).unwrap(), b"Package: foot\n");
        let mode = std::fs::metadata(&dst).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn hardlink_fallback_rejects_existing_and_dir() {
        let base = std::env::temp_dir().join(format!("caracal-link-err-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let sub = base.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        let src = base.join("src");
        let dst = base.join("dst");
        std::fs::write(&src, b"a").unwrap();
        std::fs::write(&dst, b"b").unwrap();

        assert_eq!(
            emulate_hardlink_fallback(
                src.as_os_str().as_bytes(),
                dst.as_os_str().as_bytes(),
                false,
            ),
            -(libc::EEXIST as i64)
        );
        let dir_dst = base.join("sub-link");
        assert_eq!(
            emulate_hardlink_fallback(
                sub.as_os_str().as_bytes(),
                dir_dst.as_os_str().as_bytes(),
                false,
            ),
            -(libc::EPERM as i64)
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn hardlink_fallback_handles_symlinks() {
        let base = std::env::temp_dir().join(format!("caracal-link-sym-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let target = base.join("target.txt");
        let sym = base.join("sym");
        let sym_copy = base.join("sym-copy");
        let deref_copy = base.join("deref-copy");
        std::fs::write(&target, b"hello").unwrap();
        std::os::unix::fs::symlink("target.txt", &sym).unwrap();

        assert_eq!(
            emulate_hardlink_fallback(
                sym.as_os_str().as_bytes(),
                sym_copy.as_os_str().as_bytes(),
                false,
            ),
            0
        );
        assert!(std::fs::symlink_metadata(&sym_copy)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(
            std::fs::read_link(&sym_copy).unwrap(),
            std::path::PathBuf::from("target.txt")
        );

        assert_eq!(
            emulate_hardlink_fallback(
                sym.as_os_str().as_bytes(),
                deref_copy.as_os_str().as_bytes(),
                true,
            ),
            0
        );
        assert!(!std::fs::symlink_metadata(&deref_copy)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(std::fs::read(&deref_copy).unwrap(), b"hello");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn chown_eperm_emulation_policy() {
        let disabled = VirtCred::disabled();
        assert!(!should_emulate_chown_eperm(&disabled, 0, 0));

        let root = VirtCred::fake_root();
        assert!(should_emulate_chown_eperm(&root, 0, 0));
        assert!(should_emulate_chown_eperm(&root, 1000, 1000));
        assert!(should_emulate_chown_eperm(
            &root,
            u64::from(u32::MAX),
            u64::from(u32::MAX)
        ));

        let user = VirtCred {
            enabled: true,
            uid: 1000,
            gid: 1000,
            groups: vec![1000],
        };
        assert!(should_emulate_chown_eperm(&user, 1000, 1000));
        assert!(should_emulate_chown_eperm(&user, 1000, u64::from(u32::MAX)));
        assert!(should_emulate_chown_eperm(&user, u64::from(u32::MAX), 1000));
        assert!(!should_emulate_chown_eperm(&user, 0, 0));
    }

    #[test]
    fn at_syscall_symlink_follow_policy() {
        let nofollow = libc::AT_SYMLINK_NOFOLLOW as u64;
        assert!(!single_at_follow_symlink(libc::SYS_unlinkat, 0, 0, 0, 0));
        assert!(!single_at_follow_symlink(libc::SYS_mkdirat, 0, 0, 0, 0));
        assert!(single_at_follow_symlink(libc::SYS_utimensat, 0, 0, 0, 0));
        assert!(!single_at_follow_symlink(
            libc::SYS_utimensat,
            0,
            0,
            nofollow,
            0
        ));
        assert!(single_at_follow_symlink(SYS_STATX, 0, 0, 0, 0));
        assert!(!single_at_follow_symlink(SYS_STATX, 0, nofollow, 0, 0));
        assert!(single_at_follow_symlink(SYS_FACCESSAT2, 0, 0, 0, 0));
        assert!(!single_at_follow_symlink(SYS_FACCESSAT2, 0, 0, nofollow, 0));
        assert!(single_at_follow_symlink(SYS_FCHMODAT2, 0, 0, 0, 0));
        assert!(!single_at_follow_symlink(SYS_FCHMODAT2, 0, 0, nofollow, 0));
        assert!(single_at_follow_symlink(libc::SYS_newfstatat, 0, 0, 0, 0));
        assert!(!single_at_follow_symlink(
            libc::SYS_newfstatat,
            0,
            0,
            nofollow,
            0
        ));
        assert!(single_at_follow_symlink(libc::SYS_fchownat, 0, 0, 0, 0));
        assert!(!single_at_follow_symlink(
            libc::SYS_fchownat,
            0,
            0,
            0,
            nofollow
        ));
        assert!(single_at_follow_symlink(
            libc::SYS_openat,
            0,
            libc::O_RDONLY as u64,
            0,
            0
        ));
        assert!(!single_at_follow_symlink(
            libc::SYS_openat,
            0,
            libc::O_NOFOLLOW as u64,
            0,
            0
        ));
        assert!(!single_at_follow_symlink(
            libc::SYS_openat,
            0,
            (libc::O_CREAT | libc::O_EXCL) as u64,
            0,
            0
        ));
        assert!(single_at_follow_symlink(
            libc::SYS_openat,
            0,
            libc::O_CREAT as u64,
            0,
            0
        ));
        assert!(!single_at_follow_symlink(
            SYS_OPENAT2,
            libc::O_NOFOLLOW as u64,
            0,
            0,
            0
        ));
    }

    #[test]
    fn virtual_links_tracks_nlink_and_prunes_unlinked() {
        let base = std::env::temp_dir().join(format!("caracal-vlinks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let a = base.join("a");
        let b = base.join("b");
        let c = base.join("c");
        std::fs::write(&a, b"a").unwrap();
        std::fs::write(&b, b"b").unwrap();
        std::fs::write(&c, b"c").unwrap();
        let ab = a.as_os_str().as_bytes();
        let bb = b.as_os_str().as_bytes();
        let cb = c.as_os_str().as_bytes();

        let mut vl = VirtualLinks::default();
        assert!(vl.is_empty());
        vl.record_link(ab, bb);
        assert_eq!(vl.live_nlink(ab), Some(2));
        assert_eq!(vl.live_nlink(bb), Some(2));

        vl.record_link(ab, cb);
        assert_eq!(vl.live_nlink(ab), Some(3));
        assert_eq!(vl.live_nlink(bb), Some(3));
        assert_eq!(vl.live_nlink(cb), Some(3));

        std::fs::remove_file(&c).unwrap();
        assert_eq!(vl.live_nlink(ab), Some(2));
        assert_eq!(vl.live_nlink(bb), Some(2));

        std::fs::remove_file(&b).unwrap();
        assert_eq!(vl.live_nlink(ab), None);
        assert!(vl.is_empty());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn unix_sock_alias_helpers_and_validation() {
        let base = std::env::temp_dir().join(format!("caracal-sockalias-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let tmp_dir = base.join("tmp");
        std::fs::create_dir_all(&tmp_dir).unwrap();
        let rootfs = base.as_os_str().as_bytes();
        let long_sock = tmp_dir.join(
            "OSL_PIPE_1000_SingleOfficeIPC_885f70dcf33239c69f69681f283dae1f_extra_padding_for_test",
        );
        let long_sock_b = long_sock.as_os_str().as_bytes();

        let (dir_host, alias_host, alias_guest) = unix_sock_alias_paths(rootfs, long_sock_b);
        assert_eq!(dir_host, base.join(".s").as_os_str().as_bytes());
        assert!(alias_guest.starts_with(b"/.s/"));
        assert_eq!(alias_guest.len(), 4 + 24);
        assert!(alias_host.starts_with(&dir_host));
        assert!(alias_host.ends_with(&alias_guest[4..]));

        let (dir_host2, alias_host2, alias_guest2) = unix_sock_alias_paths(rootfs, long_sock_b);
        assert_eq!(dir_host, dir_host2);
        assert_eq!(alias_host, alias_host2);
        assert_eq!(alias_guest, alias_guest2);

        let missing_parent = base.join("no-such-dir").join("sock");
        assert_eq!(
            prepare_long_unix_bind(rootfs, missing_parent.as_os_str().as_bytes(), 108),
            Err(-libc::ENOENT)
        );
        assert_eq!(resolve_long_unix_connect_err(long_sock_b), -libc::ENOENT);

        let dir_path = std::path::Path::new(std::ffi::OsStr::from_bytes(&dir_host));
        let alias_path = std::path::Path::new(std::ffi::OsStr::from_bytes(&alias_host));
        std::fs::create_dir_all(dir_path).unwrap();
        std::fs::write(alias_path, b"stale").unwrap();
        let (prep_host, prep_guest) = prepare_long_unix_bind(rootfs, long_sock_b, 108).unwrap();
        assert_eq!(prep_host, alias_host);
        assert_eq!(prep_guest, alias_guest);
        assert!(!alias_path.exists());

        std::fs::write(&long_sock, b"exists").unwrap();
        assert_eq!(
            prepare_long_unix_bind(rootfs, long_sock_b, 108),
            Err(-libc::EADDRINUSE)
        );
        assert_eq!(
            resolve_long_unix_connect_err(long_sock_b),
            -libc::ECONNREFUSED
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn o_tmpfile_flags_detection() {
        assert!(is_o_tmpfile_flags(O_TMPFILE_MASK));
        assert!(is_o_tmpfile_flags(O_TMPFILE_MASK | (libc::O_RDWR as u64)));
        assert!(!is_o_tmpfile_flags(libc::O_DIRECTORY as u64));
        assert!(!is_o_tmpfile_flags((libc::O_RDWR | libc::O_CREAT) as u64));
    }

    #[test]
    fn virtual_owner_and_stat_offsets() {
        assert_eq!(
            offset_of!(libc::stat, st_gid),
            offset_of!(libc::stat, st_uid) + 4
        );

        let root = VirtCred::fake_root();
        assert_eq!(
            virtual_owner_for_guest_path(&root, Some(b"/home/caracal")),
            (0, 0)
        );
        assert_eq!(virtual_owner_for_guest_path(&root, None), (0, 0));

        let user = VirtCred {
            enabled: true,
            uid: 1000,
            gid: 1000,
            groups: vec![1000],
        };
        assert_eq!(virtual_owner_for_guest_path(&user, Some(b"/")), (0, 0));
        assert_eq!(virtual_owner_for_guest_path(&user, Some(b"/tmp")), (0, 0));
        assert_eq!(
            virtual_owner_for_guest_path(&user, Some(b"/tmp/.X11-unix")),
            (0, 0)
        );
        assert_eq!(
            virtual_owner_for_guest_path(&user, Some(b"/var/tmp")),
            (0, 0)
        );
        assert_eq!(
            virtual_owner_for_guest_path(&user, Some(b"/usr/bin/env")),
            (0, 0)
        );
        assert_eq!(
            virtual_owner_for_guest_path(&user, Some(b"/etc/passwd")),
            (0, 0)
        );
        assert_eq!(
            virtual_owner_for_guest_path(&user, Some(b"/var/lib/dpkg")),
            (0, 0)
        );
        assert_eq!(
            virtual_owner_for_guest_path(&user, Some(b"/var/tmp/session")),
            (1000, 1000)
        );
        assert_eq!(
            virtual_owner_for_guest_path(&user, Some(b"/tmp/dbus-abc")),
            (1000, 1000)
        );
        assert_eq!(
            virtual_owner_for_guest_path(&user, Some(b"/home/caracal")),
            (1000, 1000)
        );
        assert_eq!(
            virtual_owner_for_guest_path(&user, Some(b"/run/user/1000")),
            (1000, 1000)
        );
        assert_eq!(
            virtual_owner_for_guest_path(&user, Some(b"/dev/shm/shm-1")),
            (1000, 1000)
        );
        assert_eq!(virtual_owner_for_guest_path(&user, None), (1000, 1000));
    }

    #[test]
    fn android_blocked_open_path_matching() {
        assert!(is_android_selinux_blocked_static_path(b"/dev"));
        assert!(is_android_selinux_blocked_static_path(b"/dev/udmabuf"));
        assert!(is_android_selinux_blocked_static_path(
            b"/proc/sys/vm/overcommit_memory"
        ));
        assert!(is_android_selinux_blocked_static_path(
            b"/proc/sys/vm/mmap_min_addr"
        ));
        assert!(is_android_selinux_blocked_static_path(
            b"/proc/sys/fs/pipe-max-size"
        ));
        assert!(is_android_selinux_blocked_static_path(
            b"/proc/sys/kernel/osrelease"
        ));
        assert!(is_android_selinux_blocked_static_path(
            b"/proc/sys/kernel/overflowuid"
        ));
        assert!(is_android_selinux_blocked_static_path(
            b"/proc/sys/kernel/overflowgid"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(b"/dev/dri"));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/dev/dri/renderD128"
        ));
        assert!(is_android_selinux_blocked_static_path(b"/dev/dri"));
        assert!(is_android_selinux_blocked_static_path(
            b"/dev/dri/renderD128"
        ));
        assert!(is_android_selinux_blocked_static_path(
            b"/proc/sys/kernel/arch"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/proc/sys/kernel/arch"
        ));
        assert!(is_android_selinux_blocked_static_path(
            b"/proc/sys/fs/binfmt_misc"
        ));
        assert!(is_android_selinux_blocked_static_path(
            b"/proc/sys/fs/binfmt_misc/status"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/proc/sys/fs/binfmt_misc"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/proc/sys/fs/binfmt_misc/status"
        ));
        assert!(is_android_selinux_blocked_static_path(
            b"/proc/sys/kernel/cap_last_cap"
        ));
        assert!(is_android_selinux_blocked_static_path(
            b"/proc/sys/kernel/core_pattern"
        ));
        assert!(is_android_selinux_blocked_static_path(b"/sys/bus"));
        assert!(is_android_selinux_blocked_static_path(b"/sys/class"));
        assert!(is_android_selinux_blocked_static_path(
            b"/proc/pressure/memory"
        ));
        assert!(is_android_selinux_blocked_static_path(
            b"/proc/sys/fs/inotify/max_user_watches"
        ));
        assert!(is_android_selinux_blocked_static_path(
            b"/sys/devices/virtual/dmi"
        ));
        assert!(is_android_selinux_blocked_static_path(
            b"/sys/devices/virtual/dmi/id/product_name"
        ));
        assert!(is_android_selinux_blocked_static_path(b"/sys/class/dmi"));
        assert!(is_android_selinux_blocked_static_path(
            b"/sys/class/dmi/id/bios_date"
        ));
        assert!(is_android_selinux_blocked_static_path(b"/sys/firmware/dmi"));
        assert!(is_android_selinux_blocked_static_path(
            b"/sys/firmware/dmi/tables/DMI"
        ));
        assert!(is_android_selinux_blocked_static_path(
            b"/sys/devices/system/clocksource"
        ));
        assert!(is_android_selinux_blocked_static_path(
            b"/sys/devices/system/clocksource/clocksource0/current_clocksource"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/sys/block/dm-0"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/sys/devices/virtual/block/dm-0/queue"
        ));
        assert!(is_android_selinux_blocked_static_path(b"/sys/block/dm-0"));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/sys/devices/system/clocksource"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/sys/devices/system/clocksource/clocksource0/current_clocksource"
        ));
        assert!(is_android_selinux_blocked_static_path(
            b"/sys/bus/clocksource"
        ));
        assert!(is_android_selinux_blocked_static_path(
            b"/sys/bus/clocksource/devices/clocksource0/current_clocksource"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/sys/bus/clocksource"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/sys/bus/clocksource/devices/clocksource0/current_clocksource"
        ));
        assert!(is_android_selinux_blocked_static_path(b"/dev/snd"));
        assert!(is_android_selinux_blocked_static_path(
            b"/dev/snd/controlC0"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(b"/dev/snd"));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/dev/snd/controlC0"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(b"/proc/net/unix"));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/proc/self/net/unix"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/proc/thread-self/net/tcp"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/proc/1234/net/tcp"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(b"/sys/class/drm"));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/sys/class/drm/card0"
        ));
        assert!(is_android_selinux_blocked_static_path(b"/sys/class/drm"));
        assert!(is_android_selinux_blocked_stat_norm_path(b"/sys/class/net"));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/sys/class/net/lo"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(b"/sys/class/tty"));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/sys/class/tty/tty0"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/sys/devices/virtual/net"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/sys/devices/virtual/net/lo"
        ));
        assert!(is_android_selinux_blocked_static_path(b"/sys/class/net"));
        assert!(is_android_selinux_blocked_static_path(b"/sys/class/tty"));
        assert!(is_android_selinux_blocked_static_path(
            b"/sys/class/tty/tty0"
        ));
        assert!(is_android_selinux_blocked_static_path(
            b"/sys/devices/virtual/net/lo"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/proc/asound/cards"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(b"/proc/bus/pci"));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/proc/bus/pci/devices"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/proc/sys/net/core/somaxconn"
        ));
        assert!(is_android_selinux_blocked_static_path(
            b"/proc/sys/net/core/somaxconn"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(b"/proc/cgroups"));
        assert!(is_android_selinux_blocked_static_path(b"/proc/cgroups"));
        assert!(is_android_selinux_blocked_stat_norm_path(b"/proc/modules"));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/proc/sys/kernel/pid_max"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/proc/tty/drivers"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/sys/block/zram0"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/sys/devices/virtual/block/zram0/mm_stat"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(b"/sys/dev/block"));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/sys/dev/block/254:0"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/sys/dev/block/254:0/queue/rotational"
        ));
        assert!(is_android_selinux_blocked_static_path(b"/sys/dev/block"));
        assert!(is_android_selinux_blocked_static_path(
            b"/sys/dev/block/254:0"
        ));
        assert!(is_android_selinux_blocked_static_path(
            b"/sys/dev/block/254:0/queue/rotational"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(b"/dev/block"));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/dev/block/dm-0"
        ));
        assert!(is_android_selinux_blocked_static_path(b"/dev/block"));
        assert!(is_android_selinux_blocked_static_path(b"/dev/block/dm-0"));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/sys/firmware/acpi"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/sys/firmware/acpi/tables"
        ));
        assert!(is_android_selinux_blocked_static_path(
            b"/sys/firmware/acpi"
        ));
        assert!(is_android_selinux_blocked_static_path(
            b"/sys/firmware/acpi/tables"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/sys/class/power_supply"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/sys/class/power_supply/battery"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/sys/class/thermal"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/sys/devices/virtual/thermal/thermal_zone0/temp"
        ));
        assert!(!is_android_selinux_blocked_stat_norm_path(
            b"/sys/block/sda"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(b"/dev/bus/usb"));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/dev/bus/usb/001/001"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(b"/dev/usb"));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/sys/bus/i2c/devices"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/sys/bus/pci/devices"
        ));
        assert!(is_android_selinux_blocked_stat_norm_path(
            b"/sys/bus/usb/devices"
        ));
        assert!(!is_android_selinux_blocked_stat_norm_path(
            b"/proc/1234/status"
        ));
        assert!(!is_android_selinux_blocked_stat_norm_path(b"/dev/bus"));
        assert!(is_android_selinux_blocked_static_path(
            b"/sys/fs/cgroup/memory.max"
        ));
        assert!(is_android_selinux_blocked_static_path(b"/proc/self/root"));
        assert!(is_android_selinux_blocked_static_path(b"/proc/42/root"));
        assert!(!is_android_selinux_blocked_static_path(b"/dev/null"));
        assert!(!is_android_selinux_blocked_static_path(b"/dev/shm/a"));
        assert!(!is_android_selinux_blocked_static_path(b"/sys/devices"));
        assert!(!is_android_selinux_blocked_static_path(b"/proc/version"));

        assert!(is_android_cgroup_path(b"/sys/fs/cgroup"));
        assert!(is_android_cgroup_path(b"/sys/fs/cgroup/memory.max"));
        assert!(is_android_cgroup_path(b"/dev/cpuset"));
        assert!(is_android_cgroup_path(b"/dev/cpuset/tasks"));
        assert!(is_android_cgroup_path(b"/dev/cpuctl"));
        assert!(is_android_cgroup_path(b"/dev/blkio"));
        assert!(is_android_cgroup_path(b"/dev/memcg"));
        assert!(is_android_cgroup_path(b"/dev/stune"));
        assert!(is_android_selinux_blocked_static_path(b"/dev/cpuset"));
        assert!(is_android_selinux_blocked_static_path(b"/dev/cpuset/tasks"));
        assert!(is_android_selinux_blocked_static_path(b"/dev/cpuctl"));
        assert!(is_android_selinux_blocked_static_path(b"/dev/blkio"));
        assert!(is_android_selinux_blocked_static_path(b"/dev/memcg"));
        assert!(is_android_selinux_blocked_static_path(b"/dev/stune"));
        assert!(!is_android_cgroup_path(b"/sys/fs/cgroup2"));
        assert!(!is_android_cgroup_path(b"/dev/null"));
        assert!(!is_android_cgroup_path(b"/dev/shm/a"));

        assert_eq!(parse_proc_fd_num(b"/proc/self/fd/7"), Some(7));
        assert_eq!(parse_proc_fd_num(b"/proc/1234/fd/42"), Some(42));
        assert_eq!(parse_proc_fd_num(b"/dev/fd/3"), Some(3));
        assert_eq!(parse_proc_fd_num(b"/proc/self/fd/abc"), None);
        assert_eq!(parse_proc_fd_num(b"/proc/abc/fd/3"), None);
        assert_eq!(parse_proc_fd_num(b"/dev/null"), None);
    }

    #[test]
    fn virtual_owner_for_host_fd_path_classifies_paths() {
        let cred = VirtCred {
            enabled: true,
            uid: 1000,
            gid: 1000,
            groups: vec![1000],
        };
        let rootfs = b"/data/user/0/dev.caracal.app/files/rootfs";
        assert_eq!(
            virtual_owner_for_host_fd_path(&cred, rootfs, Some(rootfs)),
            (0, 0)
        );
        assert_eq!(
            virtual_owner_for_host_fd_path(
                &cred,
                rootfs,
                Some(b"/data/user/0/dev.caracal.app/files/rootfs/usr/lib/libc.so.6")
            ),
            (0, 0)
        );
        assert_eq!(
            virtual_owner_for_host_fd_path(
                &cred,
                rootfs,
                Some(b"/data/user/0/dev.caracal.app/files/rootfs/etc/hosts")
            ),
            (0, 0)
        );
        assert_eq!(
            virtual_owner_for_host_fd_path(
                &cred,
                rootfs,
                Some(b"/data/user/0/dev.caracal.app/files/rootfs/var/lib/dpkg/status")
            ),
            (0, 0)
        );
        assert_eq!(
            virtual_owner_for_host_fd_path(
                &cred,
                rootfs,
                Some(b"/data/user/0/dev.caracal.app/files/rootfs/var/tmp/foo")
            ),
            (1000, 1000)
        );
        assert_eq!(
            virtual_owner_for_host_fd_path(
                &cred,
                rootfs,
                Some(b"/data/user/0/dev.caracal.app/files/rootfs/home/caracal/doc.txt")
            ),
            (1000, 1000)
        );
        assert_eq!(
            virtual_owner_for_host_fd_path(&cred, rootfs, Some(b"pipe:[12345]")),
            (1000, 1000)
        );
        assert_eq!(
            virtual_owner_for_host_fd_path(&cred, rootfs, Some(b"socket:[999]")),
            (1000, 1000)
        );
        assert_eq!(
            virtual_owner_for_host_fd_path(&cred, rootfs, Some(b"/memfd:wayland-shm")),
            (1000, 1000)
        );
        assert_eq!(
            virtual_owner_for_host_fd_path(&cred, rootfs, None),
            (1000, 1000)
        );
        assert_eq!(
            virtual_owner_for_host_fd_path(
                &VirtCred::fake_root(),
                rootfs,
                Some(b"/data/user/0/dev.caracal.app/files/rootfs/home/caracal/a")
            ),
            (0, 0)
        );
    }

    #[test]
    fn android_override_bind_unblocks_synthetic_proc_file() {
        let mut paths = PathCtx::new(b"/tmp").expect("PathCtx::new(/tmp)");
        paths.add_default_binds();
        let rootfs_bytes = paths.rootfs.clone();
        let cfg = RunnerCfg {
            paths: Arc::new(Mutex::new(paths)),
            rootfs_bytes,
            v4l2: v4l2::V4l2Manager::new(),
            sysv_ipc: sysv_ipc::SysvIpcManager::new(),
            passcred_seen: AtomicBool::new(false),
            vlinks: Mutex::new(VirtualLinks::default()),
            vlinks_nonempty: AtomicBool::new(false),
            exec_mmap_cache: Mutex::new(ExecMmapCache::new()),
            loader_path: Vec::new(),
            _cwd: Vec::new(),
            cred: VirtCred::disabled(),
            host_uid: 0,
            host_gid: 0,
            landlock_profile: landlock::LandlockProfile::None,
            allow_net: true,
            anon_exec: false,
            verbose: false,
            profile_traps: false,
        };
        let pid = unsafe { libc::getpid() };
        let inotify = b"/proc/sys/fs/inotify/max_user_watches";
        assert!(is_android_selinux_blocked_open(
            &cfg,
            pid,
            libc::AT_FDCWD,
            inotify
        ));
        let uniq = std::env::temp_dir().join(format!("caracal-inotify-{pid}"));
        std::fs::write(&uniq, b"65536\n").unwrap();
        cfg.lock_paths()
            .add_bind(uniq.to_str().unwrap().as_bytes(), inotify)
            .unwrap();
        assert!(!is_android_selinux_blocked_open(
            &cfg,
            pid,
            libc::AT_FDCWD,
            inotify
        ));
        assert!(is_android_selinux_blocked_open(
            &cfg,
            pid,
            libc::AT_FDCWD,
            b"/proc/bus/pci/devices"
        ));
        let _ = std::fs::remove_file(&uniq);
    }

    #[test]
    fn android_devpts_norm_path_matching() {
        assert!(is_android_devpts_norm_path(b"/dev/pts"));
        assert!(is_android_devpts_norm_path(b"/dev/pts/0"));
        assert!(is_android_devpts_norm_path(b"/dev/pts/12"));
        assert!(!is_android_devpts_norm_path(b"/dev/ptmx"));
        assert!(!is_android_devpts_norm_path(b"/dev/pts2"));
        assert!(!is_android_devpts_norm_path(b"/dev/null"));
    }

    #[test]
    fn exec_scratch_accepts_long_shell_args() {
        const {
            assert!(MAX_EXEC_SCRATCH >= 65536);
            assert!(MAX_EXEC_ARGS >= 4096);
        }
    }

    #[test]
    fn maps_parser_selects_only_private_path_backed_vmas() {
        let sample = "\
10000-12000 rw-p 00000000 fe:06 123 /data/data/pkg/files/rootfs/usr/lib/wine/ntdll.dll\n\
20000-22000 rw-p 00000000 00:01 456 /memfd:JITCode:QtQml (deleted)\n\
30000-32000 rw-s 00000000 00:01 789 /memfd:shared-jit (deleted)\n\
40000-42000 rw-p 00000000 00:00 0 \n\
50000-52000 rw-s 00000000 fe:06 999 /data/data/pkg/files/shared.so\n";
        assert!(parse_maps_needs_anon_mprotect(sample, 0x10000, 0x11000));
        assert!(parse_maps_needs_anon_mprotect(sample, 0x20000, 0x22000));
        assert!(!parse_maps_needs_anon_mprotect(sample, 0x30000, 0x31000));
        assert!(!parse_maps_needs_anon_mprotect(sample, 0x40000, 0x41000));
        assert!(!parse_maps_needs_anon_mprotect(sample, 0x50000, 0x51000));
        assert!(!parse_maps_needs_anon_mprotect(sample, 0x10000, 0x31000));
        assert!(!parse_maps_needs_anon_mprotect(sample, 0x60000, 0x61000));
    }

    #[test]
    fn exec_mmap_cache_hits_invalidates_and_evicts() {
        use std::os::unix::io::AsRawFd;

        let pid = unsafe { libc::getpid() };
        let f1_path = std::env::temp_dir().join(format!("caracal-mmap-c1-{pid}"));
        let f2_path = std::env::temp_dir().join(format!("caracal-mmap-c2-{pid}"));
        std::fs::write(&f1_path, vec![0x41u8; 4096]).unwrap();
        std::fs::write(&f2_path, vec![0x42u8; 4096]).unwrap();

        let f1 = std::fs::File::open(&f1_path).unwrap();
        let f2 = std::fs::File::open(&f2_path).unwrap();
        let mut st1 = unsafe { std::mem::zeroed::<libc::stat>() };
        let mut st2 = unsafe { std::mem::zeroed::<libc::stat>() };
        assert_eq!(unsafe { libc::fstat(f1.as_raw_fd(), &mut st1) }, 0);
        assert_eq!(unsafe { libc::fstat(f2.as_raw_fd(), &mut st2) }, 0);

        let mut cache = ExecMmapCache::with_limits(2, 8192);
        let (p1a, _) = cache.map_or_get(f1.as_raw_fd(), &st1, 0, 4096).unwrap();
        let (p1b, _) = cache.map_or_get(f1.as_raw_fd(), &st1, 0, 4096).unwrap();
        assert_eq!(p1a, p1b);
        assert_eq!(cache.hits, 1);
        assert_eq!(cache.misses, 1);

        // Changing file size produces a new cache key.
        let mut st1_resized = st1;
        st1_resized.st_size = 8192;
        let (_p1c, _) = cache
            .map_or_get(f1.as_raw_fd(), &st1_resized, 0, 4096)
            .unwrap();
        assert_eq!(cache.misses, 2);
        assert_eq!(cache.entries.len(), 2);

        // Adding a third entry evicts the least-recently-used mapping.
        let (_p2, _) = cache.map_or_get(f2.as_raw_fd(), &st2, 0, 4096).unwrap();
        assert_eq!(cache.entries.len(), 2);
        assert_eq!(cache.total_bytes, 8192);

        drop(cache);
        let _ = std::fs::remove_file(&f1_path);
        let _ = std::fs::remove_file(&f2_path);
    }

    #[test]
    fn fork_reconcile_preserves_early_child_pending_state() {
        let mut procs = HashMap::new();
        let mut early_exited = HashSet::new();
        let mut alive = 1;
        let root_child = 100;
        let new_pid = 200;

        let mut early = ProcState::new_early(new_pid);
        early.pend = Pend::MmapExecExit;
        early.in_exec_redirect = true;
        early.mmap_len = 8192;
        procs.insert(new_pid, early);

        reconcile_fork_event(
            &mut procs,
            &mut early_exited,
            &mut alive,
            new_pid,
            b"/bin/sh".to_vec(),
        );
        assert_eq!(alive, 2);
        let ps = procs.get(&new_pid).unwrap();
        assert!(ps.known_from_fork);
        assert_eq!(ps.pend, Pend::MmapExecExit);
        assert!(ps.in_exec_redirect);
        assert_eq!(ps.mmap_len, 8192);
        assert_eq!(ps.guest_exe, b"/bin/sh");

        // Backfill does not overwrite an already-set guest_exe.
        procs.get_mut(&new_pid).unwrap().guest_exe = b"/usr/bin/env".to_vec();
        reconcile_fork_event(
            &mut procs,
            &mut early_exited,
            &mut alive,
            new_pid,
            b"/bin/sh".to_vec(),
        );
        assert_eq!(alive, 2);
        assert_eq!(procs.get(&new_pid).unwrap().guest_exe, b"/usr/bin/env");

        reconcile_exit_event(
            &mut procs,
            &mut early_exited,
            &mut alive,
            root_child,
            new_pid,
        );
        assert_eq!(alive, 1);
        assert!(!procs.contains_key(&new_pid));
        assert!(early_exited.is_empty());
    }

    #[test]
    fn fork_reconcile_handles_early_child_exit() {
        let mut procs = HashMap::new();
        let mut early_exited = HashSet::new();
        let mut alive = 1;
        let root_child = 100;
        let new_pid = 300;

        procs.insert(new_pid, ProcState::new_early(new_pid));
        reconcile_exit_event(
            &mut procs,
            &mut early_exited,
            &mut alive,
            root_child,
            new_pid,
        );
        assert_eq!(alive, 1);
        assert!(!procs.contains_key(&new_pid));
        assert!(early_exited.contains(&new_pid));

        reconcile_fork_event(
            &mut procs,
            &mut early_exited,
            &mut alive,
            new_pid,
            b"/bin/true".to_vec(),
        );
        assert_eq!(alive, 1);
        assert!(!procs.contains_key(&new_pid));
        assert!(early_exited.is_empty());
    }

    #[test]
    fn pend_injected_syscall_classification() {
        assert!(Pend::MmapMprotectEnter.is_injected_syscall());
        assert!(Pend::MmapMprotectExit.is_injected_syscall());
        assert!(Pend::MprotectAnonFinalEnter.is_injected_syscall());
        assert!(Pend::MprotectAnonFinalExit.is_injected_syscall());
        assert!(Pend::SigsysEnter.is_injected_syscall());
        assert!(Pend::SigsysExit.is_injected_syscall());
        assert!(!Pend::None.is_injected_syscall());
        assert!(!Pend::MmapExecExit.is_injected_syscall());
        assert!(!Pend::EmuRet.is_injected_syscall());
        assert!(!Pend::Getcwd.is_injected_syscall());
        assert!(!Pend::StatFixup.is_injected_syscall());
    }

    #[test]
    fn effective_stat_owner_and_statx_mask_skip() {
        assert!(!statx_requests_owner(0));
        assert!(!statx_requests_owner(0x0000_0001 | 0x0000_0002));
        assert!(statx_requests_owner(STATX_UID));
        assert!(statx_requests_owner(STATX_GID));
        assert!(statx_requests_owner(STATX_UID | STATX_GID | 0x0000_0100));

        let mut paths = PathCtx::new(b"/tmp").expect("PathCtx::new(/tmp)");
        paths.add_default_binds();
        let rootfs_bytes = paths.rootfs.clone();
        let cfg = RunnerCfg {
            paths: Arc::new(Mutex::new(paths)),
            rootfs_bytes,
            v4l2: v4l2::V4l2Manager::new(),
            sysv_ipc: sysv_ipc::SysvIpcManager::new(),
            passcred_seen: AtomicBool::new(false),
            vlinks: Mutex::new(VirtualLinks::default()),
            vlinks_nonempty: AtomicBool::new(false),
            exec_mmap_cache: Mutex::new(ExecMmapCache::new()),
            loader_path: Vec::new(),
            _cwd: Vec::new(),
            cred: VirtCred::disabled(),
            host_uid: 1000,
            host_gid: 1000,
            landlock_profile: landlock::LandlockProfile::None,
            allow_net: true,
            anon_exec: false,
            verbose: false,
            profile_traps: false,
        };
        assert_eq!(effective_stat_owner(&cfg, (1000, 1000)), None);
        assert_eq!(effective_stat_owner(&cfg, (0, 0)), Some((0, 0)));
        assert_eq!(effective_stat_owner(&cfg, (1000, 0)), Some((1000, 0)));
        assert_eq!(effective_stat_owner(&cfg, (0, 1000)), Some((0, 1000)));
    }

    #[test]
    fn protected_normalized_system_path_and_exec_mmap_limits() {
        assert!(is_protected_normalized_system_path(b"/usr"));
        assert!(is_protected_normalized_system_path(b"/usr/bin/ls"));
        assert!(is_protected_normalized_system_path(b"/var/lib/dpkg/status"));
        assert!(!is_protected_normalized_system_path(b"/usrlocal/bin"));
        assert!(!is_protected_normalized_system_path(b"/home/user/file"));
        assert!(!is_protected_normalized_system_path(b"/tmp/scratch"));
        assert_eq!(
            is_protected_system_path(b"/usr/share/../bin/ls"),
            is_protected_normalized_system_path(b"/usr/bin/ls")
        );

        let cache = ExecMmapCache::new();
        assert_eq!(cache.max_entries, 128);
        assert_eq!(cache.max_total_bytes, 256 * 1024 * 1024);
        assert_eq!(MAX_EXEC_MMAP_SINGLE_BYTES, 64 * 1024 * 1024);
    }

    #[test]
    fn proc_exe_target_and_status_tgid_ppid_parsing() {
        assert_eq!(parse_proc_exe_target_pid(b"/proc/self/exe", 42), Some(42));
        assert_eq!(
            parse_proc_exe_target_pid(b"/proc/thread-self/exe", 42),
            Some(42)
        );
        assert_eq!(parse_proc_exe_target_pid(b"/proc/1234/exe", 42), Some(1234));
        assert_eq!(parse_proc_exe_target_pid(b"/proc/0/exe", 42), None);
        assert_eq!(parse_proc_exe_target_pid(b"/proc/abc/exe", 42), None);
        assert_eq!(parse_proc_exe_target_pid(b"/proc/1234/maps", 42), None);
        assert_eq!(parse_proc_exe_target_pid(b"/usr/bin/env", 42), None);

        let status = b"Name:\tqq\nState:\tS (sleeping)\nTgid:\t4100\nPid:\t4112\nPPid:\t3900\n";
        assert_eq!(
            parse_proc_status_tgid_ppid_bytes(status),
            (Some(4100), Some(3900))
        );
        assert_eq!(
            parse_proc_status_tgid_ppid_bytes(b"Name:\tqq\n"),
            (None, None)
        );
        assert_eq!(
            parse_proc_status_tgid_ppid_bytes(b"Tgid:\tbad\nPPid:\t0\n"),
            (None, None)
        );

        let early = ProcState::new_early_with_exe(4112, b"/opt/QQ/qq".to_vec());
        assert_eq!(early.guest_exe, b"/opt/QQ/qq");
        assert!(!early.known_from_fork);
    }

    #[test]
    fn rewind_sigsys_enter_regs_restores_original_nr_and_pc() {
        let mut cr = CaracalRegs::default();
        #[cfg(target_arch = "x86_64")]
        {
            cr.r.orig_rax = libc::SYS_poll as u64;
            cr.r.rip = 0x5002;
            rewind_sigsys_enter_regs(&mut cr);
            assert_eq!(cr.r.orig_rax, libc::SYS_poll as u64);
            assert_eq!(cr.r.rax, libc::SYS_poll as u64);
            assert_eq!(cr.r.rip, 0x5000);
        }
        #[cfg(target_arch = "aarch64")]
        {
            cr.r.regs[8] = libc::SYS_ppoll as u64;
            cr.r.pc = 0x5004;
            rewind_sigsys_enter_regs(&mut cr);
            assert_eq!(cr.r.regs[8], libc::SYS_ppoll as u64);
            assert_eq!(cr.pending_nr, libc::SYS_ppoll as i32);
            assert!(cr.nr_dirty);
            assert_eq!(cr.r.pc, 0x5000);
        }
    }

    #[test]
    fn pseudo_abs_candidate_ignores_dotfiles_and_detects_dot_segments() {
        assert!(!is_pseudo_abs_candidate(
            b"/home/caracal/.config/QQ/config.json"
        ));
        assert!(!is_pseudo_abs_candidate(b"/home/caracal/.cache/fontconfig"));
        assert!(!is_pseudo_abs_candidate(b"/tmp/.X11-unix/X1"));
        assert!(!is_pseudo_abs_candidate(b"/usr/bin/ls"));
        assert!(is_pseudo_abs_candidate(b"/proc/self/status"));
        assert!(is_pseudo_abs_candidate(b"/sys/class/net"));
        assert!(is_pseudo_abs_candidate(b"/dev/null"));
        assert!(is_pseudo_abs_candidate(b"//etc/passwd"));
        assert!(is_pseudo_abs_candidate(b"/home/caracal/."));
        assert!(is_pseudo_abs_candidate(b"/home/caracal/./foo"));
        assert!(is_pseudo_abs_candidate(b"/home/caracal/.."));
        assert!(is_pseudo_abs_candidate(b"/home/caracal/../etc/passwd"));
        assert!(is_pseudo_abs_candidate(b"/home/.hidden/../etc"));
    }

    #[test]
    fn exit_regs_get_skip_never_bypasses_sigsys_restore() {
        assert!(can_skip_exit_regs_get(Pend::None, false));
        assert!(!can_skip_exit_regs_get(Pend::None, true));
        assert!(!can_skip_exit_regs_get(Pend::SigsysRestore, false));
        assert!(!can_skip_exit_regs_get(Pend::SigsysRestore, true));
        assert!(can_skip_exit_regs_get(Pend::MmapMprotectExit, false));
        assert!(!can_skip_exit_regs_get(Pend::MmapMprotectExit, true));
        assert!(can_skip_exit_regs_get(Pend::MmapMprotectEnter, true));
        assert!(can_skip_exit_regs_get(Pend::MprotectAnonFinalEnter, true));
        assert!(can_skip_exit_regs_get(Pend::SigsysEnter, true));
        assert!(!can_skip_exit_regs_get(Pend::Readlink, false));
        assert!(!can_skip_exit_regs_get(Pend::StatFixup, false));
        assert!(!can_skip_exit_regs_get(Pend::RestoreOne, false));
    }

    #[test]
    fn resume_req_for_uses_cont_for_none_and_shmat_open_seccomp() {
        assert_eq!(resume_req_for(None), libc::PTRACE_CONT);
        let mut ps = ProcState::new(1234, Vec::new());
        assert_eq!(resume_req_for(Some(&ps)), libc::PTRACE_CONT);
        ps.pend = Pend::ShmatOpenSeccomp;
        assert_eq!(resume_req_for(Some(&ps)), libc::PTRACE_CONT);
        ps.pend = Pend::ShmatOpenExit;
        assert_eq!(resume_req_for(Some(&ps)), libc::PTRACE_SYSCALL);
        ps.pend = Pend::RecvmsgCred;
        assert_eq!(resume_req_for(Some(&ps)), libc::PTRACE_SYSCALL);
    }

    #[test]
    fn loader_prot_spans_preserves_overlapping_16k_boundary_pages() {
        use core::mem::MaybeUninit;
        use loader_prot_spans::{compute_prot_spans, SegSpan, MAX_OUT_SPANS, MAX_SEG_SPANS};
        const { assert!(MAX_SEG_SPANS > 0 && MAX_OUT_SPANS >= MAX_SEG_SPANS * 2) };
        let rx = (libc::PROT_READ | libc::PROT_EXEC) as i64;
        let rw = (libc::PROT_READ | libc::PROT_WRITE) as i64;
        let rwx = rx | rw;
        let mut out = [const { MaybeUninit::<SegSpan>::uninit() }; MAX_OUT_SPANS];

        // Disjoint segments stay separate.
        let disjoint = [
            SegSpan {
                start: 0x0,
                end: 0x4000,
                prot: rx,
            },
            SegSpan {
                start: 0x8000,
                end: 0xc000,
                prot: rw,
            },
        ];
        let n = compute_prot_spans(&disjoint, &mut out);
        let got: Vec<SegSpan> = out[..n]
            .iter()
            .map(|s| unsafe { s.assume_init() })
            .collect();
        assert_eq!(got.as_slice(), &disjoint);

        // Adjacent 4 KB-aligned segments sharing a 16 KB page boundary OR permissions.
        let overlap = [
            SegSpan {
                start: 0x0,
                end: 0x24000,
                prot: rx,
            },
            SegSpan {
                start: 0x20000,
                end: 0x28000,
                prot: rw,
            },
        ];
        let n = compute_prot_spans(&overlap, &mut out);
        let got: Vec<SegSpan> = out[..n]
            .iter()
            .map(|s| unsafe { s.assume_init() })
            .collect();
        assert_eq!(
            got.as_slice(),
            &[
                SegSpan {
                    start: 0x0,
                    end: 0x20000,
                    prot: rx
                },
                SegSpan {
                    start: 0x20000,
                    end: 0x24000,
                    prot: rwx
                },
                SegSpan {
                    start: 0x24000,
                    end: 0x28000,
                    prot: rw
                },
            ]
        );

        // Unsorted identical-prot adjacent segments coalesce cleanly.
        let adj = [
            SegSpan {
                start: 0x4000,
                end: 0x8000,
                prot: rx,
            },
            SegSpan {
                start: 0x0,
                end: 0x4000,
                prot: rx,
            },
        ];
        let n = compute_prot_spans(&adj, &mut out);
        let got: Vec<SegSpan> = out[..n]
            .iter()
            .map(|s| unsafe { s.assume_init() })
            .collect();
        assert_eq!(
            got.as_slice(),
            &[SegSpan {
                start: 0x0,
                end: 0x8000,
                prot: rx
            }]
        );
    }
}
