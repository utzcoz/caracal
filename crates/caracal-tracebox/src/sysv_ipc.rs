//! SysV IPC (`shm*`/`sem*`) and `SCM_CREDENTIALS` emulation inside `caracal-tracebox`.
//!
//! Eliminates the need to inject `LD_PRELOAD=libcaracal_shim.so` into guest processes.
//! Shared memory segments and semaphore sets are backed by files under the guest's
//! `CARACAL_IPC_DIR` (falling back to `<rootfs>/dev/shm` or `<rootfs>/tmp`), so segments
//! remain shareable across independent `caracal-tracebox` instances (e.g., XWayland
//! MIT-SHM between `:slot_N` and `caracal-compositor`).

use std::collections::HashMap;
use std::ffi::CString;
use std::mem::size_of;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr;
use std::sync::atomic::{AtomicI32, AtomicI64, AtomicU16, AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::mem_io::{errno, mem_read, mem_write};
use crate::path_translate::PathCtx;

// Linux 64-bit SysV IPC syscall numbers (portable across glibc and Android bionic).
#[cfg(target_arch = "x86_64")]
pub const SYS_SHMGET: libc::c_long = 29;
#[cfg(target_arch = "x86_64")]
pub const SYS_SHMAT: libc::c_long = 30;
#[cfg(target_arch = "x86_64")]
pub const SYS_SHMCTL: libc::c_long = 31;
#[cfg(target_arch = "x86_64")]
pub const SYS_SHMDT: libc::c_long = 67;
#[cfg(target_arch = "x86_64")]
pub const SYS_SEMGET: libc::c_long = 64;
#[cfg(target_arch = "x86_64")]
pub const SYS_SEMOP: libc::c_long = 65;
#[cfg(target_arch = "x86_64")]
pub const SYS_SEMCTL: libc::c_long = 66;
#[cfg(target_arch = "x86_64")]
pub const SYS_SEMTIMEDOP: libc::c_long = 220;

#[cfg(target_arch = "aarch64")]
pub const SYS_SEMGET: libc::c_long = 190;
#[cfg(target_arch = "aarch64")]
pub const SYS_SEMCTL: libc::c_long = 191;
#[cfg(target_arch = "aarch64")]
pub const SYS_SEMTIMEDOP: libc::c_long = 192;
#[cfg(target_arch = "aarch64")]
pub const SYS_SEMOP: libc::c_long = 193;
#[cfg(target_arch = "aarch64")]
pub const SYS_SHMGET: libc::c_long = 194;
#[cfg(target_arch = "aarch64")]
pub const SYS_SHMCTL: libc::c_long = 195;
#[cfg(target_arch = "aarch64")]
pub const SYS_SHMAT: libc::c_long = 196;
#[cfg(target_arch = "aarch64")]
pub const SYS_SHMDT: libc::c_long = 197;

pub const IPC_PRIVATE: i32 = 0;
pub const IPC_CREAT: i32 = 0o1000;
pub const IPC_EXCL: i32 = 0o2000;
pub const IPC_NOWAIT: i32 = 0o4000;
pub const SEM_UNDO: i32 = 0x1000;
pub const IPC_RMID: i32 = 0;
pub const IPC_SET: i32 = 1;
pub const IPC_STAT: i32 = 2;
pub const IPC_64: i32 = 0x100;

pub const SHM_RDONLY: i32 = 0o10000;
pub const SHM_RND: i32 = 0o20000;

pub const CMD_GETPID: i32 = 11;
pub const CMD_GETVAL: i32 = 12;
pub const CMD_GETALL: i32 = 13;
pub const CMD_SETVAL: i32 = 16;
pub const CMD_SETALL: i32 = 17;

pub const SHM_ID_BASE: i32 = 0x10000;
pub const SEM_ID_BASE: i32 = 0x20000;
pub const MAX_SEM_NUM: usize = 64;
const MAX_SEM_OPS: usize = 128;
const SEM_STATE_MAGIC: u32 = 0x4353_454d; // "CSEM"
pub const MAX_CTRL_COPY: usize = 4096;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LinuxSembuf {
    pub sem_num: u16,
    pub sem_op: i16,
    pub sem_flg: i16,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LinuxIpc64Perm {
    pub key: i32,
    pub uid: u32,
    pub gid: u32,
    pub cuid: u32,
    pub cgid: u32,
    pub mode: u32,
    pub seq: u16,
    pub __pad1: u16,
    pub __pad2: u32,
    pub __unused1: u64,
    pub __unused2: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LinuxShmid64Ds {
    pub shm_perm: LinuxIpc64Perm,
    pub shm_segsz: usize,
    pub shm_atime: i64,
    pub shm_dtime: i64,
    pub shm_ctime: i64,
    pub shm_cpid: i32,
    pub shm_lpid: i32,
    pub shm_nattch: u64,
    pub __unused4: u64,
    pub __unused5: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LinuxSemid64Ds {
    pub sem_perm: LinuxIpc64Perm,
    pub sem_otime: i64,
    #[cfg(target_arch = "x86_64")]
    pub __sem_otime_high: u64,
    pub sem_ctime: i64,
    #[cfg(target_arch = "x86_64")]
    pub __sem_ctime_high: u64,
    pub sem_nsems: u64,
    pub __unused3: u64,
    pub __unused4: u64,
}

const _: () = assert!(size_of::<LinuxSembuf>() == 6);
const _: () = assert!(size_of::<LinuxIpc64Perm>() == 48);
const _: () = assert!(size_of::<LinuxShmid64Ds>() == 112);
#[cfg(target_arch = "x86_64")]
const _: () = assert!(size_of::<LinuxSemid64Ds>() == 104);
#[cfg(target_arch = "aarch64")]
const _: () = assert!(size_of::<LinuxSemid64Ds>() == 88);

/// Three-state futex mutex stored inside `MAP_SHARED` semaphore backing files.
#[repr(C)]
struct FutexMutex {
    state: AtomicU32,
}

impl FutexMutex {
    const fn new() -> Self {
        Self {
            state: AtomicU32::new(0),
        }
    }

    fn lock(&self) {
        if self
            .state
            .compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
        {
            return;
        }
        loop {
            if self.state.swap(2, Ordering::Acquire) == 0 {
                return;
            }
            unsafe {
                let _ = libc::syscall(
                    libc::SYS_futex,
                    (&self.state as *const AtomicU32).cast::<u32>(),
                    libc::FUTEX_WAIT,
                    2u32,
                    ptr::null::<libc::timespec>(),
                    ptr::null::<u32>(),
                    0 as libc::c_int,
                );
            }
        }
    }

    fn unlock(&self) {
        if self.state.swap(0, Ordering::Release) == 2 {
            unsafe {
                let _ = libc::syscall(
                    libc::SYS_futex,
                    (&self.state as *const AtomicU32).cast::<u32>(),
                    libc::FUTEX_WAKE,
                    1 as libc::c_int,
                    ptr::null::<libc::timespec>(),
                    ptr::null::<u32>(),
                    0 as libc::c_int,
                );
            }
        }
    }
}

struct FutexGuard<'a>(&'a FutexMutex);

impl<'a> FutexGuard<'a> {
    fn acquire(mu: &'a FutexMutex) -> Self {
        mu.lock();
        Self(mu)
    }
}

impl Drop for FutexGuard<'_> {
    fn drop(&mut self) {
        self.0.unlock();
    }
}

fn unix_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(1, |d| (d.as_secs() as i64).max(1))
}

#[repr(C)]
struct SemFileState {
    magic: AtomicU32,
    nsems: u32,
    lock: FutexMutex,
    wait_seq: AtomicU32,
    otime: AtomicI64,
    ctime: AtomicI64,
    vals: [AtomicI32; MAX_SEM_NUM],
    pids: [AtomicU16; MAX_SEM_NUM],
}

#[derive(Clone)]
struct ShmEntry {
    key: i32,
    size: usize,
    host_path: Vec<u8>,
    key_path: Option<Vec<u8>>,
    attach_count: u64,
    rmid: bool,
    cpid: i32,
    lpid: i32,
    owned_by_us: bool,
}

struct SemEntry {
    key: i32,
    host_path: Vec<u8>,
    key_path: Option<Vec<u8>>,
    fd: libc::c_int,
    state: *mut SemFileState,
}

// SAFETY: Access to `SemEntry` is serialized by `SysvIpcManager::inner` mutex,
// and `SemFileState` uses atomics plus a process-shared `FutexMutex`.
unsafe impl Send for SemEntry {}

impl Drop for SemEntry {
    fn drop(&mut self) {
        if !self.state.is_null() {
            unsafe {
                let _ = libc::munmap(self.state.cast(), size_of::<SemFileState>());
            }
            self.state = ptr::null_mut();
        }
        if self.fd >= 0 {
            unsafe {
                libc::close(self.fd);
            }
            self.fd = -1;
        }
    }
}

#[derive(Clone, Debug)]
pub struct SemWaitState {
    pub semid: i32,
    pub sops: Vec<LinuxSembuf>,
    pub deadline: Option<Instant>,
    pub slice_ms: u64,
    pub scratch_ts_addr: u64,
}

impl SemWaitState {
    pub fn next_timespec(&mut self) -> Option<libc::timespec> {
        let dur = if let Some(dl) = self.deadline {
            let now = Instant::now();
            if now >= dl {
                return None;
            }
            dl.duration_since(now)
                .min(Duration::from_millis(self.slice_ms))
        } else {
            Duration::from_millis(self.slice_ms)
        };
        // Step polling slice 1 -> 2 -> 5 ms to stay responsive without burning CPU.
        self.slice_ms = match self.slice_ms {
            0 | 1 => 2,
            2 => 5,
            _ => 5,
        };
        Some(libc::timespec {
            tv_sec: dur.as_secs() as libc::time_t,
            tv_nsec: dur.subsec_nanos() as libc::c_long,
        })
    }
}

#[derive(Default)]
struct IpcInner {
    next_seq: u32,
    shm: HashMap<i32, ShmEntry>,
    shm_key_to_id: HashMap<i32, i32>,
    attachments: HashMap<(libc::pid_t, u64), (i32, usize)>,
    sem: HashMap<i32, SemEntry>,
    sem_key_to_id: HashMap<i32, i32>,
    sem_undo: HashMap<(libc::pid_t, i32, u16), i32>,
}

pub struct SysvIpcManager {
    inner: Mutex<IpcInner>,
}

impl Default for SysvIpcManager {
    fn default() -> Self {
        Self::new()
    }
}

impl SysvIpcManager {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(IpcInner::default()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, IpcInner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn alloc_id(inner: &mut IpcInner, base: i32) -> i32 {
        let seq = inner.next_seq;
        inner.next_seq = inner.next_seq.wrapping_add(1) & 0x0fff;
        let pid_part = (unsafe { libc::getpid() as u32 } & 0x7fff) << 12;
        let raw = (pid_part | seq) & 0x1fff_ffff;
        base.saturating_add(raw as i32)
    }

    pub fn is_sysv_syscall(nr: libc::c_long) -> bool {
        matches!(
            nr,
            SYS_SHMGET
                | SYS_SHMAT
                | SYS_SHMCTL
                | SYS_SHMDT
                | SYS_SEMGET
                | SYS_SEMOP
                | SYS_SEMTIMEDOP
                | SYS_SEMCTL
        )
    }

    pub fn shmget(
        &self,
        pid: libc::pid_t,
        paths: &PathCtx,
        key: i32,
        size: usize,
        shmflg: i32,
    ) -> i64 {
        let Some((host_dir, _)) = resolve_ipc_dirs(pid, paths) else {
            return -(libc::ENOSPC as i64);
        };
        let mode = effective_ipc_mode(shmflg);
        let mut inner = self.lock();

        if key != IPC_PRIVATE {
            if let Some(&existing_id) = inner.shm_key_to_id.get(&key) {
                if let Some(entry) = inner.shm.get(&existing_id) {
                    if !entry.rmid {
                        if (shmflg & IPC_CREAT) != 0 && (shmflg & IPC_EXCL) != 0 {
                            return -(libc::EEXIST as i64);
                        }
                        if size > entry.size {
                            return -(libc::EINVAL as i64);
                        }
                        return i64::from(existing_id);
                    }
                }
            }
            let key_path = join_ipc_file(&host_dir, "caracal_shmkey_", key as u32);
            if let Some((found_id, found_entry)) = probe_or_create_keyed_shm(
                pid, &host_dir, &key_path, key, size, shmflg, mode, &mut inner,
            ) {
                match found_id {
                    Ok(id) => {
                        if let Some(e) = found_entry {
                            inner.shm.insert(id, e);
                        }
                        inner.shm_key_to_id.insert(key, id);
                        return i64::from(id);
                    }
                    Err(err) => return -(err as i64),
                }
            }
        }

        if size == 0 {
            return -(libc::EINVAL as i64);
        }
        let Some((shmid, host_path)) = create_backing_file(
            &host_dir,
            "caracal_shmid_",
            SHM_ID_BASE,
            size as i64,
            mode,
            &mut inner,
        ) else {
            return -(libc::ENOSPC as i64);
        };
        inner.shm.insert(
            shmid,
            ShmEntry {
                key,
                size,
                host_path,
                key_path: None,
                attach_count: 0,
                rmid: false,
                cpid: pid,
                lpid: pid,
                owned_by_us: true,
            },
        );
        i64::from(shmid)
    }

    pub fn prepare_shmat(
        &self,
        pid: libc::pid_t,
        paths: &PathCtx,
        shmid: i32,
        shmflg: i32,
    ) -> Result<(Vec<u8>, usize, i32), i32> {
        let mut inner = self.lock();
        if let std::collections::hash_map::Entry::Vacant(e) = inner.shm.entry(shmid) {
            if let Some((host_dir, _)) = resolve_ipc_dirs(pid, paths) {
                let host_path = join_ipc_file(&host_dir, "caracal_shmid_", shmid as u32);
                if let Some(size) = stat_file_size(&host_path) {
                    e.insert(ShmEntry {
                        key: IPC_PRIVATE,
                        size,
                        host_path,
                        key_path: None,
                        attach_count: 0,
                        rmid: false,
                        cpid: 0,
                        lpid: pid,
                        owned_by_us: false,
                    });
                }
            }
        }
        let Some(entry) = inner.shm.get(&shmid) else {
            return Err(libc::EINVAL);
        };
        let prot = if (shmflg & SHM_RDONLY) != 0 {
            libc::PROT_READ
        } else {
            libc::PROT_READ | libc::PROT_WRITE
        };
        Ok((entry.host_path.clone(), entry.size, prot))
    }

    pub fn record_shmat(
        &self,
        tgid: libc::pid_t,
        pid: libc::pid_t,
        addr: u64,
        shmid: i32,
        size: usize,
    ) {
        let mut inner = self.lock();
        inner.attachments.insert((tgid, addr), (shmid, size));
        if let Some(entry) = inner.shm.get_mut(&shmid) {
            entry.attach_count = entry.attach_count.saturating_add(1);
            entry.lpid = pid;
        }
    }

    pub fn lookup_shmdt(&self, tgid: libc::pid_t, addr: u64) -> Option<(i32, usize)> {
        self.lock().attachments.get(&(tgid, addr)).copied()
    }

    pub fn finish_shmdt(&self, tgid: libc::pid_t, pid: libc::pid_t, addr: u64) {
        let mut inner = self.lock();
        let Some((shmid, _size)) = inner.attachments.remove(&(tgid, addr)) else {
            return;
        };
        let mut remove_path = None;
        if let Some(entry) = inner.shm.get_mut(&shmid) {
            entry.attach_count = entry.attach_count.saturating_sub(1);
            entry.lpid = pid;
            if entry.rmid && entry.attach_count == 0 {
                remove_path = Some(entry.host_path.clone());
            }
        }
        if let Some(path) = remove_path {
            unlink_bytes(&path);
            inner.shm.remove(&shmid);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn shmctl(
        &self,
        pid: libc::pid_t,
        paths: &PathCtx,
        shmid: i32,
        cmd_raw: i32,
        buf_addr: u64,
        virt_uid: u32,
        virt_gid: u32,
    ) -> i64 {
        let cmd = cmd_raw & !IPC_64;
        match cmd {
            IPC_RMID => {
                let mut inner = self.lock();
                if let Some(entry) = inner.shm.get_mut(&shmid) {
                    entry.rmid = true;
                    let key_to_rm = entry.key_path.take().map(|kp| (kp, entry.key));
                    let remove_hp = (entry.attach_count == 0).then(|| entry.host_path.clone());
                    if let Some((kp, key)) = key_to_rm {
                        unlink_bytes(&kp);
                        inner.shm_key_to_id.remove(&key);
                    }
                    if let Some(hp) = remove_hp {
                        unlink_bytes(&hp);
                        inner.shm.remove(&shmid);
                    }
                    0
                } else if let Some((host_dir, _)) = resolve_ipc_dirs(pid, paths) {
                    let hp = join_ipc_file(&host_dir, "caracal_shmid_", shmid as u32);
                    if stat_file_size(&hp).is_some() {
                        unlink_bytes(&hp);
                        0
                    } else {
                        -(libc::EINVAL as i64)
                    }
                } else {
                    -(libc::EINVAL as i64)
                }
            }
            IPC_STAT => {
                if buf_addr == 0 {
                    return -(libc::EFAULT as i64);
                }
                let inner = self.lock();
                let (key, size, nattch, cpid, lpid) = if let Some(entry) = inner.shm.get(&shmid) {
                    (
                        entry.key,
                        entry.size,
                        entry.attach_count,
                        entry.cpid,
                        entry.lpid,
                    )
                } else {
                    drop(inner);
                    let Some((host_dir, _)) = resolve_ipc_dirs(pid, paths) else {
                        return -(libc::EINVAL as i64);
                    };
                    let hp = join_ipc_file(&host_dir, "caracal_shmid_", shmid as u32);
                    let Some(size) = stat_file_size(&hp) else {
                        return -(libc::EINVAL as i64);
                    };
                    (IPC_PRIVATE, size, 0, 0, 0)
                };
                let ds = LinuxShmid64Ds {
                    shm_perm: LinuxIpc64Perm {
                        key,
                        uid: virt_uid,
                        gid: virt_gid,
                        cuid: virt_uid,
                        cgid: virt_gid,
                        mode: 0o600,
                        seq: (shmid & 0xffff) as u16,
                        ..LinuxIpc64Perm::default()
                    },
                    shm_segsz: size,
                    shm_cpid: cpid,
                    shm_lpid: lpid,
                    shm_nattch: nattch,
                    ..LinuxShmid64Ds::default()
                };
                let bytes = unsafe {
                    std::slice::from_raw_parts(
                        (&ds as *const LinuxShmid64Ds).cast::<u8>(),
                        size_of::<LinuxShmid64Ds>(),
                    )
                };
                if mem_write(pid, buf_addr, bytes).is_err() {
                    -(libc::EFAULT as i64)
                } else {
                    0
                }
            }
            IPC_SET => 0,
            _ => 0,
        }
    }

    pub fn semget(
        &self,
        pid: libc::pid_t,
        paths: &PathCtx,
        key: i32,
        nsems: i32,
        semflg: i32,
    ) -> i64 {
        if nsems < 0 || (nsems as usize) > MAX_SEM_NUM {
            return -(libc::EINVAL as i64);
        }
        let Some((host_dir, _)) = resolve_ipc_dirs(pid, paths) else {
            return -(libc::ENOSPC as i64);
        };
        let mode = effective_ipc_mode(semflg);
        let mut inner = self.lock();

        if key != IPC_PRIVATE {
            if let Some(&existing_id) = inner.sem_key_to_id.get(&key) {
                if inner.sem.contains_key(&existing_id) {
                    if (semflg & IPC_CREAT) != 0 && (semflg & IPC_EXCL) != 0 {
                        return -(libc::EEXIST as i64);
                    }
                    return i64::from(existing_id);
                }
            }
            let key_path = join_ipc_file(&host_dir, "caracal_semkey_", key as u32);
            match probe_or_create_keyed_sem(
                &host_dir, &key_path, key, nsems, semflg, mode, &mut inner,
            ) {
                Ok(id) => {
                    inner.sem_key_to_id.insert(key, id);
                    return i64::from(id);
                }
                Err(err) => return -(err as i64),
            }
        }

        if nsems == 0 {
            return -(libc::EINVAL as i64);
        }
        let Some((semid, entry)) =
            create_sem_entry(&host_dir, IPC_PRIVATE, nsems, None, mode, &mut inner)
        else {
            return -(libc::ENOSPC as i64);
        };
        inner.sem.insert(semid, entry);
        i64::from(semid)
    }

    pub fn try_apply_semops(
        &self,
        pid: libc::pid_t,
        tgid: libc::pid_t,
        paths: &PathCtx,
        semid: i32,
        sops: &[LinuxSembuf],
    ) -> Result<bool, i32> {
        if sops.is_empty() {
            return Ok(true);
        }
        let state_ptr = self.ensure_sem_mapped(pid, paths, semid)?;
        let st = unsafe { &*state_ptr };
        let _guard = FutexGuard::acquire(&st.lock);
        for op in sops {
            let idx = op.sem_num as usize;
            if idx >= st.nsems as usize {
                return Err(libc::EFBIG);
            }
            let v = st.vals[idx].load(Ordering::Relaxed);
            if op.sem_op == 0 {
                if v != 0 {
                    return Ok(false);
                }
            } else if op.sem_op < 0 && v + i32::from(op.sem_op) < 0 {
                return Ok(false);
            }
        }
        let short_pid = pid as u16;
        let mut undo_deltas: Vec<(u16, i32)> = Vec::new();
        for op in sops {
            let idx = op.sem_num as usize;
            let cur = st.vals[idx].load(Ordering::Relaxed);
            st.vals[idx].store(cur + i32::from(op.sem_op), Ordering::Relaxed);
            st.pids[idx].store(short_pid, Ordering::Relaxed);
            if op.sem_op != 0 && (i32::from(op.sem_flg) & SEM_UNDO) != 0 {
                undo_deltas.push((op.sem_num, -i32::from(op.sem_op)));
            }
        }
        st.otime.store(unix_now_secs(), Ordering::Relaxed);
        st.wait_seq.fetch_add(1, Ordering::Release);
        drop(_guard);
        if !undo_deltas.is_empty() {
            let mut inner = self.lock();
            for (sem_num, adj) in undo_deltas {
                let entry = inner.sem_undo.entry((tgid, semid, sem_num)).or_insert(0);
                *entry = entry.saturating_add(adj);
                if *entry == 0 {
                    inner.sem_undo.remove(&(tgid, semid, sem_num));
                }
            }
        }
        unsafe {
            let _ = libc::syscall(
                libc::SYS_futex,
                (&st.wait_seq as *const AtomicU32).cast::<u32>(),
                libc::FUTEX_WAKE,
                i32::MAX,
                ptr::null::<libc::timespec>(),
                ptr::null::<u32>(),
                0 as libc::c_int,
            );
        }
        Ok(true)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn semctl(
        &self,
        pid: libc::pid_t,
        paths: &PathCtx,
        semid: i32,
        semnum: i32,
        cmd_raw: i32,
        arg: usize,
        virt_uid: u32,
        virt_gid: u32,
    ) -> i64 {
        let cmd = cmd_raw & !IPC_64;
        if cmd == IPC_RMID {
            let mut inner = self.lock();
            inner.sem_undo.retain(|&(_, id, _), _| id != semid);
            if let Some(entry) = inner.sem.remove(&semid) {
                unlink_bytes(&entry.host_path);
                if let Some(ref kp) = entry.key_path {
                    unlink_bytes(kp);
                    inner.sem_key_to_id.remove(&entry.key);
                }
                return 0;
            }
            if let Some((host_dir, _)) = resolve_ipc_dirs(pid, paths) {
                let hp = join_ipc_file(&host_dir, "caracal_semid_", semid as u32);
                if stat_file_size(&hp).is_some() {
                    unlink_bytes(&hp);
                    return 0;
                }
            }
            return -(libc::EINVAL as i64);
        }

        let state_ptr = match self.ensure_sem_mapped(pid, paths, semid) {
            Ok(p) => p,
            Err(e) => return -(e as i64),
        };
        let st = unsafe { &*state_ptr };
        let _guard = FutexGuard::acquire(&st.lock);
        match cmd {
            CMD_SETVAL => {
                if semnum < 0 || (semnum as u32) >= st.nsems {
                    -(libc::EINVAL as i64)
                } else {
                    st.vals[semnum as usize].store(arg as i32, Ordering::Relaxed);
                    st.pids[semnum as usize].store(pid as u16, Ordering::Relaxed);
                    st.ctime.store(unix_now_secs(), Ordering::Relaxed);
                    st.wait_seq.fetch_add(1, Ordering::Release);
                    drop(_guard);
                    self.lock()
                        .sem_undo
                        .retain(|&(_, id, num), _| !(id == semid && i32::from(num) == semnum));
                    0
                }
            }
            CMD_GETVAL => {
                if semnum < 0 || (semnum as u32) >= st.nsems {
                    -(libc::EINVAL as i64)
                } else {
                    i64::from(st.vals[semnum as usize].load(Ordering::Relaxed))
                }
            }
            CMD_GETPID => {
                if semnum < 0 || (semnum as u32) >= st.nsems {
                    -(libc::EINVAL as i64)
                } else {
                    i64::from(st.pids[semnum as usize].load(Ordering::Relaxed))
                }
            }
            CMD_GETALL => {
                if arg == 0 {
                    return -(libc::EFAULT as i64);
                }
                let n = st.nsems as usize;
                let mut out = vec![0u8; n * 2];
                for i in 0..n {
                    let v = st.vals[i].load(Ordering::Relaxed) as u16;
                    out[i * 2..i * 2 + 2].copy_from_slice(&v.to_ne_bytes());
                }
                if mem_write(pid, arg as u64, &out).is_err() {
                    -(libc::EFAULT as i64)
                } else {
                    0
                }
            }
            CMD_SETALL => {
                if arg == 0 {
                    return -(libc::EFAULT as i64);
                }
                let n = st.nsems as usize;
                let mut raw = vec![0u8; n * 2];
                if mem_read(pid, arg as u64, &mut raw).is_err() {
                    return -(libc::EFAULT as i64);
                }
                for i in 0..n {
                    let v = u16::from_ne_bytes([raw[i * 2], raw[i * 2 + 1]]);
                    st.vals[i].store(i32::from(v), Ordering::Relaxed);
                }
                st.ctime.store(unix_now_secs(), Ordering::Relaxed);
                st.wait_seq.fetch_add(1, Ordering::Release);
                drop(_guard);
                self.lock().sem_undo.retain(|&(_, id, _), _| id != semid);
                0
            }
            IPC_STAT => {
                if arg == 0 {
                    return -(libc::EFAULT as i64);
                }
                let key = self.lock().sem.get(&semid).map_or(IPC_PRIVATE, |e| e.key);
                let ds = LinuxSemid64Ds {
                    sem_perm: LinuxIpc64Perm {
                        key,
                        uid: virt_uid,
                        gid: virt_gid,
                        cuid: virt_uid,
                        cgid: virt_gid,
                        mode: 0o600,
                        seq: (semid & 0xffff) as u16,
                        ..LinuxIpc64Perm::default()
                    },
                    sem_otime: st.otime.load(Ordering::Relaxed),
                    sem_ctime: st.ctime.load(Ordering::Relaxed),
                    sem_nsems: u64::from(st.nsems),
                    ..LinuxSemid64Ds::default()
                };
                let bytes = unsafe {
                    std::slice::from_raw_parts(
                        (&ds as *const LinuxSemid64Ds).cast::<u8>(),
                        size_of::<LinuxSemid64Ds>(),
                    )
                };
                if mem_write(pid, arg as u64, bytes).is_err() {
                    -(libc::EFAULT as i64)
                } else {
                    0
                }
            }
            IPC_SET => {
                st.ctime.store(unix_now_secs(), Ordering::Relaxed);
                0
            }
            _ => 0,
        }
    }

    pub fn read_semops(
        pid: libc::pid_t,
        sops_addr: u64,
        nsops: usize,
    ) -> Result<Vec<LinuxSembuf>, i32> {
        if nsops == 0 {
            return Ok(Vec::new());
        }
        if nsops > MAX_SEM_OPS {
            return Err(libc::E2BIG);
        }
        if sops_addr == 0 {
            return Err(libc::EFAULT);
        }
        let byte_len = nsops * size_of::<LinuxSembuf>();
        let mut raw = vec![0u8; byte_len];
        if mem_read(pid, sops_addr, &mut raw).is_err() {
            return Err(libc::EFAULT);
        }
        let mut ops = Vec::with_capacity(nsops);
        let (chunks, _) = raw.as_chunks::<{ size_of::<LinuxSembuf>() }>();
        for chunk in chunks {
            ops.push(LinuxSembuf {
                sem_num: u16::from_ne_bytes([chunk[0], chunk[1]]),
                sem_op: i16::from_ne_bytes([chunk[2], chunk[3]]),
                sem_flg: i16::from_ne_bytes([chunk[4], chunk[5]]),
            });
        }
        Ok(ops)
    }

    pub fn read_sem_timeout(pid: libc::pid_t, ts_addr: u64) -> Result<Option<Instant>, i32> {
        if ts_addr == 0 {
            return Ok(None);
        }
        let mut raw = [0u8; 16];
        if mem_read(pid, ts_addr, &mut raw).is_err() {
            return Err(libc::EFAULT);
        }
        let sec = i64::from_ne_bytes([
            raw[0], raw[1], raw[2], raw[3], raw[4], raw[5], raw[6], raw[7],
        ]);
        let nsec = i64::from_ne_bytes([
            raw[8], raw[9], raw[10], raw[11], raw[12], raw[13], raw[14], raw[15],
        ]);
        if sec < 0 || !(0..1_000_000_000).contains(&nsec) {
            return Err(libc::EINVAL);
        }
        Ok(Some(
            Instant::now() + Duration::new(sec as u64, nsec as u32),
        ))
    }

    fn ensure_sem_mapped(
        &self,
        pid: libc::pid_t,
        paths: &PathCtx,
        semid: i32,
    ) -> Result<*mut SemFileState, i32> {
        let mut inner = self.lock();
        if let Some(entry) = inner.sem.get(&semid) {
            return Ok(entry.state);
        }
        let Some((host_dir, _)) = resolve_ipc_dirs(pid, paths) else {
            return Err(libc::EINVAL);
        };
        let host_path = join_ipc_file(&host_dir, "caracal_semid_", semid as u32);
        let entry = map_existing_sem(&host_path, IPC_PRIVATE, None)?;
        let ptr = entry.state;
        inner.sem.insert(semid, entry);
        Ok(ptr)
    }

    pub fn on_fork(&self, parent_tgid: libc::pid_t, child_tgid: libc::pid_t) {
        if parent_tgid == child_tgid {
            return;
        }
        let mut inner = self.lock();
        let inherited: Vec<(u64, (i32, usize))> = inner
            .attachments
            .iter()
            .filter_map(|(&(t, addr), &val)| (t == parent_tgid).then_some((addr, val)))
            .collect();
        for (addr, (shmid, size)) in inherited {
            inner.attachments.insert((child_tgid, addr), (shmid, size));
            if let Some(entry) = inner.shm.get_mut(&shmid) {
                entry.attach_count = entry.attach_count.saturating_add(1);
            }
        }
    }

    pub fn on_process_exit(&self, tgid: libc::pid_t) {
        let mut inner = self.lock();
        let dead_keys: Vec<(libc::pid_t, u64)> = inner
            .attachments
            .keys()
            .copied()
            .filter(|&(t, _)| t == tgid)
            .collect();
        for k in dead_keys {
            if let Some((shmid, _)) = inner.attachments.remove(&k) {
                let mut remove_path = None;
                if let Some(entry) = inner.shm.get_mut(&shmid) {
                    entry.attach_count = entry.attach_count.saturating_sub(1);
                    if entry.rmid && entry.attach_count == 0 {
                        remove_path = Some(entry.host_path.clone());
                    }
                }
                if let Some(path) = remove_path {
                    unlink_bytes(&path);
                    inner.shm.remove(&shmid);
                }
            }
        }
        let undo_items: Vec<(i32, u16, i32)> = {
            let keys: Vec<(libc::pid_t, i32, u16)> = inner
                .sem_undo
                .keys()
                .copied()
                .filter(|&(t, _, _)| t == tgid)
                .collect();
            keys.into_iter()
                .filter_map(|k| inner.sem_undo.remove(&k).map(|adj| (k.1, k.2, adj)))
                .collect()
        };
        apply_sem_undo_entries(&inner, &undo_items);
    }
}

fn apply_sem_undo_entries(inner: &IpcInner, entries: &[(i32, u16, i32)]) {
    for &(semid, sem_num, adj) in entries {
        if adj == 0 {
            continue;
        }
        let Some(entry) = inner.sem.get(&semid) else {
            continue;
        };
        let st = unsafe { &*entry.state };
        let idx = sem_num as usize;
        if idx >= st.nsems as usize {
            continue;
        }
        let _guard = FutexGuard::acquire(&st.lock);
        let cur = st.vals[idx].load(Ordering::Relaxed);
        let next = cur.saturating_add(adj).max(0);
        st.vals[idx].store(next, Ordering::Relaxed);
        st.otime.store(unix_now_secs(), Ordering::Relaxed);
        st.wait_seq.fetch_add(1, Ordering::Release);
        drop(_guard);
        unsafe {
            let _ = libc::syscall(
                libc::SYS_futex,
                (&st.wait_seq as *const AtomicU32).cast::<u32>(),
                libc::FUTEX_WAKE,
                i32::MAX,
                ptr::null::<libc::timespec>(),
                ptr::null::<u32>(),
                0 as libc::c_int,
            );
        }
    }
}

impl Drop for SysvIpcManager {
    fn drop(&mut self) {
        let inner = self.inner.get_mut().unwrap_or_else(|e| e.into_inner());
        let remaining_undo: Vec<(i32, u16, i32)> = inner
            .sem_undo
            .drain()
            .map(|((_, semid, sem_num), adj)| (semid, sem_num, adj))
            .collect();
        apply_sem_undo_entries(inner, &remaining_undo);
        for (_, entry) in inner.shm.drain() {
            if entry.owned_by_us && entry.rmid {
                unlink_bytes(&entry.host_path);
                if let Some(kp) = entry.key_path {
                    unlink_bytes(&kp);
                }
            }
        }
        inner.sem.clear();
    }
}

fn effective_ipc_mode(flags: i32) -> libc::mode_t {
    if (flags & 0o777) != 0 {
        (flags & 0o777) as libc::mode_t
    } else {
        0o600
    }
}

fn stat_file_size(host_path: &[u8]) -> Option<usize> {
    let cpath = CString::new(host_path).ok()?;
    let mut st = unsafe { std::mem::zeroed::<libc::stat>() };
    if unsafe { libc::stat(cpath.as_ptr(), &mut st) } == 0 && st.st_size >= 0 {
        Some(st.st_size as usize)
    } else {
        None
    }
}

fn unlink_bytes(host_path: &[u8]) {
    if let Ok(cpath) = CString::new(host_path) {
        unsafe {
            let _ = libc::unlink(cpath.as_ptr());
        }
    }
}

fn join_ipc_file(dir: &[u8], prefix: &str, id: u32) -> Vec<u8> {
    let trimmed = if dir.len() > 1 && dir.ends_with(b"/") {
        &dir[..dir.len() - 1]
    } else {
        dir
    };
    let name = format!("{prefix}{id:08x}");
    let mut out = Vec::with_capacity(trimmed.len() + 1 + name.len());
    out.extend_from_slice(trimmed);
    if !trimmed.ends_with(b"/") {
        out.push(b'/');
    }
    out.extend_from_slice(name.as_bytes());
    out
}

fn read_tracee_env_value(pid: libc::pid_t, key: &[u8]) -> Option<Vec<u8>> {
    let data = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
    for entry in data.split(|&b| b == 0) {
        if let Some(rest) = entry.strip_prefix(key) {
            if let Some(val) = rest.strip_prefix(b"=") {
                if !val.is_empty() {
                    return Some(val.to_vec());
                }
            }
        }
    }
    None
}

fn is_writable_dir(path: &[u8]) -> bool {
    let Ok(cpath) = CString::new(path) else {
        return false;
    };
    let mut st = unsafe { std::mem::zeroed::<libc::stat>() };
    if unsafe { libc::stat(cpath.as_ptr(), &mut st) } != 0 {
        return false;
    }
    (st.st_mode & libc::S_IFMT) == libc::S_IFDIR
        && unsafe { libc::access(cpath.as_ptr(), libc::W_OK | libc::X_OK) } == 0
}

fn resolve_ipc_dirs(pid: libc::pid_t, paths: &PathCtx) -> Option<(Vec<u8>, Vec<u8>)> {
    if pid > 0 {
        if let Some(env_dir) = read_tracee_env_value(pid, b"CARACAL_IPC_DIR") {
            if let Ok(host) = paths.guest_to_host(pid, libc::AT_FDCWD, &env_dir, true) {
                let _ = std::fs::create_dir_all(Path::new(std::ffi::OsStr::from_bytes(&host)));
                if is_writable_dir(&host) {
                    return Some((host, env_dir));
                }
            }
        }
    }
    for guest in [b"/dev/shm".as_slice(), b"/tmp".as_slice()] {
        if let Ok(host) = paths.guest_to_host(pid, libc::AT_FDCWD, guest, true) {
            if is_writable_dir(&host) {
                return Some((host, guest.to_vec()));
            }
        }
    }
    None
}

fn create_backing_file(
    host_dir: &[u8],
    prefix: &str,
    base: i32,
    size: i64,
    mode: libc::mode_t,
    inner: &mut IpcInner,
) -> Option<(i32, Vec<u8>)> {
    for _ in 0..64 {
        let id = SysvIpcManager::alloc_id(inner, base);
        let host_path = join_ipc_file(host_dir, prefix, id as u32);
        let Ok(cpath) = CString::new(host_path.as_slice()) else {
            continue;
        };
        let fd = unsafe {
            libc::open(
                cpath.as_ptr(),
                libc::O_RDWR | libc::O_CLOEXEC | libc::O_CREAT | libc::O_EXCL,
                mode,
            )
        };
        if fd < 0 {
            if errno() == libc::EEXIST {
                continue;
            }
            return None;
        }
        let trunc_ok = unsafe { libc::ftruncate(fd, size as libc::off_t) } == 0;
        unsafe { libc::close(fd) };
        if !trunc_ok {
            unlink_bytes(&host_path);
            return None;
        }
        return Some((id, host_path));
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn probe_or_create_keyed_shm(
    pid: libc::pid_t,
    host_dir: &[u8],
    key_path: &[u8],
    key: i32,
    size: usize,
    shmflg: i32,
    mode: libc::mode_t,
    inner: &mut IpcInner,
) -> Option<(Result<i32, i32>, Option<ShmEntry>)> {
    let key_c = CString::new(key_path).ok()?;
    let oflags = libc::O_RDWR
        | libc::O_CLOEXEC
        | if (shmflg & IPC_CREAT) != 0 {
            libc::O_CREAT
        } else {
            0
        };
    let kfd = unsafe { libc::open(key_c.as_ptr(), oflags, mode) };
    if kfd < 0 {
        return Some((Err(errno()), None));
    }
    unsafe {
        let _ = libc::flock(kfd, libc::LOCK_EX);
    }
    let mut id_bytes = [0u8; 4];
    let n = unsafe { libc::pread(kfd, id_bytes.as_mut_ptr().cast(), 4, 0) };
    if n == 4 {
        let existing_id = i32::from_le_bytes(id_bytes);
        let hp = join_ipc_file(host_dir, "caracal_shmid_", existing_id as u32);
        if let Some(file_size) = stat_file_size(&hp) {
            unsafe {
                let _ = libc::flock(kfd, libc::LOCK_UN);
                libc::close(kfd);
            }
            if (shmflg & IPC_CREAT) != 0 && (shmflg & IPC_EXCL) != 0 {
                return Some((Err(libc::EEXIST), None));
            }
            if size > file_size {
                return Some((Err(libc::EINVAL), None));
            }
            let entry = ShmEntry {
                key,
                size: file_size,
                host_path: hp,
                key_path: Some(key_path.to_vec()),
                attach_count: 0,
                rmid: false,
                cpid: 0,
                lpid: pid,
                owned_by_us: false,
            };
            return Some((Ok(existing_id), Some(entry)));
        }
    }
    if (shmflg & IPC_CREAT) == 0 {
        unsafe {
            let _ = libc::flock(kfd, libc::LOCK_UN);
            libc::close(kfd);
        }
        return Some((Err(libc::ENOENT), None));
    }
    if size == 0 {
        unsafe {
            let _ = libc::flock(kfd, libc::LOCK_UN);
            libc::close(kfd);
        }
        return Some((Err(libc::EINVAL), None));
    }
    let Some((shmid, hp)) = create_backing_file(
        host_dir,
        "caracal_shmid_",
        SHM_ID_BASE,
        size as i64,
        mode,
        inner,
    ) else {
        unsafe {
            let _ = libc::flock(kfd, libc::LOCK_UN);
            libc::close(kfd);
        }
        return Some((Err(libc::ENOSPC), None));
    };
    let out = shmid.to_le_bytes();
    unsafe {
        let _ = libc::pwrite(kfd, out.as_ptr().cast(), 4, 0);
        let _ = libc::flock(kfd, libc::LOCK_UN);
        libc::close(kfd);
    }
    Some((
        Ok(shmid),
        Some(ShmEntry {
            key,
            size,
            host_path: hp,
            key_path: Some(key_path.to_vec()),
            attach_count: 0,
            rmid: false,
            cpid: pid,
            lpid: pid,
            owned_by_us: true,
        }),
    ))
}

fn map_existing_sem(
    host_path: &[u8],
    key: i32,
    key_path: Option<Vec<u8>>,
) -> Result<SemEntry, i32> {
    let cpath = CString::new(host_path).map_err(|_| libc::EINVAL)?;
    let fd = unsafe { libc::open(cpath.as_ptr(), libc::O_RDWR | libc::O_CLOEXEC, 0o600) };
    if fd < 0 {
        return Err(errno());
    }
    let raw = unsafe {
        libc::mmap(
            ptr::null_mut(),
            size_of::<SemFileState>(),
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            fd,
            0,
        )
    };
    if raw == libc::MAP_FAILED {
        let e = errno();
        unsafe { libc::close(fd) };
        return Err(e);
    }
    Ok(SemEntry {
        key,
        host_path: host_path.to_vec(),
        key_path,
        fd,
        state: raw.cast::<SemFileState>(),
    })
}

fn create_sem_entry(
    host_dir: &[u8],
    key: i32,
    nsems: i32,
    key_path: Option<Vec<u8>>,
    mode: libc::mode_t,
    inner: &mut IpcInner,
) -> Option<(i32, SemEntry)> {
    let (semid, host_path) = create_backing_file(
        host_dir,
        "caracal_semid_",
        SEM_ID_BASE,
        size_of::<SemFileState>() as i64,
        mode,
        inner,
    )?;
    let entry = map_existing_sem(&host_path, key, key_path).ok()?;
    unsafe {
        ptr::write(
            entry.state,
            SemFileState {
                magic: AtomicU32::new(0),
                nsems: nsems as u32,
                lock: FutexMutex::new(),
                wait_seq: AtomicU32::new(0),
                otime: AtomicI64::new(0),
                ctime: AtomicI64::new(unix_now_secs()),
                vals: [const { AtomicI32::new(0) }; MAX_SEM_NUM],
                pids: [const { AtomicU16::new(0) }; MAX_SEM_NUM],
            },
        );
        (*entry.state)
            .magic
            .store(SEM_STATE_MAGIC, Ordering::Release);
    }
    Some((semid, entry))
}

fn probe_or_create_keyed_sem(
    host_dir: &[u8],
    key_path: &[u8],
    key: i32,
    nsems: i32,
    semflg: i32,
    mode: libc::mode_t,
    inner: &mut IpcInner,
) -> Result<i32, i32> {
    let key_c = CString::new(key_path).map_err(|_| libc::EINVAL)?;
    let oflags = libc::O_RDWR
        | libc::O_CLOEXEC
        | if (semflg & IPC_CREAT) != 0 {
            libc::O_CREAT
        } else {
            0
        };
    let kfd = unsafe { libc::open(key_c.as_ptr(), oflags, mode) };
    if kfd < 0 {
        return Err(errno());
    }
    unsafe {
        let _ = libc::flock(kfd, libc::LOCK_EX);
    }
    let mut id_bytes = [0u8; 4];
    let n = unsafe { libc::pread(kfd, id_bytes.as_mut_ptr().cast(), 4, 0) };
    if n == 4 {
        let existing_id = i32::from_le_bytes(id_bytes);
        let hp = join_ipc_file(host_dir, "caracal_semid_", existing_id as u32);
        if stat_file_size(&hp).is_some() {
            unsafe {
                let _ = libc::flock(kfd, libc::LOCK_UN);
                libc::close(kfd);
            }
            if (semflg & IPC_CREAT) != 0 && (semflg & IPC_EXCL) != 0 {
                return Err(libc::EEXIST);
            }
            let entry = map_existing_sem(&hp, key, Some(key_path.to_vec()))?;
            inner.sem.insert(existing_id, entry);
            return Ok(existing_id);
        }
    }
    if (semflg & IPC_CREAT) == 0 || nsems == 0 {
        let err = if (semflg & IPC_CREAT) == 0 {
            libc::ENOENT
        } else {
            libc::EINVAL
        };
        unsafe {
            let _ = libc::flock(kfd, libc::LOCK_UN);
            libc::close(kfd);
        }
        return Err(err);
    }
    let Some((semid, entry)) =
        create_sem_entry(host_dir, key, nsems, Some(key_path.to_vec()), mode, inner)
    else {
        unsafe {
            let _ = libc::flock(kfd, libc::LOCK_UN);
            libc::close(kfd);
        }
        return Err(libc::ENOSPC);
    };
    let out = semid.to_le_bytes();
    unsafe {
        let _ = libc::pwrite(kfd, out.as_ptr().cast(), 4, 0);
        let _ = libc::flock(kfd, libc::LOCK_UN);
        libc::close(kfd);
    }
    inner.sem.insert(semid, entry);
    Ok(semid)
}

// ============================================================================
// SCM_CREDENTIALS cmsg scanning & rewriting
// ============================================================================

#[inline]
const fn cmsg_align(len: usize) -> usize {
    let align = size_of::<usize>();
    len.saturating_add(align - 1) & !(align - 1)
}

/// Returns `true` if `ctrl` contains at least one valid `SCM_CREDENTIALS` control item.
pub fn has_scm_credentials(ctrl: &[u8]) -> bool {
    let hdr_sz = cmsg_align(size_of::<libc::cmsghdr>());
    let ucred_sz = size_of::<libc::ucred>();
    let mut off = 0usize;
    while let Some(hdr_end) = off.checked_add(size_of::<libc::cmsghdr>()) {
        if hdr_end > ctrl.len() {
            break;
        }
        let hdr: libc::cmsghdr =
            unsafe { ptr::read_unaligned(ctrl.as_ptr().add(off).cast::<libc::cmsghdr>()) };
        #[allow(clippy::unnecessary_cast)]
        let clen = hdr.cmsg_len as usize;
        if clen < size_of::<libc::cmsghdr>() {
            break;
        }
        let Some(end) = off.checked_add(clen) else {
            break;
        };
        if end > ctrl.len() {
            break;
        }
        if hdr.cmsg_level == libc::SOL_SOCKET
            && hdr.cmsg_type == libc::SCM_CREDENTIALS
            && clen >= hdr_sz.saturating_add(ucred_sz)
        {
            return true;
        }
        let step = cmsg_align(clen);
        if step == 0 {
            break;
        }
        let Some(next) = off.checked_add(step) else {
            break;
        };
        off = next;
    }
    false
}

/// Rewrites `ucred.{uid,gid}` inside `SCM_CREDENTIALS` items in `ctrl`.
pub fn rewrite_cmsg_ucreds(
    ctrl: &mut [u8],
    from_uid: u32,
    to_uid: u32,
    from_gid: u32,
    to_gid: u32,
) -> bool {
    let hdr_sz = cmsg_align(size_of::<libc::cmsghdr>());
    let ucred_sz = size_of::<libc::ucred>();
    let mut changed = false;
    let mut off = 0usize;
    while let Some(hdr_end) = off.checked_add(size_of::<libc::cmsghdr>()) {
        if hdr_end > ctrl.len() {
            break;
        }
        let hdr: libc::cmsghdr =
            unsafe { ptr::read_unaligned(ctrl.as_ptr().add(off).cast::<libc::cmsghdr>()) };
        #[allow(clippy::unnecessary_cast)]
        let clen = hdr.cmsg_len as usize;
        if clen < size_of::<libc::cmsghdr>() {
            break;
        }
        let Some(end) = off.checked_add(clen) else {
            break;
        };
        if end > ctrl.len() {
            break;
        }
        if hdr.cmsg_level == libc::SOL_SOCKET
            && hdr.cmsg_type == libc::SCM_CREDENTIALS
            && clen >= hdr_sz.saturating_add(ucred_sz)
        {
            let cred_off = off + hdr_sz;
            if let Some(cred_end) = cred_off.checked_add(ucred_sz) {
                if cred_end <= ctrl.len() {
                    let mut cred: libc::ucred = unsafe {
                        ptr::read_unaligned(ctrl.as_ptr().add(cred_off).cast::<libc::ucred>())
                    };
                    let mut item_changed = false;
                    if cred.uid == from_uid && cred.uid != to_uid {
                        cred.uid = to_uid;
                        item_changed = true;
                    }
                    if cred.gid == from_gid && cred.gid != to_gid {
                        cred.gid = to_gid;
                        item_changed = true;
                    }
                    if item_changed {
                        unsafe {
                            ptr::write_unaligned(
                                ctrl.as_mut_ptr().add(cred_off).cast::<libc::ucred>(),
                                cred,
                            );
                        }
                        changed = true;
                    }
                }
            }
        }
        let step = cmsg_align(clen);
        if step == 0 {
            break;
        }
        let Some(next) = off.checked_add(step) else {
            break;
        };
        off = next;
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uapi_struct_layouts_match_glibc() {
        use std::mem::offset_of;
        assert_eq!(size_of::<LinuxSembuf>(), 6);
        assert_eq!(offset_of!(LinuxSembuf, sem_op), 2);
        assert_eq!(offset_of!(LinuxSembuf, sem_flg), 4);
        assert_eq!(size_of::<LinuxShmid64Ds>(), 112);
        #[cfg(target_arch = "x86_64")]
        assert_eq!(size_of::<LinuxSemid64Ds>(), 104);
        #[cfg(target_arch = "aarch64")]
        assert_eq!(size_of::<LinuxSemid64Ds>(), 88);

        #[cfg(not(target_os = "android"))]
        {
            assert_eq!(size_of::<LinuxSembuf>(), size_of::<libc::sembuf>());
            assert_eq!(size_of::<LinuxShmid64Ds>(), size_of::<libc::shmid_ds>());
            assert_eq!(size_of::<LinuxSemid64Ds>(), size_of::<libc::semid_ds>());
            assert_eq!(
                offset_of!(LinuxShmid64Ds, shm_segsz),
                offset_of!(libc::shmid_ds, shm_segsz)
            );
            assert_eq!(
                offset_of!(LinuxShmid64Ds, shm_nattch),
                offset_of!(libc::shmid_ds, shm_nattch)
            );
            assert_eq!(
                offset_of!(LinuxSemid64Ds, sem_nsems),
                offset_of!(libc::semid_ds, sem_nsems)
            );
        }
    }

    #[test]
    fn cmsg_ucred_scan_and_rewrite_standalone_and_combined() {
        let hdr_sz = cmsg_align(size_of::<libc::cmsghdr>());
        let fd_space = cmsg_align(hdr_sz + size_of::<libc::c_int>());
        let ucred_space = cmsg_align(hdr_sz + size_of::<libc::ucred>());
        let mut buf = vec![0u8; fd_space + ucred_space];

        // First cmsg: SCM_RIGHTS.
        let rights_hdr = libc::cmsghdr {
            cmsg_len: (hdr_sz + size_of::<libc::c_int>()) as _,
            cmsg_level: libc::SOL_SOCKET,
            cmsg_type: libc::SCM_RIGHTS,
        };
        unsafe {
            ptr::write_unaligned(buf.as_mut_ptr().cast::<libc::cmsghdr>(), rights_hdr);
            ptr::write_unaligned(buf.as_mut_ptr().add(hdr_sz).cast::<libc::c_int>(), 7);
        }
        assert!(!has_scm_credentials(&buf[..fd_space]));

        // Second cmsg: SCM_CREDENTIALS.
        let cred_hdr = libc::cmsghdr {
            cmsg_len: (hdr_sz + size_of::<libc::ucred>()) as _,
            cmsg_level: libc::SOL_SOCKET,
            cmsg_type: libc::SCM_CREDENTIALS,
        };
        let cred = libc::ucred {
            pid: 123,
            uid: 1000,
            gid: 1000,
        };
        unsafe {
            ptr::write_unaligned(
                buf.as_mut_ptr().add(fd_space).cast::<libc::cmsghdr>(),
                cred_hdr,
            );
            ptr::write_unaligned(
                buf.as_mut_ptr()
                    .add(fd_space + hdr_sz)
                    .cast::<libc::ucred>(),
                cred,
            );
        }
        assert!(has_scm_credentials(&buf));
        assert!(rewrite_cmsg_ucreds(&mut buf, 1000, 10112, 1000, 10112));
        let got: libc::ucred = unsafe {
            ptr::read_unaligned(buf.as_ptr().add(fd_space + hdr_sz).cast::<libc::ucred>())
        };
        assert_eq!(got.pid, 123);
        assert_eq!(got.uid, 10112);
        assert_eq!(got.gid, 10112);
        assert!(!rewrite_cmsg_ucreds(&mut buf, 1000, 10112, 1000, 10112));
    }

    #[test]
    fn sysv_shm_and_sem_lifecycle_in_temp_dir() {
        let dir = std::env::temp_dir().join(format!(
            "caracal-sysv-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let mut paths = PathCtx::new(b"/").unwrap();
        paths
            .add_bind(dir.to_str().unwrap().as_bytes(), b"/dev/shm")
            .unwrap();
        let mgr = SysvIpcManager::new();
        let pid = unsafe { libc::getpid() };

        let shmid = mgr.shmget(pid, &paths, IPC_PRIVATE, 4096, IPC_CREAT | 0o600) as i32;
        assert!(shmid >= SHM_ID_BASE);
        let (hp, sz, prot) = mgr.prepare_shmat(pid, &paths, shmid, 0).unwrap();
        assert_eq!(sz, 4096);
        assert_eq!(prot, libc::PROT_READ | libc::PROT_WRITE);
        assert!(Path::new(std::ffi::OsStr::from_bytes(&hp)).is_file());

        mgr.record_shmat(pid, pid, 0x1000_0000, shmid, 4096);
        mgr.on_fork(pid, pid + 1);
        assert_eq!(mgr.shmctl(pid, &paths, shmid, IPC_RMID, 0, 1000, 1000), 0);
        // Still attached by both parent and child -> file persists.
        assert!(Path::new(std::ffi::OsStr::from_bytes(&hp)).is_file());
        mgr.finish_shmdt(pid, pid, 0x1000_0000);
        assert!(Path::new(std::ffi::OsStr::from_bytes(&hp)).is_file());
        mgr.on_process_exit(pid + 1);
        assert!(!Path::new(std::ffi::OsStr::from_bytes(&hp)).exists());

        let semid = mgr.semget(pid, &paths, IPC_PRIVATE, 2, IPC_CREAT | 0o600) as i32;
        assert!(semid >= SEM_ID_BASE);
        assert_eq!(
            mgr.semctl(pid, &paths, semid, 0, CMD_SETVAL, 1, 1000, 1000),
            0
        );
        assert_eq!(
            mgr.semctl(pid, &paths, semid, 0, CMD_GETVAL, 0, 1000, 1000),
            1
        );
        let mut ds = LinuxSemid64Ds::default();
        assert_eq!(
            mgr.semctl(
                pid,
                &paths,
                semid,
                0,
                IPC_STAT,
                (&mut ds as *mut LinuxSemid64Ds) as usize,
                1000,
                1000,
            ),
            0
        );
        assert_eq!(ds.sem_otime, 0);
        assert!(ds.sem_ctime > 0);
        let dec = [LinuxSembuf {
            sem_num: 0,
            sem_op: -1,
            sem_flg: 0,
        }];
        assert_eq!(
            mgr.try_apply_semops(pid, pid, &paths, semid, &dec),
            Ok(true)
        );
        let mut ds_after = LinuxSemid64Ds::default();
        assert_eq!(
            mgr.semctl(
                pid,
                &paths,
                semid,
                0,
                IPC_STAT,
                (&mut ds_after as *mut LinuxSemid64Ds) as usize,
                1000,
                1000,
            ),
            0
        );
        assert!(ds_after.sem_otime > 0);
        assert!(ds_after.sem_ctime > 0);
        assert_eq!(
            mgr.try_apply_semops(pid, pid, &paths, semid, &dec),
            Ok(false)
        );
        assert_eq!(
            mgr.semctl(pid, &paths, semid, 0, CMD_SETVAL, 1, 1000, 1000),
            0
        );
        let dec_undo = [LinuxSembuf {
            sem_num: 0,
            sem_op: -1,
            sem_flg: SEM_UNDO as i16,
        }];
        assert_eq!(
            mgr.try_apply_semops(pid, pid, &paths, semid, &dec_undo),
            Ok(true)
        );
        assert_eq!(
            mgr.semctl(pid, &paths, semid, 0, CMD_GETVAL, 0, 1000, 1000),
            0
        );
        mgr.on_process_exit(pid);
        assert_eq!(
            mgr.semctl(pid, &paths, semid, 0, CMD_GETVAL, 0, 1000, 1000),
            1
        );
        assert_eq!(
            mgr.semctl(pid, &paths, semid, 0, IPC_RMID, 0, 1000, 1000),
            0
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sem_wait_state_advances_slice_and_expires() {
        let mut ws = SemWaitState {
            semid: SEM_ID_BASE,
            sops: Vec::new(),
            deadline: Some(Instant::now() + Duration::from_millis(50)),
            slice_ms: 1,
            scratch_ts_addr: 0x1000,
        };
        let t1 = ws.next_timespec().unwrap();
        assert_eq!(t1.tv_sec, 0);
        assert!(t1.tv_nsec <= 1_000_000);
        assert_eq!(ws.slice_ms, 2);
        let t2 = ws.next_timespec().unwrap();
        assert!(t2.tv_nsec <= 2_000_000);
        assert_eq!(ws.slice_ms, 5);

        ws.deadline = Some(Instant::now() - Duration::from_millis(1));
        assert!(ws.next_timespec().is_none());
    }
}
