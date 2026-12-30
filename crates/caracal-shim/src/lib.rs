//! Clean-room `LD_PRELOAD` shim emulating SysV shared memory and semaphores
//! inside unprivileged sandboxes where host SysV IPC syscalls are unavailable
//! or blocked by seccomp, translating `SCM_CREDENTIALS` across `sendmsg`/
//! `recvmsg`, and serving cached `CARACAL_VIRT_UID`/`CARACAL_VIRT_GID` IDs.
//!
//! Backing storage lives under `CARACAL_IPC_DIR` (falling back to `/dev/shm`,
//! `TMPDIR`, and `/tmp`). Semaphore sets use a `MAP_SHARED` file header
//! containing a process-shared futex lock, generation counter, and atomic
//! semaphore array, so synchronization works across threads, `fork()`, and
//! independent processes without relying on pthread ABI layout.

#![cfg_attr(all(not(test), not(debug_assertions)), no_std)]

mod ucred;

use core::ffi::{c_char, c_int, c_long, c_ushort, c_void};
use core::mem::{size_of, MaybeUninit};
use core::ptr;
use core::sync::atomic::{AtomicI32, AtomicPtr, AtomicU16, AtomicU32, AtomicU64, Ordering};
use libc::{
    access, close, fstat, ftruncate, getenv, getpid, key_t, mmap, munmap, open, sembuf, semid_ds,
    shmid_ds, size_t, stat, timespec, unlink, SYS_futex, EAGAIN, EEXIST, EFAULT, EFBIG, EINTR,
    EINVAL, ENOSPC, ETIMEDOUT, FUTEX_WAIT, FUTEX_WAKE, IPC_CREAT, IPC_EXCL, IPC_NOWAIT,
    IPC_PRIVATE, IPC_RMID, IPC_STAT, LOCK_EX, LOCK_UN, MAP_FAILED, MAP_FIXED, MAP_SHARED,
    O_CLOEXEC, O_CREAT, O_EXCL, O_RDWR, PROT_READ, PROT_WRITE, SHM_RDONLY, S_IFDIR, S_IFMT, W_OK,
    X_OK,
};

#[cfg(all(not(test), not(debug_assertions)))]
#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    unsafe { libc::abort() }
}

const MAX_SHM_SLOTS: usize = 256;
const MAX_SEM_SETS: usize = 256;
const MAX_SEM_NUM: usize = 64;
const SHM_ID_BASE: c_int = 0x10000;
const SEM_ID_BASE: c_int = 0x20000;
const SEM_STATE_MAGIC: u32 = 0x4353_454d; // "CSEM"
const MAX_PATH: usize = 4096;

// Linux SysV semaphore control commands (stable across x86_64 and aarch64).
const CMD_GETPID: c_int = 11;
const CMD_GETVAL: c_int = 12;
const CMD_GETALL: c_int = 13;
const CMD_SETVAL: c_int = 16;
const CMD_SETALL: c_int = 17;

#[inline]
pub(crate) unsafe fn set_errno(val: c_int) {
    *libc::__errno_location() = val;
}

#[inline]
pub(crate) unsafe fn get_errno() -> c_int {
    *libc::__errno_location()
}

#[inline]
unsafe fn futex_wait(addr: *const AtomicU32, expected: u32, timeout: *const timespec) -> c_long {
    libc::syscall(
        SYS_futex,
        addr.cast::<u32>(),
        FUTEX_WAIT,
        expected,
        timeout,
        ptr::null::<u32>(),
        0 as c_int,
    )
}

#[inline]
unsafe fn futex_wake(addr: *const AtomicU32, count: c_int) -> c_long {
    libc::syscall(
        SYS_futex,
        addr.cast::<u32>(),
        FUTEX_WAKE,
        count,
        ptr::null::<timespec>(),
        ptr::null::<u32>(),
        0 as c_int,
    )
}

/// Three-state process-shared futex mutex (0 = unlocked, 1 = locked, 2 = contended).
#[repr(C)]
pub(crate) struct FutexMutex {
    state: AtomicU32,
}

impl FutexMutex {
    pub(crate) const fn new() -> Self {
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
        self.lock_contended();
    }

    #[cold]
    fn lock_contended(&self) {
        loop {
            if self.state.swap(2, Ordering::Acquire) == 0 {
                return;
            }
            unsafe {
                let _ = futex_wait(&self.state, 2, ptr::null());
            }
        }
    }

    fn unlock(&self) {
        if self.state.swap(0, Ordering::Release) == 2 {
            unsafe {
                let _ = futex_wake(&self.state, 1);
            }
        }
    }
}

pub(crate) struct FutexGuard<'a> {
    mu: &'a FutexMutex,
}

impl<'a> FutexGuard<'a> {
    pub(crate) fn acquire(mu: &'a FutexMutex) -> Self {
        mu.lock();
        Self { mu }
    }
}

impl Drop for FutexGuard<'_> {
    fn drop(&mut self) {
        self.mu.unlock();
    }
}

