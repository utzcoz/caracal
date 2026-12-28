use std::sync::atomic::{AtomicI32, Ordering};

const LANDLOCK_CREATE_RULESET_VERSION: u32 = 1 << 0;
const LANDLOCK_RULE_PATH_BENEATH: u32 = 1;

const LANDLOCK_ACCESS_FS_EXECUTE: u64 = 1 << 0;
const LANDLOCK_ACCESS_FS_WRITE_FILE: u64 = 1 << 1;
const LANDLOCK_ACCESS_FS_READ_FILE: u64 = 1 << 2;
const LANDLOCK_ACCESS_FS_READ_DIR: u64 = 1 << 3;
const LANDLOCK_ACCESS_FS_REMOVE_DIR: u64 = 1 << 4;
const LANDLOCK_ACCESS_FS_REMOVE_FILE: u64 = 1 << 5;
const LANDLOCK_ACCESS_FS_MAKE_CHAR: u64 = 1 << 6;
const LANDLOCK_ACCESS_FS_MAKE_DIR: u64 = 1 << 7;
const LANDLOCK_ACCESS_FS_MAKE_REG: u64 = 1 << 8;
const LANDLOCK_ACCESS_FS_MAKE_SOCK: u64 = 1 << 9;
const LANDLOCK_ACCESS_FS_MAKE_FIFO: u64 = 1 << 10;
const LANDLOCK_ACCESS_FS_MAKE_BLOCK: u64 = 1 << 11;
const LANDLOCK_ACCESS_FS_MAKE_SYM: u64 = 1 << 12;
const LANDLOCK_ACCESS_FS_REFER: u64 = 1 << 13;
const LANDLOCK_ACCESS_FS_TRUNCATE: u64 = 1 << 14;
const LANDLOCK_ACCESS_FS_IOCTL_DEV: u64 = 1 << 15;

const LANDLOCK_ACCESS_NET_BIND_TCP: u64 = 1 << 0;
const LANDLOCK_ACCESS_NET_CONNECT_TCP: u64 = 1 << 1;

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64", test))]
const LANDLOCK_ACCESS_NET_TCP_ALL: u64 =
    LANDLOCK_ACCESS_NET_BIND_TCP | LANDLOCK_ACCESS_NET_CONNECT_TCP;

const LANDLOCK_ACCESS_FS_ABI_V1_ALL: u64 = LANDLOCK_ACCESS_FS_EXECUTE
    | LANDLOCK_ACCESS_FS_WRITE_FILE
    | LANDLOCK_ACCESS_FS_READ_FILE
    | LANDLOCK_ACCESS_FS_READ_DIR
    | LANDLOCK_ACCESS_FS_REMOVE_DIR
    | LANDLOCK_ACCESS_FS_REMOVE_FILE
    | LANDLOCK_ACCESS_FS_MAKE_CHAR
    | LANDLOCK_ACCESS_FS_MAKE_DIR
    | LANDLOCK_ACCESS_FS_MAKE_REG
    | LANDLOCK_ACCESS_FS_MAKE_SOCK
    | LANDLOCK_ACCESS_FS_MAKE_FIFO
    | LANDLOCK_ACCESS_FS_MAKE_BLOCK
    | LANDLOCK_ACCESS_FS_MAKE_SYM;

const LANDLOCK_ACCESS_FS_RO_EXEC: u64 =
    LANDLOCK_ACCESS_FS_EXECUTE | LANDLOCK_ACCESS_FS_READ_FILE | LANDLOCK_ACCESS_FS_READ_DIR;

const LANDLOCK_ACCESS_FS_DEV_RW: u64 = LANDLOCK_ACCESS_FS_READ_FILE
    | LANDLOCK_ACCESS_FS_WRITE_FILE
    | LANDLOCK_ACCESS_FS_READ_DIR
    | LANDLOCK_ACCESS_FS_TRUNCATE
    | LANDLOCK_ACCESS_FS_IOCTL_DEV;

