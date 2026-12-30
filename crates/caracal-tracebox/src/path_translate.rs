use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::time::{Duration, Instant};

pub const MAX_BINDS: usize = 32;
pub const PATH_MAX: usize = 4096;
const NAME_MAX: usize = 255;
const MAX_SYMLINK_DEPTH: usize = 40;
const SYMLINK_CACHE_MAX_ENTRIES: usize = 2048;
const DIR_CACHE_MAX_ENTRIES: usize = 1024;
const SYMLINK_CACHE_TTL: Duration = Duration::from_millis(500);
const SYMLINK_CACHE_TTL_CHECK_STRIDE: u32 = 64;

struct BindEntry {
    host: Vec<u8>,
    guest: Vec<u8>,
    readonly: bool,
}

struct SymlinkCache {
    entries: HashMap<Vec<u8>, Option<Vec<u8>>>,
    dir_cache: HashSet<Vec<u8>>,
    last_refresh: Instant,
    checks: u32,
}

impl SymlinkCache {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
            dir_cache: HashSet::new(),
            last_refresh: Instant::now(),
            checks: 0,
        }
    }

    fn maybe_expire(&mut self) {
        self.checks = self.checks.wrapping_add(1);
        if self.checks & (SYMLINK_CACHE_TTL_CHECK_STRIDE - 1) == 0
            && (!self.entries.is_empty() || !self.dir_cache.is_empty())
            && self.last_refresh.elapsed() >= SYMLINK_CACHE_TTL
        {
            self.entries.clear();
            self.dir_cache.clear();
            self.last_refresh = Instant::now();
        }
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.dir_cache.clear();
        self.last_refresh = Instant::now();
    }

    fn get_no_expire(&self, key: &[u8]) -> Option<Option<&[u8]>> {
        self.entries.get(key).map(|v| v.as_deref())
    }

    fn contains_dir(&self, dir: &[u8]) -> bool {
        self.dir_cache.contains(dir)
    }

    fn insert_dir(&mut self, dir: &[u8]) {
        if self.dir_cache.contains(dir) {
            return;
        }
        if self.dir_cache.len() >= DIR_CACHE_MAX_ENTRIES {
            self.dir_cache.clear();
        }
        self.dir_cache.insert(dir.to_vec());
    }

    fn insert(&mut self, key: &[u8], val: Option<Vec<u8>>) {
        if self.entries.len() >= SYMLINK_CACHE_MAX_ENTRIES {
            self.entries.clear();
            self.dir_cache.clear();
            self.last_refresh = Instant::now();
        }
        self.entries.insert(key.to_vec(), val);
    }
}