#[derive(Clone, Copy)]
struct ShmSlot {
    used: bool,
    id: c_int,
    key: key_t,
    size: usize,
    fd: c_int,
    rmid: bool,
    addr: *mut c_void,
    path: [u8; MAX_PATH],
}

impl ShmSlot {
    const fn empty() -> Self {
        Self {
            used: false,
            id: 0,
            key: 0,
            size: 0,
            fd: 0,
            rmid: false,
            addr: ptr::null_mut(),
            path: [0; MAX_PATH],
        }
    }
}

#[repr(C)]
struct SemFileState {
    magic: AtomicU32,
    nsems: u32,
    lock: FutexMutex,
    wait_seq: AtomicU32,
    vals: [AtomicI32; MAX_SEM_NUM],
    pids: [AtomicU16; MAX_SEM_NUM],
}

#[derive(Clone, Copy)]
struct SemSlot {
    used: bool,
    id: c_int,
    key: key_t,
    fd: c_int,
    state: *mut SemFileState,
    path: [u8; MAX_PATH],
}

impl SemSlot {
    const fn empty() -> Self {
        Self {
            used: false,
            id: 0,
            key: 0,
            fd: 0,
            state: ptr::null_mut(),
            path: [0; MAX_PATH],
        }
    }
}

struct ShimTable {
    shm: [ShmSlot; MAX_SHM_SLOTS],
    sem: [SemSlot; MAX_SEM_SETS],
}

impl ShimTable {
    const fn new() -> Self {
        Self {
            shm: [ShmSlot::empty(); MAX_SHM_SLOTS],
            sem: [SemSlot::empty(); MAX_SEM_SETS],
        }
    }
}

// SAFETY: Access is serialized by `G_LOCK` (a process/thread-safe futex mutex).
struct SyncTable(core::cell::UnsafeCell<ShimTable>);
unsafe impl Sync for SyncTable {}

static G_LOCK: FutexMutex = FutexMutex::new();
static G_TABLE: SyncTable = SyncTable(core::cell::UnsafeCell::new(ShimTable::new()));
static G_NEXT_PRIV_KEY: AtomicI32 = AtomicI32::new(0x5000_0000);

pub(crate) unsafe fn c_strlen(s: *const c_char) -> usize {
    let mut n = 0usize;
    while *s.add(n) != 0 {
        n += 1;
    }
    n
}

unsafe fn copy_cstr(dst: &mut [u8], src: *const c_char) -> usize {
    let len = c_strlen(src).min(dst.len().saturating_sub(1));
    ptr::copy_nonoverlapping(src.cast::<u8>(), dst.as_mut_ptr(), len);
    dst[len] = 0;
    len
}

unsafe fn ipc_dir_bytes() -> &'static [u8] {
    let env = getenv(c"CARACAL_IPC_DIR".as_ptr());
    if !env.is_null() && *env != 0 {
        return core::slice::from_raw_parts(env.cast::<u8>(), c_strlen(env));
    }

    let dev_shm = c"/dev/shm".as_ptr();
    let mut st = MaybeUninit::<stat>::uninit();
    if stat(dev_shm, st.as_mut_ptr()) == 0 {
        let st = st.assume_init();
        if (st.st_mode & S_IFMT) == S_IFDIR && access(dev_shm, W_OK | X_OK) == 0 {
            return b"/dev/shm";
        }
    }

    let tmpdir = getenv(c"TMPDIR".as_ptr());
    if !tmpdir.is_null() && *tmpdir != 0 {
        return core::slice::from_raw_parts(tmpdir.cast::<u8>(), c_strlen(tmpdir));
    }

    b"/tmp"
}

fn write_hex8(buf: &mut [u8], val: u32) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for (i, slot) in buf.iter_mut().take(8).enumerate() {
        let shift = (7 - i) * 4;
        *slot = HEX[((val >> shift) & 0xf) as usize];
    }
}

unsafe fn format_ipc_path(dst: &mut [u8; MAX_PATH], prefix: &[u8], key: key_t) {
    let dir = ipc_dir_bytes();
    let needed = dir.len() + prefix.len() + 8 + 1;
    let dir_len = if needed <= MAX_PATH {
        dir.len()
    } else {
        MAX_PATH - prefix.len() - 9
    };
    let mut pos = 0usize;
    dst[pos..pos + dir_len].copy_from_slice(&dir[..dir_len]);
    pos += dir_len;
    dst[pos..pos + prefix.len()].copy_from_slice(prefix);
    pos += prefix.len();
    write_hex8(&mut dst[pos..pos + 8], key as u32);
    pos += 8;
    dst[pos] = 0;
}

unsafe fn next_priv_key() -> key_t {
    let seq = G_NEXT_PRIV_KEY.fetch_add(1, Ordering::Relaxed);
    ((seq ^ (getpid() << 8)) & 0x7fff_ffff) as key_t
}

fn find_shm_by_key(shm: &[ShmSlot; MAX_SHM_SLOTS], key: key_t) -> Option<usize> {
    if key == IPC_PRIVATE {
        return None;
    }
    shm.iter().position(|s| s.used && s.key == key)
}