const LANDLOCK_ACCESS_FS_FILE_ONLY: u64 = LANDLOCK_ACCESS_FS_EXECUTE
    | LANDLOCK_ACCESS_FS_WRITE_FILE
    | LANDLOCK_ACCESS_FS_READ_FILE
    | LANDLOCK_ACCESS_FS_TRUNCATE;

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
const SYS_LANDLOCK_CREATE_RULESET: libc::c_long = 444;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
const SYS_LANDLOCK_ADD_RULE: libc::c_long = 445;
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
const SYS_LANDLOCK_RESTRICT_SELF: libc::c_long = 446;

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
const PR_SET_NO_NEW_PRIVS: libc::c_int = 38;

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
#[repr(C)]
struct LandlockRulesetAttr {
    handled_access_fs: u64,
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
#[repr(C)]
struct LandlockRulesetAttrV4 {
    handled_access_fs: u64,
    handled_access_net: u64,
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
#[repr(C, packed)]
struct LandlockPathBeneathAttr {
    allowed_access: u64,
    parent_fd: libc::c_int,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LandlockProfile {
    #[default]
    None,
    User,
    Compositor,
    Admin,
}

impl LandlockProfile {
    pub fn parse(s: &str) -> Result<Self, ()> {
        match s {
            "none" => Ok(Self::None),
            "user" => Ok(Self::User),
            "compositor" => Ok(Self::Compositor),
            "admin" => Ok(Self::Admin),
            _ => Err(()),
        }
    }
}

static CACHED_LANDLOCK_ABI: AtomicI32 = AtomicI32::new(-1);

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn probe_landlock_abi_safe() -> i32 {
    #[cfg(target_os = "android")]
    {
        extern "C" {
            fn android_get_device_api_level() -> libc::c_int;
        }
        // Android 14 (API 34) app seccomp filters kill syscall 444 with SIGSYS.
        if unsafe { android_get_device_api_level() } < 35 {
            return 0;
        }
    }
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        return 0;
    }
    if pid == 0 {
        let abi = unsafe {
            libc::syscall(
                SYS_LANDLOCK_CREATE_RULESET,
                std::ptr::null::<libc::c_void>(),
                0usize,
                LANDLOCK_CREATE_RULESET_VERSION,
            )
        };
        let code = if abi > 0 {
            abi.min(125) as libc::c_int
        } else {
            0
        };
        unsafe { libc::_exit(code) };
    }
    let mut status: libc::c_int = 0;
    loop {
        let rc = unsafe { libc::waitpid(pid, &mut status, 0) };
        if rc < 0 {
            if std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                continue;
            }
            return 0;
        }
        return if rc == pid && libc::WIFEXITED(status) {
            libc::WEXITSTATUS(status)
        } else {
            0
        };
    }
}

pub fn landlock_abi() -> i32 {
    let cached = CACHED_LANDLOCK_ABI.load(Ordering::Relaxed);
    if cached >= 0 {
        return cached;
    }
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    let abi = probe_landlock_abi_safe();
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    let abi = 0;
    CACHED_LANDLOCK_ABI.store(abi, Ordering::Relaxed);
    abi
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64", test))]
fn handled_fs_for_abi(abi: i32) -> u64 {
    let mut mask = LANDLOCK_ACCESS_FS_ABI_V1_ALL;
    if abi >= 2 {
        mask |= LANDLOCK_ACCESS_FS_REFER;
    }
    if abi >= 3 {
        mask |= LANDLOCK_ACCESS_FS_TRUNCATE;
    }
    if abi >= 5 {
        mask |= LANDLOCK_ACCESS_FS_IOCTL_DEV;
    }
    mask
}

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64", test))]
fn handled_net_for_abi(abi: i32, allow_net: bool) -> u64 {
    if abi >= 4 && !allow_net {
        LANDLOCK_ACCESS_NET_TCP_ALL
    } else {
        0
    }
}

/// Zero-allocation helper safe to call after `fork()`.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn add_path_rule_cstr(ruleset_fd: libc::c_int, cpath: *const libc::c_char, allowed_access: u64) {
    let fd = unsafe { libc::open(cpath, libc::O_PATH | libc::O_CLOEXEC) };
    if fd < 0 {
        return;
    }
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    let access = if unsafe { libc::fstat(fd, &mut st) } == 0
        && (st.st_mode & libc::S_IFMT) != libc::S_IFDIR
    {
        allowed_access & LANDLOCK_ACCESS_FS_FILE_ONLY
    } else {
        allowed_access
    };
    if access != 0 {
        let attr = LandlockPathBeneathAttr {
            allowed_access: access,
            parent_fd: fd,
        };
        unsafe {
            let _ = libc::syscall(
                SYS_LANDLOCK_ADD_RULE,
                ruleset_fd,
                LANDLOCK_RULE_PATH_BENEATH,
                &attr as *const LandlockPathBeneathAttr,
                0u32,
            );
        }
    }
    unsafe {
        libc::close(fd);
    }
}

/// Zero-allocation helper safe to call after `fork()`.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn add_path_rule(ruleset_fd: libc::c_int, path: &[u8], allowed_access: u64) {
    let mut buf = [0u8; 4096];
    if path.is_empty() || path.len() >= buf.len() || path.contains(&0) {
        return;
    }
    buf[..path.len()].copy_from_slice(path);
    buf[path.len()] = 0;
    add_path_rule_cstr(ruleset_fd, buf.as_ptr().cast(), allowed_access);
}