fn is_clean_single_rel_component(path: &[u8]) -> bool {
    !path.is_empty()
        && path.len() <= NAME_MAX
        && path != b"."
        && path != b".."
        && !path.contains(&b'/')
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PathRewriteMeta {
    pub readonly: bool,
    pub can_keep_unmodified: bool,
    pub in_rootfs: bool,
}

fn is_clean_abs_guest_path(path: &[u8]) -> bool {
    if path.len() <= 1 || path[0] != b'/' || path[path.len() - 1] == b'/' {
        return false;
    }
    let mut i = 1usize;
    while i < path.len() {
        let start = i;
        while i < path.len() && path[i] != b'/' {
            i += 1;
        }
        let seg = &path[start..i];
        if seg.is_empty() || seg == b"." || seg == b".." || seg.len() > NAME_MAX {
            return false;
        }
        if i < path.len() {
            i += 1;
        }
    }
    true
}

struct PathScratch {
    pending: Vec<u8>,
    next_pending: Vec<u8>,
    resolved_guest: Vec<u8>,
    candidate_host: Vec<u8>,
    base_host: Vec<u8>,
    base_guest: Vec<u8>,
}

impl PathScratch {
    fn new() -> Self {
        Self {
            pending: Vec::with_capacity(256),
            next_pending: Vec::with_capacity(256),
            resolved_guest: Vec::with_capacity(256),
            candidate_host: Vec::with_capacity(256),
            base_host: Vec::with_capacity(256),
            base_guest: Vec::with_capacity(256),
        }
    }
}

pub struct PathCtx {
    pub rootfs: Vec<u8>,
    binds: Vec<BindEntry>,
    bind_first_bytes: [bool; 256],
    has_root_bind: bool,
    symlink_cache: RefCell<SymlinkCache>,
    cwd_cache: RefCell<HashMap<libc::pid_t, Vec<u8>>>,
    scratch: RefCell<PathScratch>,
}

enum ReadlinkRes {
    Link(Vec<u8>),
    NotLink,
    Missing,
}

fn starts_with_dir(path: &[u8], prefix: &[u8]) -> bool {
    if prefix == b"/" {
        return path.first() == Some(&b'/');
    }
    if !path.starts_with(prefix) {
        return false;
    }
    path.len() == prefix.len() || path.get(prefix.len()) == Some(&b'/')
}

pub fn path_normalize(input: &[u8]) -> Result<Vec<u8>, i32> {
    let mut segs: Vec<&[u8]> = Vec::new();
    let mut i = 0usize;
    while i < input.len() {
        while i < input.len() && input[i] == b'/' {
            i += 1;
        }
        if i >= input.len() {
            break;
        }
        let start = i;
        while i < input.len() && input[i] != b'/' {
            i += 1;
        }
        let seg = &input[start..i];
        if seg == b"." {
            continue;
        }
        if seg == b".." {
            segs.pop();
            continue;
        }
        if segs.len() >= 256 {
            return Err(-libc::ENAMETOOLONG);
        }
        segs.push(seg);
    }

    let mut out = Vec::with_capacity(input.len().max(1) + 1);
    out.push(b'/');
    for (idx, seg) in segs.iter().enumerate() {
        if idx > 0 {
            if out.len() + 1 >= PATH_MAX {
                return Err(-libc::ENAMETOOLONG);
            }
            out.push(b'/');
        }
        if out.len() + seg.len() >= PATH_MAX {
            return Err(-libc::ENAMETOOLONG);
        }
        out.extend_from_slice(seg);
    }
    Ok(out)
}

fn realpath_existing(path: &[u8]) -> Option<Vec<u8>> {
    let cpath = CString::new(path).ok()?;
    let mut resolved = [0u8; PATH_MAX];
    let ptr = unsafe { libc::realpath(cpath.as_ptr(), resolved.as_mut_ptr().cast()) };
    if ptr.is_null() {
        return None;
    }
    let len = unsafe { libc::strlen(resolved.as_ptr().cast()) };
    let mut out = resolved[..len].to_vec();
    while out.len() > 1 && out.last() == Some(&b'/') {
        out.pop();
    }
    Some(out)
}

fn canonicalize_bind_host(host: &[u8]) -> Result<Vec<u8>, i32> {
    let norm = path_normalize(host).map_err(|_| -libc::EINVAL)?;
    if let Some(real) = realpath_existing(&norm) {
        return Ok(real);
    }
    let mut split = norm.len();
    while split > 1 {
        let Some(pos) = norm[..split].iter().rposition(|&b| b == b'/') else {
            break;
        };
        let prefix = if pos == 0 {
            b"/".as_slice()
        } else {
            &norm[..pos]
        };
        if let Some(mut base) = realpath_existing(prefix) {
            let tail = &norm[pos..];
            if base == b"/" {
                return Ok(tail.to_vec());
            }
            if base.len() + tail.len() >= PATH_MAX {
                return Err(-libc::ENAMETOOLONG);
            }
            base.extend_from_slice(tail);
            return Ok(base);
        }
        split = pos;
    }
    Ok(norm)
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

fn readlink_cstr_into(cpath: &[u8], out: &mut Vec<u8>) -> Result<(), i32> {
    let mut buf = [0u8; PATH_MAX];
    let n = unsafe {
        libc::readlink(
            cpath.as_ptr().cast(),
            buf.as_mut_ptr().cast(),
            buf.len() - 1,
        )
    };
    if n < 0 {
        return Err(-crate::mem_io::errno());
    }
    out.clear();
    out.extend_from_slice(&buf[..n as usize]);
    Ok(())
}

fn read_proc_cwd_into(pid: libc::pid_t, out: &mut Vec<u8>) -> Result<(), i32> {
    let mut p = [0u8; 48];
    let prefix = b"/proc/";
    p[..prefix.len()].copy_from_slice(prefix);
    let mut pos = write_dec_i64(&mut p, prefix.len(), i64::from(pid)).ok_or(-libc::EINVAL)?;
    let suffix = b"/cwd\0";
    if pos + suffix.len() > p.len() {
        return Err(-libc::EINVAL);
    }
    p[pos..pos + suffix.len()].copy_from_slice(suffix);
    pos += suffix.len();
    readlink_cstr_into(&p[..pos], out)
}

fn read_proc_fd_into(pid: libc::pid_t, dirfd: libc::c_int, out: &mut Vec<u8>) -> Result<(), i32> {
    let mut p = [0u8; 48];
    let prefix = b"/proc/";
    p[..prefix.len()].copy_from_slice(prefix);
    let mut pos = write_dec_i64(&mut p, prefix.len(), i64::from(pid)).ok_or(-libc::EINVAL)?;
    let mid = b"/fd/";
    if pos + mid.len() > p.len() {
        return Err(-libc::EINVAL);
    }
    p[pos..pos + mid.len()].copy_from_slice(mid);
    pos += mid.len();
    pos = write_dec_i64(&mut p, pos, i64::from(dirfd)).ok_or(-libc::EINVAL)?;
    if pos >= p.len() {
        return Err(-libc::EINVAL);
    }
    p[pos] = 0;
    pos += 1;
    readlink_cstr_into(&p[..pos], out)
}

fn readlink_host_cstr(path_nul: &[u8]) -> ReadlinkRes {
    if path_nul.len() <= 1 || path_nul.last() != Some(&0) {
        return ReadlinkRes::Missing;
    }
    if path_nul[..path_nul.len() - 1].contains(&0) {
        return ReadlinkRes::Missing;
    }
    let mut buf = [0u8; PATH_MAX];
    let n = unsafe {
        libc::readlink(
            path_nul.as_ptr().cast(),
            buf.as_mut_ptr().cast(),
            buf.len() - 1,
        )
    };
    if n > 0 {
        ReadlinkRes::Link(buf[..n as usize].to_vec())
    } else if n == 0 {
        ReadlinkRes::NotLink
    } else {
        let e = crate::mem_io::errno();
        if e == libc::EINVAL {
            ReadlinkRes::NotLink
        } else if e == libc::ENOENT || e == libc::ENOTDIR {
            ReadlinkRes::Missing
        } else {
            ReadlinkRes::NotLink
        }
    }
}

impl PathCtx {
    pub fn new(rootfs: &[u8]) -> Result<Self, i32> {
        let crootfs = CString::new(rootfs).map_err(|_| -libc::EINVAL)?;
        let mut resolved = [0u8; PATH_MAX];
        let ptr = unsafe { libc::realpath(crootfs.as_ptr(), resolved.as_mut_ptr().cast()) };
        if ptr.is_null() {
            return Err(-crate::mem_io::errno());
        }
        let len = unsafe { libc::strlen(resolved.as_ptr().cast()) };
        let mut r = resolved[..len].to_vec();
        while r.len() > 1 && r.last() == Some(&b'/') {
            r.pop();
        }
        Ok(Self {
            rootfs: r,
            binds: Vec::new(),
            bind_first_bytes: [false; 256],
            has_root_bind: false,
            symlink_cache: RefCell::new(SymlinkCache::new()),
            cwd_cache: RefCell::new(HashMap::new()),
            scratch: RefCell::new(PathScratch::new()),
        })
    }

    fn rebuild_bind_index(&mut self) {
        self.binds.sort_by_key(|a| std::cmp::Reverse(a.guest.len()));
        self.bind_first_bytes = [false; 256];
        self.has_root_bind = false;
        for b in &self.binds {
            if b.guest == b"/" {
                self.has_root_bind = true;
            } else if let Some(&fb) = b.guest.get(1) {
                self.bind_first_bytes[usize::from(fb)] = true;
            }
        }
        self.symlink_cache.borrow_mut().clear();
    }

    pub fn invalidate_symlink_cache(&self) {
        self.symlink_cache.borrow_mut().clear();
    }

    pub fn invalidate_all_cwds(&self) {
        self.cwd_cache.borrow_mut().clear();
    }

    pub fn remove_pid_cwd(&self, pid: libc::pid_t) {
        self.cwd_cache.borrow_mut().remove(&pid);
    }

    fn get_or_read_proc_cwd_into(&self, pid: libc::pid_t, out: &mut Vec<u8>) -> Result<(), i32> {
        if let Some(cached) = self.cwd_cache.borrow().get(&pid) {
            out.clear();
            out.extend_from_slice(cached);
            return Ok(());
        }
        read_proc_cwd_into(pid, out)?;
        self.cwd_cache.borrow_mut().insert(pid, out.clone());
        Ok(())
    }

    #[cfg(test)]
    fn get_or_read_proc_cwd(&self, pid: libc::pid_t) -> Result<Vec<u8>, i32> {
        let mut out = Vec::new();
        self.get_or_read_proc_cwd_into(pid, &mut out)?;
        Ok(out)
    }

    pub fn has_override_bind(&self, norm_guest: &[u8]) -> bool {
        if !self.has_root_bind {
            let Some(&fb) = norm_guest.get(1) else {
                return false;
            };
            if !self.bind_first_bytes[usize::from(fb)] {
                return false;
            }
        }
        self.binds
            .iter()
            .any(|b| b.host != b.guest && starts_with_dir(norm_guest, &b.guest))
    }

    fn is_bind_match(&self, norm_guest: &[u8]) -> Option<bool> {
        let may_match_bind = self.has_root_bind
            || norm_guest
                .get(1)
                .is_some_and(|&fb| self.bind_first_bytes[usize::from(fb)]);
        if !may_match_bind {
            return None;
        }
        // `binds` is sorted by `guest.len()` descending, so the first match is the longest.
        self.binds
            .iter()
            .find(|b| starts_with_dir(norm_guest, &b.guest))
            .map(|b| b.readonly)
    }

    fn has_bind_under(&self, norm_guest: &[u8]) -> bool {
        if norm_guest == b"/" {
            return !self.binds.is_empty();
        }
        let Some(&fb) = norm_guest.get(1) else {
            return false;
        };
        if !self.bind_first_bytes[usize::from(fb)] {
            return false;
        }
        self.binds
            .iter()
            .any(|b| starts_with_dir(&b.guest, norm_guest))
    }

    pub fn add_bind(&mut self, host: &[u8], guest: &[u8]) -> Result<(), i32> {
        self.add_bind_with_flags(host, guest, false)
    }

    pub fn add_bind_with_flags(
        &mut self,
        host: &[u8],
        guest: &[u8],
        readonly: bool,
    ) -> Result<(), i32> {
        let hnorm = canonicalize_bind_host(host)?;
        let gnorm = path_normalize(guest).map_err(|_| -libc::EINVAL)?;
        if let Some(existing) = self.binds.iter_mut().find(|b| b.guest == gnorm) {
            existing.host = hnorm;
            existing.readonly = readonly;
            self.rebuild_bind_index();
            return Ok(());
        }
        if self.binds.len() >= MAX_BINDS {
            return Err(-libc::ENOSPC);
        }
        self.binds.push(BindEntry {
            host: hnorm,
            guest: gnorm,
            readonly,
        });
        self.rebuild_bind_index();
        Ok(())
    }

    pub fn remove_bind(&mut self, guest: &[u8]) -> Result<(), i32> {
        let gnorm = path_normalize(guest).map_err(|_| -libc::EINVAL)?;
        if gnorm == b"/" {
            return Err(-libc::EINVAL);
        }
        if let Some(idx) = self.binds.iter().position(|b| b.guest == gnorm) {
            self.binds.remove(idx);
            self.rebuild_bind_index();
            Ok(())
        } else {
            Err(-libc::ENOENT)
        }
    }

    pub fn add_default_binds(&mut self) {
        let _ = self.add_bind(b"/proc", b"/proc");
        let _ = self.add_bind(b"/dev", b"/dev");
        let _ = self.add_bind(b"/sys", b"/sys");
        if self.rootfs != b"/" {
            let mut shm = Vec::with_capacity(self.rootfs.len() + b"/dev/shm".len());
            shm.extend_from_slice(&self.rootfs);
            shm.extend_from_slice(b"/dev/shm");
            let _ = self.add_bind(&shm, b"/dev/shm");
        }
    }

    /// Reverse-translates a host path back to a guest path into `out`.
    pub fn host_to_guest_into(&self, host_path: &[u8], out: &mut Vec<u8>) {
        out.clear();
        if host_path.first() != Some(&b'/') {
            out.extend_from_slice(host_path);
            return;
        }

        // Check longest matching bind mount first.
        let mut best: Option<usize> = None;
        let mut best_len = 0usize;
        for (i, b) in self.binds.iter().enumerate() {
            if starts_with_dir(host_path, &b.host) && b.host.len() > best_len {
                best = Some(i);
                best_len = b.host.len();
            }
        }
        if let Some(idx) = best {
            let b = &self.binds[idx];
            let rest = &host_path[best_len..];
            if b.guest == b"/" {
                if rest.is_empty() {
                    out.push(b'/');
                } else {
                    out.extend_from_slice(rest);
                }
                return;
            }
            out.extend_from_slice(&b.guest);
            out.extend_from_slice(rest);
            return;
        }

        if starts_with_dir(host_path, &self.rootfs) {
            let rest = &host_path[self.rootfs.len()..];
            if rest.is_empty() {
                out.push(b'/');
            } else {
                out.extend_from_slice(rest);
            }
            return;
        }

        out.extend_from_slice(host_path);
    }

    /// Reverse-translates a host path back to a guest path.
    pub fn host_to_guest(&self, host_path: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        self.host_to_guest_into(host_path, &mut out);
        out
    }

    fn map_abs_guest_to_host_into(
        &self,
        norm_guest: &[u8],
        out: &mut Vec<u8>,
    ) -> Result<(bool, bool), i32> {
        out.clear();
        let may_match_bind = self.has_root_bind
            || norm_guest
                .get(1)
                .is_some_and(|&fb| self.bind_first_bytes[usize::from(fb)]);
        if may_match_bind {
            // `binds` is sorted by `guest.len()` descending, so the first match is the longest.
            if let Some(b) = self
                .binds
                .iter()
                .find(|b| starts_with_dir(norm_guest, &b.guest))
            {
                let rest = &norm_guest[b.guest.len()..];
                if b.host == b"/" {
                    if rest.is_empty() {
                        out.push(b'/');
                    } else {
                        out.extend_from_slice(rest);
                    }
                } else {
                    out.extend_from_slice(&b.host);
                    out.extend_from_slice(rest);
                }
                return Ok((true, b.readonly));
            }
        }

        if norm_guest == b"/" {
            out.extend_from_slice(&self.rootfs);
            return Ok((false, false));
        }
        if self.rootfs.len() + norm_guest.len() >= PATH_MAX {
            return Err(-libc::ENAMETOOLONG);
        }
        out.extend_from_slice(&self.rootfs);
        out.extend_from_slice(norm_guest);
        Ok((false, false))
    }

    /// Translates a guest path (relative to dirfd or AT_FDCWD) to a host path.
    pub fn guest_to_host(
        &self,
        pid: libc::pid_t,
        dirfd: libc::c_int,
        guest_path: &[u8],
        follow_last_symlink: bool,
    ) -> Result<Vec<u8>, i32> {
        self.guest_to_host_ex(pid, dirfd, guest_path, follow_last_symlink)
            .map(|(p, _)| p)
    }

    /// Translates a guest path to `(host_path, is_readonly_bind)`.
    pub fn guest_to_host_ex(
        &self,
        pid: libc::pid_t,
        dirfd: libc::c_int,
        guest_path: &[u8],
        follow_last_symlink: bool,
    ) -> Result<(Vec<u8>, bool), i32> {
        let mut out = Vec::new();
        let ro = self.guest_to_host_into(pid, dirfd, guest_path, follow_last_symlink, &mut out)?;
        Ok((out, ro))
    }

    /// Translates a guest path into `out`, returning `is_readonly_bind` while
    /// reusing internal scratch buffers to avoid per-syscall heap allocations.
    pub fn guest_to_host_into(
        &self,
        pid: libc::pid_t,
        dirfd: libc::c_int,
        guest_path: &[u8],
        follow_last_symlink: bool,
        out: &mut Vec<u8>,
    ) -> Result<bool, i32> {
        self.guest_to_host_with_resolved_into(
            pid,
            dirfd,
            guest_path,
            follow_last_symlink,
            out,
            None,
        )
    }

    /// Like `guest_to_host_into`, also writing the normalized resolved guest path
    /// into `resolved_guest_out` when provided so callers avoid reverse-translating.
    pub fn guest_to_host_with_resolved_into(
        &self,
        pid: libc::pid_t,
        dirfd: libc::c_int,
        guest_path: &[u8],
        follow_last_symlink: bool,
        out: &mut Vec<u8>,
        resolved_guest_out: Option<&mut Vec<u8>>,
    ) -> Result<bool, i32> {
        self.guest_to_host_fast_into(
            pid,
            dirfd,
            guest_path,
            follow_last_symlink,
            out,
            resolved_guest_out,
        )
        .map(|m| m.readonly)
    }

    /// Resolves `guest_path` into `out` (and optionally `resolved_guest_out`), returning
    /// rewrite metadata indicating whether the tracee's original path argument can be kept
    /// unmodified (for clean single-component relative paths inside a cached bind-free dir)
    /// and whether the resolved target lies inside `rootfs` rather than a bind mount.
    pub fn guest_to_host_fast_into(
        &self,
        pid: libc::pid_t,
        dirfd: libc::c_int,
        guest_path: &[u8],
        follow_last_symlink: bool,
        out: &mut Vec<u8>,
        resolved_guest_out: Option<&mut Vec<u8>>,
    ) -> Result<PathRewriteMeta, i32> {
        if guest_path.is_empty() {
            return Err(-libc::ENOENT);
        }

        let mut cache = self.symlink_cache.borrow_mut();
        cache.maybe_expire();

        // Fast path for clean absolute paths whose parent directory is known symlink-free and
        // bind-free (dir_cache entries are cleared on bind changes and only inserted when free
        // of binds and child binds). On leaf cache miss when following symlinks, probe just the
        // leaf once instead of re-walking from "/".
        if is_clean_abs_guest_path(guest_path) {
            if let Some(sl) = guest_path.iter().rposition(|&b| b == b'/') {
                if sl > 0 {
                    let parent = &guest_path[..sl];
                    if cache.contains_dir(parent) {
                        if self.rootfs.len() + guest_path.len() >= PATH_MAX {
                            return Err(-libc::ENAMETOOLONG);
                        }
                        let leaf_safe = if !follow_last_symlink {
                            true
                        } else {
                            match cache.get_no_expire(guest_path) {
                                Some(None) => true,
                                Some(Some(_)) => false,
                                None => {
                                    out.clear();
                                    out.extend_from_slice(&self.rootfs);
                                    out.extend_from_slice(guest_path);
                                    out.push(0);
                                    match readlink_host_cstr(out) {
                                        ReadlinkRes::NotLink => {
                                            out.pop();
                                            cache.insert(guest_path, None);
                                            if let Some(rg_out) = resolved_guest_out {
                                                rg_out.clear();
                                                rg_out.extend_from_slice(guest_path);
                                            }
                                            return Ok(PathRewriteMeta {
                                                readonly: false,
                                                can_keep_unmodified: false,
                                                in_rootfs: true,
                                            });
                                        }
                                        ReadlinkRes::Missing => {
                                            out.pop();
                                            if let Some(rg_out) = resolved_guest_out {
                                                rg_out.clear();
                                                rg_out.extend_from_slice(guest_path);
                                            }
                                            return Ok(PathRewriteMeta {
                                                readonly: false,
                                                can_keep_unmodified: false,
                                                in_rootfs: true,
                                            });
                                        }
                                        ReadlinkRes::Link(target) => {
                                            cache.insert(guest_path, Some(target));
                                            false
                                        }
                                    }
                                }
                            }
                        };
                        if leaf_safe {
                            out.clear();
                            out.extend_from_slice(&self.rootfs);
                            out.extend_from_slice(guest_path);
                            if let Some(rg_out) = resolved_guest_out {
                                rg_out.clear();
                                rg_out.extend_from_slice(guest_path);
                            }
                            return Ok(PathRewriteMeta {
                                readonly: false,
                                can_keep_unmodified: false,
                                in_rootfs: true,
                            });
                        }
                    }
                }
            }
        }

        let mut sc = self.scratch.borrow_mut();
        let PathScratch {
            pending,
            next_pending,
            resolved_guest,
            candidate_host,
            base_host,
            base_guest,
        } = &mut *sc;

        // Fast path for clean single-component relative paths (e.g. statx(dirfd, "foo", ...)):
        // when the base directory is already inside rootfs and cached symlink-/bind-free, the
        // tracee's original relative argument can be kept untouched (skipping mem_write_cstr,
        // regs_set, and the syscall-exit stop when no fixup is needed).
        if is_clean_single_rel_component(guest_path) {
            let base_ok = if dirfd == libc::AT_FDCWD {
                self.get_or_read_proc_cwd_into(pid, base_host).is_ok()
            } else {
                read_proc_fd_into(pid, dirfd, base_host).is_ok()
            };
            if base_ok {
                self.host_to_guest_into(base_host, base_guest);
                let inside_rootfs = base_guest.as_slice() != b"/"
                    && cache.contains_dir(base_guest)
                    && base_host.len() == self.rootfs.len() + base_guest.len()
                    && base_host.starts_with(&self.rootfs)
                    && &base_host[self.rootfs.len()..] == base_guest.as_slice();
                if inside_rootfs {
                    if base_host.len() + 1 + guest_path.len() >= PATH_MAX {
                        return Err(-libc::ENAMETOOLONG);
                    }
                    resolved_guest.clear();
                    resolved_guest.extend_from_slice(base_guest);
                    resolved_guest.push(b'/');
                    resolved_guest.extend_from_slice(guest_path);
                    let leaf_safe = if !follow_last_symlink {
                        true
                    } else {
                        match cache.get_no_expire(resolved_guest) {
                            Some(None) => true,
                            Some(Some(_)) => false,
                            None => {
                                candidate_host.clear();
                                candidate_host.extend_from_slice(base_host);
                                candidate_host.push(b'/');
                                candidate_host.extend_from_slice(guest_path);
                                candidate_host.push(0);
                                match readlink_host_cstr(candidate_host) {
                                    ReadlinkRes::NotLink => {
                                        cache.insert(resolved_guest, None);
                                        true
                                    }
                                    ReadlinkRes::Missing => true,
                                    ReadlinkRes::Link(target) => {
                                        cache.insert(resolved_guest, Some(target));
                                        false
                                    }
                                }
                            }
                        }
                    };
                    if leaf_safe {
                        out.clear();
                        out.extend_from_slice(base_host);
                        out.push(b'/');
                        out.extend_from_slice(guest_path);
                        if let Some(rg_out) = resolved_guest_out {
                            rg_out.clear();
                            rg_out.extend_from_slice(resolved_guest);
                        }
                        return Ok(PathRewriteMeta {
                            readonly: false,
                            can_keep_unmodified: true,
                            in_rootfs: true,
                        });
                    }
                }
            }
        }

        pending.clear();
        if guest_path[0] == b'/' {
            pending.extend_from_slice(guest_path);
        } else {
            if dirfd == libc::AT_FDCWD {
                self.get_or_read_proc_cwd_into(pid, base_host)?;
            } else {
                read_proc_fd_into(pid, dirfd, base_host)?;
            }
            self.host_to_guest_into(base_host, base_guest);
            if base_guest.len() + 1 + guest_path.len() >= PATH_MAX {
                return Err(-libc::ENAMETOOLONG);
            }
            pending.extend_from_slice(base_guest);
            pending.push(b'/');
            pending.extend_from_slice(guest_path);
        }

        // Walk components resolving guest symlinks inside rootfs, reusing buffers.
        resolved_guest.clear();
        resolved_guest.push(b'/');
        let mut sym_depth = 0usize;
        let mut pos = 0usize;
        let mut ancestor_missing = false;
        let mut dir_cacheable = true;

        while pos < pending.len() {
            while pos < pending.len() && pending[pos] == b'/' {
                pos += 1;
            }
            if pos >= pending.len() {
                break;
            }
            let start = pos;
            while pos < pending.len() && pending[pos] != b'/' {
                pos += 1;
            }
            let comp = &pending[start..pos];

            let mut look = pos;
            while look < pending.len() && pending[look] == b'/' {
                look += 1;
            }
            let is_last = look >= pending.len();

            if comp == b"." {
                continue;
            }
            if comp == b".." {
                dir_cacheable = false;
                if resolved_guest.as_slice() != b"/" {
                    if let Some(sl) = resolved_guest.iter().rposition(|&b| b == b'/') {
                        if sl == 0 {
                            resolved_guest.truncate(1);
                        } else {
                            resolved_guest.truncate(sl);
                        }
                    }
                }
                ancestor_missing = false;
                continue;
            }

            if comp.len() > NAME_MAX {
                return Err(-libc::ENAMETOOLONG);
            }

            let prev_len = resolved_guest.len();
            if prev_len == 1 {
                resolved_guest.extend_from_slice(comp);
            } else {
                if prev_len + 1 + comp.len() >= PATH_MAX {
                    return Err(-libc::ENAMETOOLONG);
                }
                resolved_guest.push(b'/');
                resolved_guest.extend_from_slice(comp);
            }

            // Do not rewrite symlinks inside bind mounts (/proc, /dev, /sys).
            if let Some(readonly) = self.is_bind_match(resolved_guest) {
                dir_cacheable = false;
                if is_last {
                    let (is_bind, _) = self.map_abs_guest_to_host_into(resolved_guest, out)?;
                    if let Some(rg_out) = resolved_guest_out {
                        rg_out.clear();
                        rg_out.extend_from_slice(resolved_guest);
                    }
                    return Ok(PathRewriteMeta {
                        readonly,
                        can_keep_unmodified: false,
                        in_rootfs: !is_bind,
                    });
                }
                ancestor_missing = false;
                continue;
            }

            if (!is_last || follow_last_symlink) && !ancestor_missing {
                let link_hit = match cache.get_no_expire(resolved_guest) {
                    Some(Some(target)) => {
                        dir_cacheable = false;
                        next_pending.clear();
                        let rem = &pending[pos..];
                        if target.len() + rem.len() >= PATH_MAX {
                            return Err(-libc::ENAMETOOLONG);
                        }
                        if target.first() == Some(&b'/') {
                            resolved_guest.clear();
                            resolved_guest.push(b'/');
                        } else {
                            resolved_guest.truncate(prev_len);
                        }
                        next_pending.extend_from_slice(target);
                        next_pending.extend_from_slice(rem);
                        Some(true)
                    }
                    Some(None) => Some(false),
                    None => None,
                };

                let followed = match link_hit {
                    Some(v) => v,
                    None => {
                        if self.rootfs.len() + resolved_guest.len() >= PATH_MAX {
                            return Err(-libc::ENAMETOOLONG);
                        }
                        candidate_host.clear();
                        candidate_host.extend_from_slice(&self.rootfs);
                        candidate_host.extend_from_slice(resolved_guest);
                        candidate_host.push(0);
                        let res = readlink_host_cstr(candidate_host);
                        match res {
                            ReadlinkRes::Link(target) => {
                                dir_cacheable = false;
                                let rem = &pending[pos..];
                                if target.len() + rem.len() >= PATH_MAX {
                                    return Err(-libc::ENAMETOOLONG);
                                }
                                next_pending.clear();
                                next_pending.extend_from_slice(&target);
                                next_pending.extend_from_slice(rem);
                                cache.insert(resolved_guest, Some(target));
                                if next_pending.first() == Some(&b'/') {
                                    resolved_guest.clear();
                                    resolved_guest.push(b'/');
                                } else {
                                    resolved_guest.truncate(prev_len);
                                }
                                true
                            }
                            ReadlinkRes::NotLink => {
                                cache.insert(resolved_guest, None);
                                false
                            }
                            ReadlinkRes::Missing => {
                                if !is_last {
                                    dir_cacheable = false;
                                }
                                if !self.has_bind_under(resolved_guest) {
                                    ancestor_missing = true;
                                }
                                false
                            }
                        }
                    }
                };
                if followed {
                    sym_depth += 1;
                    if sym_depth > MAX_SYMLINK_DEPTH {
                        return Err(-libc::ELOOP);
                    }
                    std::mem::swap(pending, next_pending);
                    pos = 0;
                    ancestor_missing = false;
                    continue;
                }
            }
        }

        if dir_cacheable {
            if let Some(sl) = resolved_guest.iter().rposition(|&b| b == b'/') {
                if sl > 0 {
                    let parent = &resolved_guest[..sl];
                    if self.is_bind_match(parent).is_none() && !self.has_bind_under(parent) {
                        cache.insert_dir(parent);
                    }
                }
            }
        }

        let (is_bind, readonly) = self.map_abs_guest_to_host_into(resolved_guest, out)?;
        if let Some(rg_out) = resolved_guest_out {
            rg_out.clear();
            rg_out.extend_from_slice(resolved_guest);
        }
        Ok(PathRewriteMeta {
            readonly,
            can_keep_unmodified: false,
            in_rootfs: !is_bind,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_replace_remove_bind_and_readonly() {
        let mut ctx = PathCtx::new(b"/tmp").expect("PathCtx::new(/tmp)");
        let pid = unsafe { libc::getpid() };

        assert_eq!(ctx.add_bind(b"/var/tmp", b"/mnt/shared"), Ok(()));
        assert_eq!(
            ctx.guest_to_host_ex(pid, libc::AT_FDCWD, b"/mnt/shared/a.txt", false),
            Ok((b"/var/tmp/a.txt".to_vec(), false))
        );
        assert_eq!(ctx.host_to_guest(b"/var/tmp/a.txt"), b"/mnt/shared/a.txt");

        // Replacing an existing guest mount updates host path and readonly flag in place.
        assert_eq!(
            ctx.add_bind_with_flags(b"/etc", b"/mnt/shared/", true),
            Ok(())
        );
        assert_eq!(
            ctx.guest_to_host_ex(pid, libc::AT_FDCWD, b"/mnt/shared/hosts", false),
            Ok((b"/etc/hosts".to_vec(), true))
        );

        // Removing root is rejected.
        assert_eq!(ctx.remove_bind(b"/"), Err(-libc::EINVAL));

        // Removing the bind restores rootfs translation.
        assert_eq!(ctx.remove_bind(b"/mnt/shared"), Ok(()));
        assert_eq!(ctx.remove_bind(b"/mnt/shared"), Err(-libc::ENOENT));
        let (mapped, ro) = ctx
            .guest_to_host_ex(pid, libc::AT_FDCWD, b"/mnt/shared/hosts", false)
            .expect("fallback translation");
        assert!(!ro);
        assert!(mapped.ends_with(b"/mnt/shared/hosts"));
    }

    #[test]
    fn add_bind_enforces_max_binds() {
        let mut ctx = PathCtx::new(b"/tmp").expect("PathCtx::new(/tmp)");
        for i in 0..MAX_BINDS {
            let g = format!("/mnt/b{i}");
            let h = format!("/tmp/h{i}");
            assert_eq!(ctx.add_bind(h.as_bytes(), g.as_bytes()), Ok(()));
        }
        assert_eq!(
            ctx.add_bind(b"/tmp/overflow", b"/mnt/overflow"),
            Err(-libc::ENOSPC)
        );
    }

    #[test]
    fn normalize_and_dir_prefix_boundaries() {
        assert_eq!(path_normalize(b""), Ok(b"/".to_vec()));
        assert_eq!(path_normalize(b"/"), Ok(b"/".to_vec()));
        assert_eq!(path_normalize(b"///a//./b/../c///"), Ok(b"/a/c".to_vec()));
        assert_eq!(path_normalize(b"/../../../a"), Ok(b"/a".to_vec()));

        let too_many_segs = "/a".repeat(257);
        assert_eq!(
            path_normalize(too_many_segs.as_bytes()),
            Err(-libc::ENAMETOOLONG)
        );

        let too_long = format!("/{}", "x".repeat(PATH_MAX));
        assert_eq!(
            path_normalize(too_long.as_bytes()),
            Err(-libc::ENAMETOOLONG)
        );

        assert!(starts_with_dir(b"/mnt", b"/mnt"));
        assert!(starts_with_dir(b"/mnt/file", b"/mnt"));
        assert!(!starts_with_dir(b"/mnt2/file", b"/mnt"));
        assert!(starts_with_dir(b"/anything", b"/"));
        assert!(!starts_with_dir(b"relative", b"/"));
    }

    #[test]
    fn default_binds_nested_prefix_and_host_to_guest() {
        let mut ctx = PathCtx::new(b"/tmp").expect("PathCtx::new(/tmp)");
        ctx.add_default_binds();
        let pid = unsafe { libc::getpid() };
        assert_eq!(
            ctx.guest_to_host_ex(pid, libc::AT_FDCWD, b"/proc/self", false),
            Ok((b"/proc/self".to_vec(), false))
        );
        assert_eq!(
            ctx.guest_to_host_ex(pid, libc::AT_FDCWD, b"/dev/null", false),
            Ok((b"/dev/null".to_vec(), false))
        );
        assert_eq!(
            ctx.guest_to_host_ex(pid, libc::AT_FDCWD, b"/dev/shm/foo", false),
            Ok((b"/tmp/dev/shm/foo".to_vec(), false))
        );
        assert_eq!(
            ctx.guest_to_host_ex(pid, libc::AT_FDCWD, b"/sys/kernel", false),
            Ok((b"/sys/kernel".to_vec(), false))
        );

        // Nested bind should match longest guest prefix.
        assert_eq!(ctx.add_bind(b"/var", b"/mnt/a"), Ok(()));
        assert_eq!(ctx.add_bind_with_flags(b"/etc", b"/mnt/a/b", true), Ok(()));
        assert_eq!(
            ctx.guest_to_host_ex(pid, libc::AT_FDCWD, b"/mnt/a/b/hosts", false),
            Ok((b"/etc/hosts".to_vec(), true))
        );
        assert_eq!(
            ctx.guest_to_host_ex(pid, libc::AT_FDCWD, b"/mnt/a/log", false),
            Ok((b"/var/log".to_vec(), false))
        );
        // Unmapped host path stays unchanged.
        assert_eq!(
            ctx.host_to_guest(b"/nonexistent_host_dir/x"),
            b"/nonexistent_host_dir/x"
        );
    }

    #[test]
    fn symlink_confinement_cycles_and_nametoolong() {
        let uniq = format!(
            "caracal-pt-{}-{}",
            unsafe { libc::getpid() },
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(uniq);
        std::fs::create_dir_all(root.join("dir")).unwrap();
        std::fs::write(root.join("dir/target.txt"), b"ok").unwrap();
        std::os::unix::fs::symlink("/dir/target.txt", root.join("abs_link")).unwrap();
        std::os::unix::fs::symlink("../dir/target.txt", root.join("dir/rel_link")).unwrap();
        std::os::unix::fs::symlink("cyc_b", root.join("cyc_a")).unwrap();
        std::os::unix::fs::symlink("cyc_a", root.join("cyc_b")).unwrap();

        let ctx = PathCtx::new(root.to_str().unwrap().as_bytes()).unwrap();
        let pid = unsafe { libc::getpid() };
        let expected_target = root
            .canonicalize()
            .unwrap()
            .join("dir/target.txt")
            .into_os_string()
            .into_string()
            .unwrap()
            .into_bytes();

        // Absolute symlink inside rootfs stays confined to rootfs (not host /dir/target.txt).
        assert_eq!(
            ctx.guest_to_host_ex(pid, libc::AT_FDCWD, b"/abs_link", true),
            Ok((expected_target.clone(), false))
        );
        let no_follow = ctx
            .guest_to_host_ex(pid, libc::AT_FDCWD, b"/abs_link", false)
            .unwrap()
            .0;
        assert!(no_follow.ends_with(b"/abs_link"));

        // Relative symlink inside rootfs resolves within rootfs.
        assert_eq!(
            ctx.guest_to_host_ex(pid, libc::AT_FDCWD, b"/dir/rel_link", true),
            Ok((expected_target, false))
        );

        // Symlink cycle returns -ELOOP.
        assert_eq!(
            ctx.guest_to_host_ex(pid, libc::AT_FDCWD, b"/cyc_a", true),
            Err(-libc::ELOOP)
        );

        // Component longer than NAME_MAX returns -ENAMETOOLONG.
        let long_name = format!("/{}", "n".repeat(NAME_MAX + 1));
        assert_eq!(
            ctx.guest_to_host_ex(pid, libc::AT_FDCWD, long_name.as_bytes(), false),
            Err(-libc::ENAMETOOLONG)
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn bind_canonicalizes_symlinked_host_and_resolves_relative_cwd() {
        let uniq = format!(
            "caracal-bind-sym-{}-{}",
            unsafe { libc::getpid() },
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(uniq);
        let real_base = root.join("real_base");
        let alias_base = root.join("alias_base");
        let real_rootfs = real_base.join("rootfs");
        let real_xdg_sub = real_base.join("xdg/sub");
        std::fs::create_dir_all(&real_rootfs).unwrap();
        std::fs::create_dir_all(&real_xdg_sub).unwrap();
        std::os::unix::fs::symlink(&real_base, &alias_base).unwrap();

        let alias_rootfs = alias_base.join("rootfs");
        let alias_xdg = alias_base.join("xdg");
        let alias_future = alias_base.join("future/dir");

        let real_base_canon = real_base.canonicalize().unwrap();
        let real_xdg_sub_canon = real_base_canon.join("xdg/sub");
        let real_xdg_sub_bytes = real_xdg_sub_canon.to_str().unwrap().as_bytes().to_vec();
        let real_xdg_lock_bytes = real_xdg_sub_canon
            .join("lock")
            .to_str()
            .unwrap()
            .as_bytes()
            .to_vec();
        let real_future_bytes = real_base_canon
            .join("future/dir")
            .to_str()
            .unwrap()
            .as_bytes()
            .to_vec();

        let mut ctx = PathCtx::new(alias_rootfs.to_str().unwrap().as_bytes()).unwrap();
        assert_eq!(
            ctx.add_bind(alias_xdg.to_str().unwrap().as_bytes(), b"/run/user/1000"),
            Ok(())
        );
        assert_eq!(
            ctx.add_bind(alias_future.to_str().unwrap().as_bytes(), b"/mnt/future"),
            Ok(())
        );

        let pid = unsafe { libc::getpid() };
        // Reverse translation matches the canonical path returned by /proc/<pid>/{cwd,fd/*}.
        assert_eq!(
            ctx.host_to_guest(&real_xdg_sub_bytes),
            b"/run/user/1000/sub"
        );
        assert_eq!(
            ctx.guest_to_host_ex(pid, libc::AT_FDCWD, b"/run/user/1000/sub", false),
            Ok((real_xdg_sub_bytes.clone(), false))
        );

        // Relative lookups through a dirfd opened on the canonical path stay inside the bind.
        let c_sub = CString::new(real_xdg_sub_bytes.clone()).unwrap();
        let dirfd = unsafe {
            libc::open(
                c_sub.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        };
        assert!(dirfd >= 0);
        assert_eq!(
            ctx.guest_to_host_ex(pid, dirfd, b".", false),
            Ok((real_xdg_sub_bytes, false))
        );
        assert_eq!(
            ctx.guest_to_host_ex(pid, dirfd, b"lock", false),
            Ok((real_xdg_lock_bytes, false))
        );
        unsafe {
            libc::close(dirfd);
        }

        // Non-existent leaf bind canonicalizes its deepest existing ancestor.
        assert_eq!(
            ctx.guest_to_host_ex(pid, libc::AT_FDCWD, b"/mnt/future", false),
            Ok((real_future_bytes, false))
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn symlink_cache_invalidation_missing_paths_and_override_bind() {
        let uniq = format!(
            "caracal-cache-{}-{}",
            unsafe { libc::getpid() },
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(uniq);
        std::fs::create_dir_all(root.join("dir")).unwrap();
        std::fs::write(root.join("dir/a.txt"), b"a").unwrap();
        std::fs::write(root.join("dir/b.txt"), b"b").unwrap();
        std::os::unix::fs::symlink("/dir/a.txt", root.join("link")).unwrap();

        let mut ctx = PathCtx::new(root.to_str().unwrap().as_bytes()).unwrap();
        let pid = unsafe { libc::getpid() };
        let canon = root.canonicalize().unwrap();
        let a_path = canon
            .join("dir/a.txt")
            .to_str()
            .unwrap()
            .as_bytes()
            .to_vec();
        let b_path = canon
            .join("dir/b.txt")
            .to_str()
            .unwrap()
            .as_bytes()
            .to_vec();

        // Populate cache and confirm hit returns target a.
        assert_eq!(
            ctx.guest_to_host_ex(pid, libc::AT_FDCWD, b"/link", true),
            Ok((a_path.clone(), false))
        );
        // Replace symlink on disk; before invalidation cache still returns target a.
        std::fs::remove_file(root.join("link")).unwrap();
        std::os::unix::fs::symlink("/dir/b.txt", root.join("link")).unwrap();
        assert_eq!(
            ctx.guest_to_host_ex(pid, libc::AT_FDCWD, b"/link", true),
            Ok((a_path, false))
        );
        // After invalidation, lookup sees target b.
        ctx.invalidate_symlink_cache();
        assert_eq!(
            ctx.guest_to_host_ex(pid, libc::AT_FDCWD, b"/link", true),
            Ok((b_path.clone(), false))
        );

        // Missing components must not poison newly created symlinks.
        let _ = ctx.guest_to_host_ex(pid, libc::AT_FDCWD, b"/newdir/later_link", true);
        std::fs::create_dir_all(root.join("newdir")).unwrap();
        std::os::unix::fs::symlink("/dir/b.txt", root.join("newdir/later_link")).unwrap();
        assert_eq!(
            ctx.guest_to_host_ex(pid, libc::AT_FDCWD, b"/newdir/later_link", true),
            Ok((b_path, false))
        );

        // Override bind detects synthetic overrides while ignoring identity binds like /proc:/proc.
        ctx.add_default_binds();
        assert!(!ctx.has_override_bind(b"/proc/sys/fs/inotify/max_user_watches"));
        let synth = root.join("dir/a.txt");
        ctx.add_bind(
            synth.to_str().unwrap().as_bytes(),
            b"/proc/sys/fs/inotify/max_user_watches",
        )
        .unwrap();
        assert!(ctx.has_override_bind(b"/proc/sys/fs/inotify/max_user_watches"));
        assert!(!ctx.has_override_bind(b"/proc/bus/pci/devices"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn cwd_cache_hit_invalidate_and_remove() {
        let ctx = PathCtx::new(b"/tmp").expect("PathCtx::new(/tmp)");
        let pid = unsafe { libc::getpid() };
        let initial = ctx.get_or_read_proc_cwd(pid).expect("read cwd");
        assert!(!initial.is_empty());

        // Overwrite cached entry to verify subsequent lookup hits cache without reading /proc.
        let sentinel = b"/caracal-cached-cwd-sentinel".to_vec();
        ctx.cwd_cache.borrow_mut().insert(pid, sentinel.clone());
        assert_eq!(ctx.get_or_read_proc_cwd(pid), Ok(sentinel.clone()));

        // remove_pid_cwd evicts only that pid.
        ctx.remove_pid_cwd(pid + 1);
        assert_eq!(ctx.get_or_read_proc_cwd(pid), Ok(sentinel.clone()));
        ctx.remove_pid_cwd(pid);
        assert_eq!(ctx.get_or_read_proc_cwd(pid), Ok(initial.clone()));

        // invalidate_all_cwds clears cached entries globally.
        ctx.cwd_cache.borrow_mut().insert(pid, sentinel);
        ctx.invalidate_all_cwds();
        assert_eq!(ctx.get_or_read_proc_cwd(pid), Ok(initial));
    }

    #[test]
    fn host_to_guest_into_and_resolved_guest_output() {
        let mut ctx = PathCtx::new(b"/tmp").expect("PathCtx::new(/tmp)");
        let pid = unsafe { libc::getpid() };
        ctx.add_default_binds();

        let mut g = Vec::new();
        ctx.host_to_guest_into(b"/tmp/usr/bin/env", &mut g);
        assert_eq!(g, b"/usr/bin/env");
        ctx.host_to_guest_into(b"/proc/self/stat", &mut g);
        assert_eq!(g, b"/proc/self/stat");

        let mut host = Vec::new();
        let mut resolved = Vec::new();
        let ro = ctx
            .guest_to_host_with_resolved_into(
                pid,
                libc::AT_FDCWD,
                b"/usr//./bin/foo",
                false,
                &mut host,
                Some(&mut resolved),
            )
            .expect("translate");
        assert!(!ro);
        assert_eq!(resolved, b"/usr/bin/foo");
        assert!(host.ends_with(b"/usr/bin/foo"));

        let ro_proc = ctx
            .guest_to_host_with_resolved_into(
                pid,
                libc::AT_FDCWD,
                b"/proc/self/status",
                false,
                &mut host,
                Some(&mut resolved),
            )
            .expect("translate proc");
        assert!(!ro_proc);
        assert_eq!(resolved, b"/proc/self/status");
        assert_eq!(host, b"/proc/self/status");
    }

    #[test]
    fn dir_cache_fast_path_bind_safety_and_invalidation() {
        let uniq = format!(
            "caracal-dircache-{}-{}",
            unsafe { libc::getpid() },
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(uniq);
        std::fs::create_dir_all(root.join("usr/bin")).unwrap();
        std::fs::create_dir_all(root.join("etc")).unwrap();
        std::fs::write(root.join("usr/bin/tool"), b"ok").unwrap();
        std::fs::write(root.join("etc/hosts"), b"127.0.0.1 localhost").unwrap();
        std::fs::write(root.join("etc/resolv.conf"), b"nameserver 1.1.1.1").unwrap();
        let host_resolv = root.join("host_resolv.conf");
        std::fs::write(&host_resolv, b"nameserver 8.8.8.8").unwrap();

        let mut ctx = PathCtx::new(root.to_str().unwrap().as_bytes()).unwrap();
        let pid = unsafe { libc::getpid() };
        let canon = root.canonicalize().unwrap();
        let expected_tool = canon
            .join("usr/bin/tool")
            .to_str()
            .unwrap()
            .as_bytes()
            .to_vec();

        assert!(is_clean_abs_guest_path(b"/usr/bin/tool"));
        assert!(!is_clean_abs_guest_path(b"/"));
        assert!(!is_clean_abs_guest_path(b"usr/bin/tool"));
        assert!(!is_clean_abs_guest_path(b"/usr//bin/tool"));
        assert!(!is_clean_abs_guest_path(b"/usr/./bin/tool"));
        assert!(!is_clean_abs_guest_path(b"/usr/../bin/tool"));
        assert!(!is_clean_abs_guest_path(b"/usr/bin/"));

        // First lookup populates dir_cache for /usr/bin and leaf entry for /usr/bin/tool.
        let mut host = Vec::new();
        let mut resolved = Vec::new();
        assert_eq!(
            ctx.guest_to_host_with_resolved_into(
                pid,
                libc::AT_FDCWD,
                b"/usr/bin/tool",
                true,
                &mut host,
                Some(&mut resolved),
            ),
            Ok(false)
        );
        assert_eq!(host, expected_tool);
        assert_eq!(resolved, b"/usr/bin/tool");
        assert!(ctx.symlink_cache.borrow().contains_dir(b"/usr/bin"));

        // Second lookup hits the dir_cache fast path for both follow=false and follow=true.
        assert_eq!(
            ctx.guest_to_host_with_resolved_into(
                pid,
                libc::AT_FDCWD,
                b"/usr/bin/missing",
                false,
                &mut host,
                Some(&mut resolved),
            ),
            Ok(false)
        );
        assert_eq!(resolved, b"/usr/bin/missing");
        assert_eq!(
            ctx.guest_to_host_with_resolved_into(
                pid,
                libc::AT_FDCWD,
                b"/usr/bin/tool",
                true,
                &mut host,
                Some(&mut resolved),
            ),
            Ok(false)
        );
        assert_eq!(host, expected_tool);

        // Bind under /etc must prevent /etc from entering dir_cache and keep /etc/resolv.conf mapped.
        ctx.add_bind(
            host_resolv.to_str().unwrap().as_bytes(),
            b"/etc/resolv.conf",
        )
        .unwrap();
        assert_eq!(
            ctx.guest_to_host_ex(pid, libc::AT_FDCWD, b"/etc/hosts", true),
            Ok((
                canon
                    .join("etc/hosts")
                    .to_str()
                    .unwrap()
                    .as_bytes()
                    .to_vec(),
                false
            ))
        );
        assert!(!ctx.symlink_cache.borrow().contains_dir(b"/etc"));
        assert_eq!(
            ctx.guest_to_host_ex(pid, libc::AT_FDCWD, b"/etc/resolv.conf", true),
            Ok((
                canon
                    .join("host_resolv.conf")
                    .to_str()
                    .unwrap()
                    .as_bytes()
                    .to_vec(),
                false
            ))
        );

        // invalidate_symlink_cache clears dir_cache too.
        ctx.guest_to_host_ex(pid, libc::AT_FDCWD, b"/usr/bin/tool", true)
            .unwrap();
        assert!(ctx.symlink_cache.borrow().contains_dir(b"/usr/bin"));
        ctx.invalidate_symlink_cache();
        assert!(!ctx.symlink_cache.borrow().contains_dir(b"/usr/bin"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn clean_single_rel_component_fast_path_respects_symlinks_and_dirfd() {
        let uniq = format!(
            "caracal-relfast-{}-{}",
            unsafe { libc::getpid() },
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let root = std::env::temp_dir().join(uniq);
        let bin_dir = root.join("usr/bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        std::fs::write(bin_dir.join("real"), b"ok").unwrap();
        std::os::unix::fs::symlink("/usr/bin/real", bin_dir.join("link")).unwrap();

        let ctx = PathCtx::new(root.to_str().unwrap().as_bytes()).unwrap();
        let pid = unsafe { libc::getpid() };
        let canon = root.canonicalize().unwrap();
        let expected_real = canon
            .join("usr/bin/real")
            .to_str()
            .unwrap()
            .as_bytes()
            .to_vec();

        // Warm dir_cache for /usr/bin.
        ctx.guest_to_host_ex(pid, libc::AT_FDCWD, b"/usr/bin/real", true)
            .unwrap();
        assert!(ctx.symlink_cache.borrow().contains_dir(b"/usr/bin"));

        let c_bin = CString::new(bin_dir.to_str().unwrap()).unwrap();
        let dfd = unsafe { libc::open(c_bin.as_ptr(), libc::O_RDONLY | libc::O_DIRECTORY) };
        assert!(dfd >= 0);

        let mut host = Vec::new();
        let mut resolved = Vec::new();
        // Regular file with follow_last=true -> keep unmodified.
        let m = ctx
            .guest_to_host_fast_into(pid, dfd, b"real", true, &mut host, Some(&mut resolved))
            .unwrap();
        assert_eq!(
            m,
            PathRewriteMeta {
                readonly: false,
                can_keep_unmodified: true,
                in_rootfs: true,
            }
        );
        assert_eq!(host, expected_real);
        assert_eq!(resolved, b"/usr/bin/real");

        // Missing file with follow_last=true -> keep unmodified.
        let m_miss = ctx
            .guest_to_host_fast_into(pid, dfd, b"nope", true, &mut host, Some(&mut resolved))
            .unwrap();
        assert!(m_miss.can_keep_unmodified && m_miss.in_rootfs);
        assert_eq!(resolved, b"/usr/bin/nope");

        // Symlink with follow_last=false -> keep unmodified.
        let m_lstat = ctx
            .guest_to_host_fast_into(pid, dfd, b"link", false, &mut host, Some(&mut resolved))
            .unwrap();
        assert!(m_lstat.can_keep_unmodified && m_lstat.in_rootfs);
        assert_eq!(resolved, b"/usr/bin/link");

        // Symlink with follow_last=true -> must NOT keep unmodified, must resolve target.
        let m_follow = ctx
            .guest_to_host_fast_into(pid, dfd, b"link", true, &mut host, Some(&mut resolved))
            .unwrap();
        assert!(!m_follow.can_keep_unmodified);
        assert!(m_follow.in_rootfs);
        assert_eq!(host, expected_real);
        assert_eq!(resolved, b"/usr/bin/real");

        unsafe {
            libc::close(dfd);
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