fn find_shm_by_id(shm: &[ShmSlot; MAX_SHM_SLOTS], shmid: c_int) -> Option<usize> {
    shm.iter().position(|s| s.used && s.id == shmid)
}

fn find_sem_by_key(sem: &[SemSlot; MAX_SEM_SETS], key: key_t) -> Option<usize> {
    if key == IPC_PRIVATE {
        return None;
    }
    sem.iter().position(|s| s.used && s.key == key)
}

fn find_sem_by_id(sem: &[SemSlot; MAX_SEM_SETS], semid: c_int) -> Option<usize> {
    sem.iter().position(|s| s.used && s.id == semid)
}

unsafe fn open_ipc_file(
    path: &mut [u8; MAX_PATH],
    prefix: &[u8],
    key: key_t,
    flags: c_int,
) -> Result<(c_int, key_t), c_int> {
    let mode = if (flags & 0o777) != 0 {
        (flags & 0o777) as libc::mode_t
    } else {
        0o600
    };

    if key == IPC_PRIVATE {
        for _ in 0..64 {
            let eff_key = next_priv_key();
            format_ipc_path(path, prefix, eff_key);
            let fd = open(
                path.as_ptr().cast::<c_char>(),
                O_RDWR | O_CLOEXEC | O_CREAT | O_EXCL,
                mode,
            );
            if fd >= 0 {
                return Ok((fd, eff_key));
            }
            let e = get_errno();
            if e != EEXIST {
                return Err(e);
            }
        }
        return Err(ENOSPC);
    }

    format_ipc_path(path, prefix, key);
    let mut oflags = O_RDWR | O_CLOEXEC;
    if (flags & IPC_CREAT) != 0 {
        oflags |= O_CREAT;
    }
    if (flags & (IPC_CREAT | IPC_EXCL)) == (IPC_CREAT | IPC_EXCL) {
        oflags |= O_EXCL;
    }

    let fd = open(path.as_ptr().cast::<c_char>(), oflags, mode);
    if fd < 0 {
        return Err(get_errno());
    }
    Ok((fd, key))
}

unsafe fn sem_can_apply(
    st: &SemFileState,
    ops: *const sembuf,
    nsops: usize,
) -> Result<bool, c_int> {
    for i in 0..nsops {
        let op = *ops.add(i);
        let idx = op.sem_num as usize;
        if idx >= st.nsems as usize {
            return Err(EFBIG);
        }
        let v = st.vals[idx].load(Ordering::Relaxed);
        if op.sem_op == 0 {
            if v != 0 {
                return Ok(false);
            }
        } else if op.sem_op < 0 && v + (op.sem_op as i32) < 0 {
            return Ok(false);
        }
    }
    Ok(true)
}

unsafe fn clock_monotonic_now() -> timespec {
    let mut ts = MaybeUninit::<timespec>::uninit();
    if libc::clock_gettime(libc::CLOCK_MONOTONIC, ts.as_mut_ptr()) == 0 {
        ts.assume_init()
    } else {
        timespec {
            tv_sec: 0,
            tv_nsec: 0,
        }
    }
}

fn add_timespec(a: timespec, b: timespec) -> timespec {
    let mut sec = a.tv_sec.saturating_add(b.tv_sec);
    let mut nsec = a.tv_nsec + b.tv_nsec;
    if nsec >= 1_000_000_000 {
        sec = sec.saturating_add(1);
        nsec -= 1_000_000_000;
    }
    timespec {
        tv_sec: sec,
        tv_nsec: nsec,
    }
}

fn remaining_timespec(deadline: timespec, now: timespec) -> Option<timespec> {
    if deadline.tv_sec < now.tv_sec
        || (deadline.tv_sec == now.tv_sec && deadline.tv_nsec <= now.tv_nsec)
    {
        return None;
    }
    let mut sec = deadline.tv_sec - now.tv_sec;
    let mut nsec = deadline.tv_nsec - now.tv_nsec;
    if nsec < 0 {
        sec -= 1;
        nsec += 1_000_000_000;
    }
    Some(timespec {
        tv_sec: sec,
        tv_nsec: nsec,
    })
}

/// Generates a System V IPC key from a pathname and project identifier.
///
/// # Safety
/// `pathname` must be a valid NUL-terminated C string pointer.
#[no_mangle]
pub unsafe extern "C" fn ftok(pathname: *const c_char, proj_id: c_int) -> key_t {
    if pathname.is_null() {
        set_errno(EINVAL);
        return -1;
    }
    let mut st = MaybeUninit::<stat>::uninit();
    if stat(pathname, st.as_mut_ptr()) != 0 {
        return -1;
    }
    let st = st.assume_init();
    (((st.st_ino as u32) & 0xffff)
        | (((st.st_dev as u32) & 0xff) << 16)
        | (((proj_id as u32) & 0xff) << 24)) as key_t
}