/// Zero-allocation helper safe to call after `fork()`.
#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
fn add_rootfs_sub_rule(ruleset_fd: libc::c_int, rootfs: &[u8], sub: &[u8], allowed_access: u64) {
    let mut buf = [0u8; 4096];
    let trimmed = if rootfs.len() > 1 && rootfs.last() == Some(&b'/') {
        &rootfs[..rootfs.len() - 1]
    } else {
        rootfs
    };
    let base_len = if trimmed == b"/" { 0 } else { trimmed.len() };
    let total = base_len + sub.len();
    if total == 0 || total >= buf.len() || trimmed.contains(&0) || sub.contains(&0) {
        return;
    }
    if base_len > 0 {
        buf[..base_len].copy_from_slice(trimmed);
    }
    buf[base_len..total].copy_from_slice(sub);
    buf[total] = 0;
    add_path_rule_cstr(ruleset_fd, buf.as_ptr().cast(), allowed_access);
}

pub fn apply_profile(
    profile: LandlockProfile,
    rootfs: &[u8],
    loader_dir: &[u8],
    ro_binds: &[Vec<u8>],
    rw_binds: &[Vec<u8>],
    allow_net: bool,
) -> Result<(), i32> {
    if profile == LandlockProfile::None {
        return Ok(());
    }
    let abi = landlock_abi();
    if abi <= 0 {
        return Ok(());
    }

    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    {
        let handled = handled_fs_for_abi(abi);
        let handled_net = handled_net_for_abi(abi, allow_net);
        let ro_exec = LANDLOCK_ACCESS_FS_RO_EXEC & handled;
        let dev_rw = LANDLOCK_ACCESS_FS_DEV_RW & handled;
        let rw_all = handled;

        let ruleset_fd = if handled_net != 0 {
            let attr = LandlockRulesetAttrV4 {
                handled_access_fs: handled,
                handled_access_net: handled_net,
            };
            unsafe {
                libc::syscall(
                    SYS_LANDLOCK_CREATE_RULESET,
                    &attr as *const LandlockRulesetAttrV4,
                    std::mem::size_of::<LandlockRulesetAttrV4>(),
                    0u32,
                )
            }
        } else {
            let attr = LandlockRulesetAttr {
                handled_access_fs: handled,
            };
            unsafe {
                libc::syscall(
                    SYS_LANDLOCK_CREATE_RULESET,
                    &attr as *const LandlockRulesetAttr,
                    std::mem::size_of::<LandlockRulesetAttr>(),
                    0u32,
                )
            }
        };
        if ruleset_fd < 0 {
            return Err(-crate::mem_io::errno());
        }
        let ruleset_fd = ruleset_fd as libc::c_int;

        let sys_dirs: &[&[u8]] = &[
            b"/usr", b"/bin", b"/sbin", b"/lib", b"/lib64", b"/etc", b"/var", b"/opt",
        ];
        let host_pseudo: &[&[u8]] = &[b"/proc", b"/sys"];
        let host_dev: &[&[u8]] = &[b"/dev", b"/dev/pts"];

        match profile {
            LandlockProfile::None => unreachable!(),
            LandlockProfile::User => {
                for sub in sys_dirs {
                    add_rootfs_sub_rule(ruleset_fd, rootfs, sub, ro_exec);
                }
                add_path_rule(ruleset_fd, loader_dir, ro_exec);
                for p in host_pseudo {
                    add_path_rule(ruleset_fd, p, ro_exec);
                }
                for p in host_dev {
                    add_path_rule(ruleset_fd, p, dev_rw);
                }
                for sub in [
                    b"/home/caracal".as_slice(),
                    b"/tmp",
                    b"/var/tmp",
                    b"/dev/shm",
                    b"/.s",
                ] {
                    add_rootfs_sub_rule(ruleset_fd, rootfs, sub, rw_all);
                }
                for bind in ro_binds {
                    add_path_rule(ruleset_fd, bind, ro_exec);
                }
                for bind in rw_binds {
                    add_path_rule(ruleset_fd, bind, rw_all);
                }
            }
            LandlockProfile::Compositor => {
                for sub in sys_dirs {
                    add_rootfs_sub_rule(ruleset_fd, rootfs, sub, ro_exec);
                }
                add_path_rule(ruleset_fd, loader_dir, ro_exec);
                for p in host_pseudo {
                    add_path_rule(ruleset_fd, p, ro_exec);
                }
                for p in host_dev {
                    add_path_rule(ruleset_fd, p, dev_rw);
                }
                for sub in [b"/tmp".as_slice(), b"/dev/shm", b"/.s", b"/var/lib/xkb"] {
                    add_rootfs_sub_rule(ruleset_fd, rootfs, sub, rw_all);
                }
                for bind in ro_binds {
                    add_path_rule(ruleset_fd, bind, ro_exec);
                }
                for bind in rw_binds {
                    add_path_rule(ruleset_fd, bind, rw_all);
                }
            }
            LandlockProfile::Admin => {
                add_path_rule(ruleset_fd, loader_dir, ro_exec);
                for p in host_pseudo {
                    add_path_rule(ruleset_fd, p, ro_exec);
                }
                for p in host_dev {
                    add_path_rule(ruleset_fd, p, dev_rw);
                }
                add_path_rule(ruleset_fd, rootfs, rw_all);
                for bind in ro_binds {
                    add_path_rule(ruleset_fd, bind, ro_exec);
                }
                for bind in rw_binds {
                    add_path_rule(ruleset_fd, bind, rw_all);
                }
            }
        }

        if unsafe { libc::prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0 {
            let err = -crate::mem_io::errno();
            unsafe {
                libc::close(ruleset_fd);
            }
            return Err(err);
        }

        let rc = unsafe { libc::syscall(SYS_LANDLOCK_RESTRICT_SELF, ruleset_fd, 0u32) };
        let err = if rc < 0 {
            Some(-crate::mem_io::errno())
        } else {
            None
        };
        unsafe {
            libc::close(ruleset_fd);
        }
        if let Some(e) = err {
            return Err(e);
        }
        Ok(())
    }

    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        let _ = (rootfs, loader_dir, ro_binds, rw_binds, allow_net);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn landlock_abi_is_non_negative() {
        assert!(landlock_abi() >= 0);
    }

    #[test]
    fn landlock_profile_parse() {
        assert_eq!(LandlockProfile::parse("none"), Ok(LandlockProfile::None));
        assert_eq!(LandlockProfile::parse("user"), Ok(LandlockProfile::User));
        assert_eq!(
            LandlockProfile::parse("compositor"),
            Ok(LandlockProfile::Compositor)
        );
        assert_eq!(LandlockProfile::parse("admin"), Ok(LandlockProfile::Admin));
        assert_eq!(LandlockProfile::parse("unknown"), Err(()));
        assert_eq!(LandlockProfile::parse(""), Err(()));
        assert_eq!(LandlockProfile::parse("User"), Err(()));
    }

    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    #[test]
    fn handled_fs_respects_abi_versions() {
        let v1 = handled_fs_for_abi(1);
        assert_eq!(v1, (1u64 << 13) - 1);
        assert_eq!(v1 & LANDLOCK_ACCESS_FS_REFER, 0);
        assert_eq!(v1 & LANDLOCK_ACCESS_FS_TRUNCATE, 0);

        let v2 = handled_fs_for_abi(2);
        assert_ne!(v2 & LANDLOCK_ACCESS_FS_REFER, 0);
        assert_eq!(v2 & LANDLOCK_ACCESS_FS_TRUNCATE, 0);

        let v3 = handled_fs_for_abi(3);
        assert_ne!(v3 & LANDLOCK_ACCESS_FS_REFER, 0);
        assert_ne!(v3 & LANDLOCK_ACCESS_FS_TRUNCATE, 0);
        assert_eq!(v3 & LANDLOCK_ACCESS_FS_IOCTL_DEV, 0);

        let v5 = handled_fs_for_abi(5);
        assert_ne!(v5 & LANDLOCK_ACCESS_FS_IOCTL_DEV, 0);

        assert_eq!(handled_net_for_abi(3, false), 0);
        assert_eq!(handled_net_for_abi(4, true), 0);
        assert_eq!(handled_net_for_abi(4, false), LANDLOCK_ACCESS_NET_TCP_ALL);
        assert_eq!(handled_net_for_abi(5, false), LANDLOCK_ACCESS_NET_TCP_ALL);

        let dev_v1 = LANDLOCK_ACCESS_FS_DEV_RW & v1;
        assert_ne!(dev_v1 & LANDLOCK_ACCESS_FS_READ_FILE, 0);
        assert_ne!(dev_v1 & LANDLOCK_ACCESS_FS_WRITE_FILE, 0);
        assert_ne!(dev_v1 & LANDLOCK_ACCESS_FS_READ_DIR, 0);
        assert_eq!(dev_v1 & LANDLOCK_ACCESS_FS_TRUNCATE, 0);
        assert_eq!(dev_v1 & LANDLOCK_ACCESS_FS_IOCTL_DEV, 0);
        assert_eq!(dev_v1 & LANDLOCK_ACCESS_FS_EXECUTE, 0);
        assert_eq!(dev_v1 & LANDLOCK_ACCESS_FS_MAKE_REG, 0);
        assert_eq!(dev_v1 & LANDLOCK_ACCESS_FS_REMOVE_FILE, 0);

        let dev_v3 = LANDLOCK_ACCESS_FS_DEV_RW & v3;
        assert_ne!(dev_v3 & LANDLOCK_ACCESS_FS_TRUNCATE, 0);
        assert_eq!(dev_v3 & LANDLOCK_ACCESS_FS_IOCTL_DEV, 0);
        assert_eq!(dev_v3 & LANDLOCK_ACCESS_FS_EXECUTE, 0);
        assert_eq!(dev_v3 & LANDLOCK_ACCESS_FS_MAKE_REG, 0);
        assert_eq!(dev_v3 & LANDLOCK_ACCESS_FS_REMOVE_FILE, 0);

        let dev_v5 = LANDLOCK_ACCESS_FS_DEV_RW & v5;
        assert_ne!(dev_v5 & LANDLOCK_ACCESS_FS_IOCTL_DEV, 0);
        assert_eq!(dev_v5 & LANDLOCK_ACCESS_FS_EXECUTE, 0);
    }
}