/// Allocates or retrieves a file-backed SysV shared memory segment.
///
/// # Safety
/// Matches the standard C `shmget(2)` contract.
#[no_mangle]
pub unsafe extern "C" fn shmget(key: key_t, size: size_t, shmflg: c_int) -> c_int {
    let _guard = FutexGuard::acquire(&G_LOCK);
    let table = &mut *G_TABLE.0.get();

    if let Some(idx) = find_shm_by_key(&table.shm, key) {
        let s = &table.shm[idx];
        if (shmflg & IPC_CREAT) != 0 && (shmflg & IPC_EXCL) != 0 {
            set_errno(EEXIST);
            return -1;
        }
        if size > s.size {
            set_errno(EINVAL);
            return -1;
        }
        return s.id;
    }

    let Some(slot_idx) = table.shm.iter().position(|s| !s.used) else {
        set_errno(ENOSPC);
        return -1;
    };

    let mut path = [0u8; MAX_PATH];
    let (fd, _eff_key) = match open_ipc_file(&mut path, b"/caracal_shm_", key, shmflg) {
        Ok(v) => v,
        Err(e) => {
            set_errno(e);
            return -1;
        }
    };

    let mut st = MaybeUninit::<stat>::uninit();
    if fstat(fd, st.as_mut_ptr()) != 0 {
        let e = get_errno();
        close(fd);
        set_errno(e);
        return -1;
    }
    let file_size = st.assume_init().st_size as usize;

    let eff_size = if file_size == 0 {
        if size == 0 {
            close(fd);
            if key == IPC_PRIVATE {
                unlink(path.as_ptr().cast::<c_char>());
            }
            set_errno(EINVAL);
            return -1;
        }
        if ftruncate(fd, size as libc::off_t) != 0 {
            let e = get_errno();
            close(fd);
            if key == IPC_PRIVATE {
                unlink(path.as_ptr().cast::<c_char>());
            }
            set_errno(e);
            return -1;
        }
        size
    } else if size == 0 {
        file_size
    } else if size > file_size {
        close(fd);
        set_errno(EINVAL);
        return -1;
    } else {
        size
    };

    let id = SHM_ID_BASE + slot_idx as c_int;
    let slot = &mut table.shm[slot_idx];
    *slot = ShmSlot::empty();
    slot.used = true;
    slot.id = id;
    slot.key = key;
    slot.size = eff_size;
    slot.fd = fd;
    let _ = copy_cstr(&mut slot.path, path.as_ptr().cast::<c_char>());
    id
}

/// Attaches a file-backed SysV shared memory segment via `mmap`.
///
/// # Safety
/// If non-null, `shmaddr` must be a valid mapping target address per `shmat(2)`.
#[no_mangle]
pub unsafe extern "C" fn shmat(shmid: c_int, shmaddr: *const c_void, shmflg: c_int) -> *mut c_void {
    let _guard = FutexGuard::acquire(&G_LOCK);
    let table = &mut *G_TABLE.0.get();

    let Some(idx) = find_shm_by_id(&table.shm, shmid) else {
        set_errno(EINVAL);
        return MAP_FAILED;
    };
    let s = &mut table.shm[idx];
    let prot = if (shmflg & SHM_RDONLY) != 0 {
        PROT_READ
    } else {
        PROT_READ | PROT_WRITE
    };
    let mflags = MAP_SHARED | if !shmaddr.is_null() { MAP_FIXED } else { 0 };
    let addr = mmap(shmaddr.cast_mut(), s.size, prot, mflags, s.fd, 0);
    if addr == MAP_FAILED {
        return MAP_FAILED;
    }
    s.addr = addr;
    addr
}

/// Detaches a previously attached SysV shared memory segment.
///
/// # Safety
/// `shmaddr` must be an address returned by `shmat`.
#[no_mangle]
pub unsafe extern "C" fn shmdt(shmaddr: *const c_void) -> c_int {
    let (sz, should_free, fd, path) = {
        let _guard = FutexGuard::acquire(&G_LOCK);
        let table = &mut *G_TABLE.0.get();

        let Some(idx) = table
            .shm
            .iter()
            .position(|s| s.used && s.addr == shmaddr.cast_mut())
        else {
            set_errno(EINVAL);
            return -1;
        };

        let s = &mut table.shm[idx];
        let sz = s.size;
        let should_free = s.rmid;
        let fd = s.fd;
        let path = s.path;
        s.addr = ptr::null_mut();
        if should_free {
            s.used = false;
            s.fd = 0;
        }
        (sz, should_free, fd, path)
    };

    munmap(shmaddr.cast_mut(), sz);
    if should_free {
        close(fd);
        unlink(path.as_ptr().cast::<c_char>());
    }
    0
}

/// Performs control operations on a SysV shared memory segment.
///
/// # Safety
/// For `IPC_STAT`, `buf` must be a valid writable pointer to `shmid_ds`.
#[no_mangle]
pub unsafe extern "C" fn shmctl(shmid: c_int, cmd: c_int, buf: *mut shmid_ds) -> c_int {
    let _guard = FutexGuard::acquire(&G_LOCK);
    let table = &mut *G_TABLE.0.get();

    let Some(idx) = find_shm_by_id(&table.shm, shmid) else {
        set_errno(EINVAL);
        return -1;
    };
    let s = &mut table.shm[idx];

    if cmd == IPC_RMID {
        s.rmid = true;
        unlink(s.path.as_ptr().cast::<c_char>());
        if s.addr.is_null() {
            close(s.fd);
            s.fd = 0;
            s.used = false;
        }
        return 0;
    }

    if cmd == IPC_STAT {
        if buf.is_null() {
            set_errno(EFAULT);
            return -1;
        }
        ptr::write_bytes(buf, 0, 1);
        (*buf).shm_segsz = s.size;
        (*buf).shm_perm.mode = 0o600;
        (*buf).shm_perm.uid = getuid();
        (*buf).shm_perm.gid = getgid();
        return 0;
    }

    0
}

/// Allocates or retrieves a file-backed SysV semaphore set.
///
/// # Safety
/// Matches the standard C `semget(2)` contract.
#[no_mangle]
pub unsafe extern "C" fn semget(key: key_t, nsems: c_int, semflg: c_int) -> c_int {
    if nsems < 0 || (nsems as usize) > MAX_SEM_NUM {
        set_errno(EINVAL);
        return -1;
    }

    let _guard = FutexGuard::acquire(&G_LOCK);
    let table = &mut *G_TABLE.0.get();

    if let Some(idx) = find_sem_by_key(&table.sem, key) {
        if (semflg & IPC_CREAT) != 0 && (semflg & IPC_EXCL) != 0 {
            set_errno(EEXIST);
            return -1;
        }
        return table.sem[idx].id;
    }

    let Some(slot_idx) = table.sem.iter().position(|s| !s.used) else {
        set_errno(ENOSPC);
        return -1;
    };

    let mut path = [0u8; MAX_PATH];
    let (fd, _eff_key) = match open_ipc_file(&mut path, b"/caracal_sem_", key, semflg) {
        Ok(v) => v,
        Err(e) => {
            set_errno(e);
            return -1;
        }
    };

    // Serialize initial sizing and header initialization across independent processes.
    let _ = libc::flock(fd, LOCK_EX);

    let mut st = MaybeUninit::<stat>::uninit();
    if fstat(fd, st.as_mut_ptr()) != 0 {
        let e = get_errno();
        let _ = libc::flock(fd, LOCK_UN);
        close(fd);
        set_errno(e);
        return -1;
    }
    let created = st.assume_init().st_size == 0;
    if created {
        if nsems == 0 {
            let _ = libc::flock(fd, LOCK_UN);
            close(fd);
            if key == IPC_PRIVATE {
                unlink(path.as_ptr().cast::<c_char>());
            }
            set_errno(EINVAL);
            return -1;
        }
        if ftruncate(fd, size_of::<SemFileState>() as libc::off_t) != 0 {
            let e = get_errno();
            let _ = libc::flock(fd, LOCK_UN);
            close(fd);
            if key == IPC_PRIVATE {
                unlink(path.as_ptr().cast::<c_char>());
            }
            set_errno(e);
            return -1;
        }
    }

    let raw = mmap(
        ptr::null_mut(),
        size_of::<SemFileState>(),
        PROT_READ | PROT_WRITE,
        MAP_SHARED,
        fd,
        0,
    );
    if raw == MAP_FAILED {
        let e = get_errno();
        let _ = libc::flock(fd, LOCK_UN);
        close(fd);
        set_errno(e);
        return -1;
    }

    let state = raw.cast::<SemFileState>();
    if created || (*state).magic.load(Ordering::Acquire) != SEM_STATE_MAGIC {
        ptr::write(
            state,
            SemFileState {
                magic: AtomicU32::new(0),
                nsems: if nsems > 0 { nsems as u32 } else { 1 },
                lock: FutexMutex::new(),
                wait_seq: AtomicU32::new(0),
                vals: [const { AtomicI32::new(0) }; MAX_SEM_NUM],
                pids: [const { AtomicU16::new(0) }; MAX_SEM_NUM],
            },
        );
        (*state).magic.store(SEM_STATE_MAGIC, Ordering::Release);
    }

    let _ = libc::flock(fd, LOCK_UN);

    let id = SEM_ID_BASE + slot_idx as c_int;
    let slot = &mut table.sem[slot_idx];
    *slot = SemSlot::empty();
    slot.used = true;
    slot.id = id;
    slot.key = key;
    slot.fd = fd;
    slot.state = state;
    let _ = copy_cstr(&mut slot.path, path.as_ptr().cast::<c_char>());
    id
}

/// Executes atomic operations on a SysV semaphore set with an optional timeout.
///
/// # Safety
/// `sops` must point to at least `nsops` initialized `sembuf` elements if `nsops > 0`.
/// If non-null, `timeout` must point to a valid `timespec`.
#[no_mangle]
pub unsafe extern "C" fn semtimedop(
    semid: c_int,
    sops: *mut sembuf,
    nsops: size_t,
    timeout: *const timespec,
) -> c_int {
    if sops.is_null() && nsops > 0 {
        set_errno(EFAULT);
        return -1;
    }
    if nsops == 0 {
        return 0;
    }

    let state_ptr = {
        let _guard = FutexGuard::acquire(&G_LOCK);
        let table = &*G_TABLE.0.get();
        match find_sem_by_id(&table.sem, semid) {
            Some(idx) if !table.sem[idx].state.is_null() => table.sem[idx].state,
            _ => {
                set_errno(EINVAL);
                return -1;
            }
        }
    };

    let deadline = if timeout.is_null() {
        None
    } else {
        let t = *timeout;
        if t.tv_sec < 0 || t.tv_nsec < 0 || t.tv_nsec >= 1_000_000_000 {
            set_errno(EINVAL);
            return -1;
        }
        Some(add_timespec(clock_monotonic_now(), t))
    };

    let mut nonblock = false;
    for i in 0..nsops {
        if ((*sops.add(i)).sem_flg as c_int & IPC_NOWAIT) != 0 {
            nonblock = true;
            break;
        }
    }

    let st = &*state_ptr;
    let pid = getpid() as u16;
    loop {
        st.lock.lock();
        let can = match sem_can_apply(st, sops, nsops) {
            Ok(v) => v,
            Err(e) => {
                st.lock.unlock();
                set_errno(e);
                return -1;
            }
        };

        if can {
            for i in 0..nsops {
                let op = *sops.add(i);
                let idx = op.sem_num as usize;
                let cur = st.vals[idx].load(Ordering::Relaxed);
                st.vals[idx].store(cur + op.sem_op as i32, Ordering::Relaxed);
                st.pids[idx].store(pid, Ordering::Relaxed);
            }
            st.wait_seq.fetch_add(1, Ordering::Release);
            st.lock.unlock();
            let _ = futex_wake(&st.wait_seq, c_int::MAX);
            return 0;
        }

        if nonblock {
            st.lock.unlock();
            set_errno(EAGAIN);
            return -1;
        }

        let seq = st.wait_seq.load(Ordering::Relaxed);
        st.lock.unlock();

        let wait_rc = if let Some(dl) = deadline {
            let Some(rem) = remaining_timespec(dl, clock_monotonic_now()) else {
                set_errno(EAGAIN);
                return -1;
            };
            futex_wait(&st.wait_seq, seq, &rem)
        } else {
            futex_wait(&st.wait_seq, seq, ptr::null())
        };

        if wait_rc == -1 {
            let e = get_errno();
            if e == ETIMEDOUT {
                set_errno(EAGAIN);
                return -1;
            }
            if e != EAGAIN && e != EINTR {
                set_errno(e);
                return -1;
            }
        }
    }
}

/// Executes atomic operations on a SysV semaphore set.
///
/// # Safety
/// `sops` must point to at least `nsops` initialized `sembuf` elements if `nsops > 0`.
#[no_mangle]
pub unsafe extern "C" fn semop(semid: c_int, sops: *mut sembuf, nsops: size_t) -> c_int {
    semtimedop(semid, sops, nsops, ptr::null())
}

/// Performs control operations on a SysV semaphore set.
///
/// On `x86_64` and `aarch64` SysV ABIs, the optional 4th `union semun`
/// argument of `semctl(semid, semnum, cmd, ...)` is passed in the 4th
/// integer register (`rcx` / `x3`), so accepting `arg: usize` matches both
/// 3-argument and 4-argument C call sites without nightly `c_variadic`.
///
/// # Safety
/// `arg` must match the expected `union semun` member for `cmd`.
#[no_mangle]
pub unsafe extern "C" fn semctl(semid: c_int, semnum: c_int, cmd: c_int, arg: usize) -> c_int {
    let state_ptr = {
        let _guard = FutexGuard::acquire(&G_LOCK);
        let table = &mut *G_TABLE.0.get();
        let Some(idx) = find_sem_by_id(&table.sem, semid) else {
            set_errno(EINVAL);
            return -1;
        };
        let s = &mut table.sem[idx];
        if s.state.is_null() {
            set_errno(EINVAL);
            return -1;
        }
        if cmd == IPC_RMID {
            let st = s.state;
            let fd = s.fd;
            unlink(s.path.as_ptr().cast::<c_char>());
            munmap(st.cast::<c_void>(), size_of::<SemFileState>());
            close(fd);
            s.state = ptr::null_mut();
            s.fd = 0;
            s.used = false;
            return 0;
        }
        s.state
    };

    let st = &*state_ptr;
    let mut wake = false;
    let ret = {
        let _sguard = FutexGuard::acquire(&st.lock);
        match cmd {
            CMD_SETVAL => {
                if semnum < 0 || (semnum as u32) >= st.nsems {
                    set_errno(EINVAL);
                    -1
                } else {
                    st.vals[semnum as usize].store(arg as c_int, Ordering::Relaxed);
                    st.pids[semnum as usize].store(getpid() as u16, Ordering::Relaxed);
                    st.wait_seq.fetch_add(1, Ordering::Release);
                    wake = true;
                    0
                }
            }
            CMD_GETVAL => {
                if semnum < 0 || (semnum as u32) >= st.nsems {
                    set_errno(EINVAL);
                    -1
                } else {
                    st.vals[semnum as usize].load(Ordering::Relaxed)
                }
            }
            CMD_GETALL => {
                let arr = arg as *mut c_ushort;
                if arr.is_null() {
                    set_errno(EFAULT);
                    -1
                } else {
                    for (i, val) in st.vals.iter().enumerate().take(st.nsems as usize) {
                        *arr.add(i) = val.load(Ordering::Relaxed) as c_ushort;
                    }
                    0
                }
            }
            CMD_SETALL => {
                let arr = arg as *const c_ushort;
                if arr.is_null() {
                    set_errno(EFAULT);
                    -1
                } else {
                    for (i, val) in st.vals.iter().enumerate().take(st.nsems as usize) {
                        val.store(*arr.add(i) as i32, Ordering::Relaxed);
                    }
                    st.wait_seq.fetch_add(1, Ordering::Release);
                    wake = true;
                    0
                }
            }
            CMD_GETPID => {
                if semnum < 0 || (semnum as u32) >= st.nsems {
                    set_errno(EINVAL);
                    -1
                } else {
                    st.pids[semnum as usize].load(Ordering::Relaxed) as c_int
                }
            }
            IPC_STAT => {
                let buf = arg as *mut semid_ds;
                if buf.is_null() {
                    set_errno(EFAULT);
                    -1
                } else {
                    ptr::write_bytes(buf, 0, 1);
                    (*buf).sem_nsems = st.nsems as _;
                    (*buf).sem_perm.mode = 0o600;
                    (*buf).sem_perm.uid = getuid();
                    (*buf).sem_perm.gid = getgid();
                    0
                }
            }
            _ => 0,
        }
    };

    if wake {
        let _ = futex_wake(&st.wait_seq, c_int::MAX);
    }
    ret
}

fn parse_virt_id_bytes(raw: &[u8]) -> Option<u32> {
    if raw.is_empty() || !raw.iter().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut val = 0u64;
    for &b in raw {
        val = val.checked_mul(10)?.checked_add(u64::from(b - b'0'))?;
        if val > u64::from(u32::MAX) {
            return None;
        }
    }
    Some(val as u32)
}

unsafe fn read_virt_id_env(name: *const c_char) -> Option<u32> {
    let ptr = getenv(name);
    if ptr.is_null() {
        return None;
    }
    let len = c_strlen(ptr);
    let bytes = core::slice::from_raw_parts(ptr.cast::<u8>(), len);
    parse_virt_id_bytes(bytes)
}

type IdFn = unsafe extern "C" fn() -> libc::uid_t;

const VIRT_ID_UNINIT: u64 = u64::MAX;
const VIRT_ID_NONE: u64 = u64::MAX - 1;

static VIRT_UID_CACHE: AtomicU64 = AtomicU64::new(VIRT_ID_UNINIT);
static VIRT_GID_CACHE: AtomicU64 = AtomicU64::new(VIRT_ID_UNINIT);
static REAL_GETUID: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
static REAL_GETEUID: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
static REAL_GETGID: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());
static REAL_GETEGID: AtomicPtr<c_void> = AtomicPtr::new(ptr::null_mut());

#[inline]
fn decode_virt_id(raw: u64) -> Option<u32> {
    if raw == VIRT_ID_UNINIT || raw == VIRT_ID_NONE {
        None
    } else {
        Some(raw as u32)
    }
}

#[inline]
fn encode_virt_id(val: Option<u32>) -> u64 {
    match val {
        Some(v) => u64::from(v),
        None => VIRT_ID_NONE,
    }
}

#[inline]
unsafe fn cached_virt_id(cache: &AtomicU64, env: *const c_char) -> Option<u32> {
    let cur = cache.load(Ordering::Acquire);
    if cur != VIRT_ID_UNINIT {
        return decode_virt_id(cur);
    }
    let parsed = read_virt_id_env(env);
    cache.store(encode_virt_id(parsed), Ordering::Release);
    parsed
}

unsafe fn resolve_id_fn(cache: &AtomicPtr<c_void>, sym: *const c_char) -> Option<IdFn> {
    let cur = cache.load(Ordering::Acquire);
    if !cur.is_null() {
        return Some(core::mem::transmute::<*mut c_void, IdFn>(cur));
    }
    let resolved = libc::dlsym(libc::RTLD_NEXT, sym);
    if resolved.is_null() {
        return None;
    }
    cache.store(resolved, Ordering::Release);
    Some(core::mem::transmute::<*mut c_void, IdFn>(resolved))
}

/// Fast-path `getuid(2)` returning cached `CARACAL_VIRT_UID` when configured.
///
/// # Safety
/// Matches the standard C `getuid(2)` contract.
#[no_mangle]
pub unsafe extern "C" fn getuid() -> libc::uid_t {
    if let Some(uid) = cached_virt_id(&VIRT_UID_CACHE, c"CARACAL_VIRT_UID".as_ptr()) {
        return uid;
    }
    if let Some(f) = resolve_id_fn(&REAL_GETUID, c"getuid".as_ptr()) {
        f()
    } else {
        libc::syscall(libc::SYS_getuid) as libc::uid_t
    }
}

/// Fast-path `geteuid(2)` returning cached `CARACAL_VIRT_UID` when configured.
///
/// # Safety
/// Matches the standard C `geteuid(2)` contract.
#[no_mangle]
pub unsafe extern "C" fn geteuid() -> libc::uid_t {
    if let Some(uid) = cached_virt_id(&VIRT_UID_CACHE, c"CARACAL_VIRT_UID".as_ptr()) {
        return uid;
    }
    if let Some(f) = resolve_id_fn(&REAL_GETEUID, c"geteuid".as_ptr()) {
        f()
    } else {
        libc::syscall(libc::SYS_geteuid) as libc::uid_t
    }
}

/// Fast-path `getgid(2)` returning cached `CARACAL_VIRT_GID` when configured.
///
/// # Safety
/// Matches the standard C `getgid(2)` contract.
#[no_mangle]
pub unsafe extern "C" fn getgid() -> libc::gid_t {
    if let Some(gid) = cached_virt_id(&VIRT_GID_CACHE, c"CARACAL_VIRT_GID".as_ptr()) {
        return gid;
    }
    if let Some(f) = resolve_id_fn(&REAL_GETGID, c"getgid".as_ptr()) {
        f()
    } else {
        libc::syscall(libc::SYS_getgid) as libc::gid_t
    }
}

/// Fast-path `getegid(2)` returning cached `CARACAL_VIRT_GID` when configured.
///
/// # Safety
/// Matches the standard C `getegid(2)` contract.
#[no_mangle]
pub unsafe extern "C" fn getegid() -> libc::gid_t {
    if let Some(gid) = cached_virt_id(&VIRT_GID_CACHE, c"CARACAL_VIRT_GID".as_ptr()) {
        return gid;
    }
    if let Some(f) = resolve_id_fn(&REAL_GETEGID, c"getegid".as_ptr()) {
        f()
    } else {
        libc::syscall(libc::SYS_getegid) as libc::gid_t
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::UnsafeCell;
    use std::sync::Arc;
    use std::thread;

    #[test]
    fn futex_mutex_contended_increments_and_c_strlen() {
        struct SharedCounter {
            mu: FutexMutex,
            val: UnsafeCell<usize>,
        }
        unsafe impl Sync for SharedCounter {}
        unsafe impl Send for SharedCounter {}

        let shared = Arc::new(SharedCounter {
            mu: FutexMutex::new(),
            val: UnsafeCell::new(0),
        });
        let handles: Vec<_> = (0..4)
            .map(|_| {
                let s = Arc::clone(&shared);
                thread::spawn(move || {
                    for _ in 0..1000 {
                        let _g = FutexGuard::acquire(&s.mu);
                        unsafe {
                            *s.val.get() += 1;
                        }
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
        assert_eq!(unsafe { *shared.val.get() }, 4000);

        unsafe {
            assert_eq!(c_strlen(c"caracal".as_ptr()), 7);
            assert_eq!(c_strlen(c"".as_ptr()), 0);
        }
    }

    #[test]
    fn parse_virt_id_bytes_validates_u32() {
        assert_eq!(parse_virt_id_bytes(b"1000"), Some(1000));
        assert_eq!(parse_virt_id_bytes(b"0"), Some(0));
        assert_eq!(parse_virt_id_bytes(b"4294967295"), Some(u32::MAX));
        assert_eq!(parse_virt_id_bytes(b""), None);
        assert_eq!(parse_virt_id_bytes(b"-1"), None);
        assert_eq!(parse_virt_id_bytes(b"1000a"), None);
        assert_eq!(parse_virt_id_bytes(b"4294967296"), None);
    }

    #[test]
    fn empty_slots_are_zero_initialized_for_bss() {
        let shm = ShmSlot::empty();
        let sem = SemSlot::empty();
        let shm_bytes = unsafe {
            core::slice::from_raw_parts((&shm as *const ShmSlot).cast::<u8>(), size_of::<ShmSlot>())
        };
        let sem_bytes = unsafe {
            core::slice::from_raw_parts((&sem as *const SemSlot).cast::<u8>(), size_of::<SemSlot>())
        };
        assert!(shm_bytes.iter().all(|&b| b == 0));
        assert!(sem_bytes.iter().all(|&b| b == 0));
    }

    #[test]
    fn virt_id_atomic_sentinels_round_trip() {
        assert_eq!(decode_virt_id(VIRT_ID_UNINIT), None);
        assert_eq!(decode_virt_id(encode_virt_id(None)), None);
        assert_eq!(decode_virt_id(encode_virt_id(Some(0))), Some(0));
        assert_eq!(decode_virt_id(encode_virt_id(Some(1000))), Some(1000));
        assert_eq!(
            decode_virt_id(encode_virt_id(Some(u32::MAX))),
            Some(u32::MAX)
        );
    }
}
