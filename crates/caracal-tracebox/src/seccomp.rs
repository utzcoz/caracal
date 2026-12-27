const BPF_LD: u16 = 0x00;
const BPF_JMP: u16 = 0x05;
const BPF_RET: u16 = 0x06;
const BPF_W: u16 = 0x00;
const BPF_ABS: u16 = 0x20;
const BPF_JEQ: u16 = 0x10;
const BPF_JSET: u16 = 0x40;
const BPF_K: u16 = 0x00;

const SECCOMP_RET_TRACE: u32 = 0x7ff0_0000;
const SECCOMP_RET_ERRNO: u32 = 0x0005_0000;
const SECCOMP_RET_ALLOW: u32 = 0x7fff_0000;

const SECCOMP_MODE_FILTER: libc::c_int = 2;
const PR_SET_NO_NEW_PRIVS: libc::c_int = 38;
const PR_SET_SECCOMP: libc::c_int = 22;

// struct seccomp_data { int nr; __u32 arch; __u64 ip; __u64 args[6]; }
const OFF_NR: u32 = 0;
const OFF_ARGS_0: u32 = 16;
const OFF_ARGS_1: u32 = 16 + 8;
const OFF_ARGS_2: u32 = 16 + 2 * 8;
const OFF_ARGS_3: u32 = 16 + 3 * 8;

const NETLINK_AUDIT: u32 = 9;

// 64-bit Linux VFAT/MSDOS ioctl commands (<linux/msdos_fs.h>) probed by Wine.
// Android SELinux denies ioctl xperm on app_data_file dirs, so reject them with ENOTTY.
const VFAT_IOCTL_CMDS: [u32; 5] = [
    0x8230_7201, // VFAT_IOCTL_READDIR_BOTH
    0x8230_7202, // VFAT_IOCTL_READDIR_SHORT
    0x8004_7210, // FAT_IOCTL_GET_ATTRIBUTES
    0x4004_7211, // FAT_IOCTL_SET_ATTRIBUTES
    0x8004_7213, // FAT_IOCTL_GET_VOLUME_ID
];

// Syscall numbers that older NDK/libc headers may omit.
#[cfg(target_arch = "x86_64")]
const SYS_OPENAT2: u32 = 437;
#[cfg(target_arch = "aarch64")]
const SYS_OPENAT2: u32 = 437;

#[cfg(target_arch = "x86_64")]
const SYS_FACCESSAT2: u32 = 439;
#[cfg(target_arch = "aarch64")]
const SYS_FACCESSAT2: u32 = 439;

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
const SYS_FCHMODAT2: u32 = 452;

#[cfg(target_arch = "x86_64")]
const SYS_RENAMEAT2: u32 = 316;
#[cfg(target_arch = "aarch64")]
const SYS_RENAMEAT2: u32 = 276;

#[cfg(target_arch = "x86_64")]
const SYS_STATX: u32 = 332;
#[cfg(target_arch = "aarch64")]
const SYS_STATX: u32 = 291;

#[repr(C)]
#[derive(Clone, Copy)]
struct SockFilter {
    code: u16,
    jt: u8,
    jf: u8,
    k: u32,
}

#[repr(C)]
struct SockFprog {
    len: libc::c_ushort,
    filter: *const SockFilter,
}

fn emit(f: &mut Vec<SockFilter>, code: u16, jt: u8, jf: u8, k: u32) {
    f.push(SockFilter { code, jt, jf, k });
}

fn trace_sys(f: &mut Vec<SockFilter>, nr: u32) {
    emit(f, BPF_JMP | BPF_JEQ | BPF_K, 0, 1, nr);
    emit(f, BPF_RET | BPF_K, 0, 0, SECCOMP_RET_TRACE);
}

fn build_seccomp_filter(cred_enabled: bool, anon_exec: bool) -> Vec<SockFilter> {
    build_seccomp_filter_inner(cred_enabled, anon_exec, cfg!(target_os = "android"))
}

fn build_seccomp_filter_inner(
    cred_enabled: bool,
    anon_exec: bool,
    android_restrictions: bool,
) -> Vec<SockFilter> {
    let mut f = Vec::with_capacity(128);

    // Load syscall number.
    emit(&mut f, BPF_LD | BPF_W | BPF_ABS, 0, 0, OFF_NR);

    // Always trace execve / execveat.
    trace_sys(&mut f, libc::SYS_execve as u32);
    trace_sys(&mut f, libc::SYS_execveat as u32);

    // Path-bearing syscalls (portable across x86_64 and aarch64).
    trace_sys(&mut f, libc::SYS_openat as u32);
    trace_sys(&mut f, SYS_OPENAT2);
    trace_sys(&mut f, libc::SYS_newfstatat as u32);
    trace_sys(&mut f, libc::SYS_faccessat as u32);
    trace_sys(&mut f, SYS_FACCESSAT2);
    trace_sys(&mut f, libc::SYS_readlinkat as u32);
    trace_sys(&mut f, libc::SYS_mkdirat as u32);
    trace_sys(&mut f, libc::SYS_unlinkat as u32);
    trace_sys(&mut f, libc::SYS_symlinkat as u32);
    trace_sys(&mut f, libc::SYS_linkat as u32);
    trace_sys(&mut f, libc::SYS_renameat as u32);
    trace_sys(&mut f, SYS_RENAMEAT2);
    trace_sys(&mut f, libc::SYS_fchmodat as u32);
    trace_sys(&mut f, SYS_FCHMODAT2);
    trace_sys(&mut f, libc::SYS_fchownat as u32);
    trace_sys(&mut f, libc::SYS_utimensat as u32);
    trace_sys(&mut f, SYS_STATX);
    trace_sys(&mut f, libc::SYS_statfs as u32);
    trace_sys(&mut f, libc::SYS_inotify_add_watch as u32);
    trace_sys(&mut f, libc::SYS_chdir as u32);
    trace_sys(&mut f, libc::SYS_getcwd as u32);
    trace_sys(&mut f, libc::SYS_truncate as u32);

    // AF_UNIX socket path translation for Wayland/broker/IPC sockets.
    trace_sys(&mut f, libc::SYS_bind as u32);
    trace_sys(&mut f, libc::SYS_connect as u32);

    // Legacy x86_64 non-*at syscalls.
    #[cfg(target_arch = "x86_64")]
    {
        trace_sys(&mut f, libc::SYS_open as u32);
        trace_sys(&mut f, libc::SYS_creat as u32);
        trace_sys(&mut f, libc::SYS_stat as u32);
        trace_sys(&mut f, libc::SYS_lstat as u32);
        trace_sys(&mut f, libc::SYS_access as u32);
        trace_sys(&mut f, libc::SYS_readlink as u32);
        trace_sys(&mut f, libc::SYS_mkdir as u32);
        trace_sys(&mut f, libc::SYS_rmdir as u32);
        trace_sys(&mut f, libc::SYS_unlink as u32);
        trace_sys(&mut f, libc::SYS_symlink as u32);
        trace_sys(&mut f, libc::SYS_link as u32);
        trace_sys(&mut f, libc::SYS_rename as u32);
        trace_sys(&mut f, libc::SYS_chmod as u32);
        trace_sys(&mut f, libc::SYS_chown as u32);
        trace_sys(&mut f, libc::SYS_lchown as u32);
    }

    if cred_enabled {
        trace_sys(&mut f, libc::SYS_getuid as u32);
        trace_sys(&mut f, libc::SYS_geteuid as u32);
        trace_sys(&mut f, libc::SYS_getgid as u32);
        trace_sys(&mut f, libc::SYS_getegid as u32);
        trace_sys(&mut f, libc::SYS_getresuid as u32);
        trace_sys(&mut f, libc::SYS_getresgid as u32);
        trace_sys(&mut f, libc::SYS_setuid as u32);
        trace_sys(&mut f, libc::SYS_setgid as u32);
        trace_sys(&mut f, libc::SYS_setreuid as u32);
        trace_sys(&mut f, libc::SYS_setregid as u32);
        trace_sys(&mut f, libc::SYS_setresuid as u32);
        trace_sys(&mut f, libc::SYS_setresgid as u32);
        trace_sys(&mut f, libc::SYS_setfsuid as u32);
        trace_sys(&mut f, libc::SYS_setfsgid as u32);
        trace_sys(&mut f, libc::SYS_setgroups as u32);
        trace_sys(&mut f, libc::SYS_getgroups as u32);
        trace_sys(&mut f, libc::SYS_fchown as u32);
        trace_sys(&mut f, libc::SYS_fstat as u32);
        trace_sys(&mut f, libc::SYS_capget as u32);
        trace_sys(&mut f, libc::SYS_capset as u32);

        // Trap getsockopt(fd, SOL_SOCKET, SO_PEERCRED, ...) only so D-Bus and
        // peers see virtual UID/GID without paying ptrace overhead on other calls.
        emit(
            &mut f,
            BPF_JMP | BPF_JEQ | BPF_K,
            0,
            6,
            libc::SYS_getsockopt as u32,
        );
        emit(&mut f, BPF_LD | BPF_W | BPF_ABS, 0, 0, OFF_ARGS_1);
        emit(
            &mut f,
            BPF_JMP | BPF_JEQ | BPF_K,
            0,
            3,
            libc::SOL_SOCKET as u32,
        );
        emit(&mut f, BPF_LD | BPF_W | BPF_ABS, 0, 0, OFF_ARGS_2);
        emit(
            &mut f,
            BPF_JMP | BPF_JEQ | BPF_K,
            0,
            1,
            libc::SO_PEERCRED as u32,
        );
        emit(&mut f, BPF_RET | BPF_K, 0, 0, SECCOMP_RET_TRACE);
        emit(&mut f, BPF_RET | BPF_K, 0, 0, SECCOMP_RET_ALLOW);
    }

    if anon_exec {
        // Only trap mmap when PROT_EXEC is set AND MAP_ANONYMOUS is NOT set,
        // keeping normal allocations and non-exec file maps at native speed.
        emit(
            &mut f,
            BPF_JMP | BPF_JEQ | BPF_K,
            0,
            6,
            libc::SYS_mmap as u32,
        );
        // args[2] = prot
        emit(&mut f, BPF_LD | BPF_W | BPF_ABS, 0, 0, OFF_ARGS_2);
        emit(
            &mut f,
            BPF_JMP | BPF_JSET | BPF_K,
            0,
            3,
            libc::PROT_EXEC as u32,
        );
        // args[3] = flags
        emit(&mut f, BPF_LD | BPF_W | BPF_ABS, 0, 0, OFF_ARGS_3);
        emit(
            &mut f,
            BPF_JMP | BPF_JSET | BPF_K,
            1,
            0,
            libc::MAP_ANONYMOUS as u32,
        );
        emit(&mut f, BPF_RET | BPF_K, 0, 0, SECCOMP_RET_TRACE);
        emit(&mut f, BPF_RET | BPF_K, 0, 0, SECCOMP_RET_ALLOW);

        // Also trap mprotect(..., PROT_EXEC) so MAP_PRIVATE file/memfd VMAs can
        // be converted to anonymous RW->RX mappings under Android SELinux.
        emit(
            &mut f,
            BPF_JMP | BPF_JEQ | BPF_K,
            0,
            4,
            libc::SYS_mprotect as u32,
        );
        emit(&mut f, BPF_LD | BPF_W | BPF_ABS, 0, 0, OFF_ARGS_2);
        emit(
            &mut f,
            BPF_JMP | BPF_JSET | BPF_K,
            0,
            1,
            libc::PROT_EXEC as u32,
        );
        emit(&mut f, BPF_RET | BPF_K, 0, 0, SECCOMP_RET_TRACE);
        emit(&mut f, BPF_RET | BPF_K, 0, 0, SECCOMP_RET_ALLOW);
    }

    // Keep tracees dumpable so /proc/<pid>/{cwd,fd,maps} remain accessible to
    // the tracer (required by path translation and --anon-exec for apps like
    // KeePassXC, gpg-agent, and ssh-agent).
    emit(
        &mut f,
        BPF_JMP | BPF_JEQ | BPF_K,
        0,
        6,
        libc::SYS_prctl as u32,
    );
    emit(&mut f, BPF_LD | BPF_W | BPF_ABS, 0, 0, OFF_ARGS_0);
    emit(
        &mut f,
        BPF_JMP | BPF_JEQ | BPF_K,
        0,
        3,
        libc::PR_SET_DUMPABLE as u32,
    );
    emit(&mut f, BPF_LD | BPF_W | BPF_ABS, 0, 0, OFF_ARGS_1);
    emit(&mut f, BPF_JMP | BPF_JEQ | BPF_K, 0, 1, 0);
    emit(&mut f, BPF_RET | BPF_K, 0, 0, SECCOMP_RET_TRACE);
    emit(&mut f, BPF_RET | BPF_K, 0, 0, SECCOMP_RET_ALLOW);

    // On Android, trace fchmod so setattr on /dev/pts/* can be emulated as success
    // without hitting untrusted_app_all_devpts SELinux denials during PTY setup.
    if android_restrictions {
        trace_sys(&mut f, libc::SYS_fchmod as u32);
    }

    // On Android, reject VFAT/MSDOS ioctl probes (used by Wine) with ENOTTY so they
    // do not hit SELinux ioctl xperm denials on ext4 app_data_file directories.
    if android_restrictions {
        emit(
            &mut f,
            BPF_JMP | BPF_JEQ | BPF_K,
            0,
            (VFAT_IOCTL_CMDS.len() + 3) as u8,
            libc::SYS_ioctl as u32,
        );
        emit(&mut f, BPF_LD | BPF_W | BPF_ABS, 0, 0, OFF_ARGS_1);
        for (i, &cmd) in VFAT_IOCTL_CMDS.iter().enumerate() {
            let remaining = (VFAT_IOCTL_CMDS.len() - 1 - i) as u8;
            let jf = u8::from(remaining == 0);
            emit(&mut f, BPF_JMP | BPF_JEQ | BPF_K, remaining, jf, cmd);
        }
        emit(
            &mut f,
            BPF_RET | BPF_K,
            0,
            0,
            SECCOMP_RET_ERRNO | (libc::ENOTTY as u32),
        );
        emit(&mut f, BPF_RET | BPF_K, 0, 0, SECCOMP_RET_ALLOW);
    }

    // Android SELinux denies NETLINK_AUDIT with EACCES (causing libaudit in
    // groupadd/useradd to abort), denies netlink_route_socket bind, and denies
    // packet_socket creation. On Android return EPROTONOSUPPORT for AF_NETLINK
    // and EPERM for AF_PACKET; on Linux hosts block only NETLINK_AUDIT.
    if android_restrictions {
        emit(
            &mut f,
            BPF_JMP | BPF_JEQ | BPF_K,
            0,
            5,
            libc::SYS_socket as u32,
        );
        emit(&mut f, BPF_LD | BPF_W | BPF_ABS, 0, 0, OFF_ARGS_0);
        emit(
            &mut f,
            BPF_JMP | BPF_JEQ | BPF_K,
            0,
            1,
            libc::AF_NETLINK as u32,
        );
        emit(
            &mut f,
            BPF_RET | BPF_K,
            0,
            0,
            SECCOMP_RET_ERRNO | (libc::EPROTONOSUPPORT as u32),
        );
        emit(
            &mut f,
            BPF_JMP | BPF_JEQ | BPF_K,
            0,
            1,
            libc::AF_PACKET as u32,
        );
        emit(
            &mut f,
            BPF_RET | BPF_K,
            0,
            0,
            SECCOMP_RET_ERRNO | (libc::EPERM as u32),
        );
    } else {
        emit(
            &mut f,
            BPF_JMP | BPF_JEQ | BPF_K,
            0,
            5,
            libc::SYS_socket as u32,
        );
        emit(&mut f, BPF_LD | BPF_W | BPF_ABS, 0, 0, OFF_ARGS_0);
        emit(
            &mut f,
            BPF_JMP | BPF_JEQ | BPF_K,
            0,
            3,
            libc::AF_NETLINK as u32,
        );
        emit(&mut f, BPF_LD | BPF_W | BPF_ABS, 0, 0, OFF_ARGS_2);
        emit(&mut f, BPF_JMP | BPF_JEQ | BPF_K, 0, 1, NETLINK_AUDIT);
        emit(
            &mut f,
            BPF_RET | BPF_K,
            0,
            0,
            SECCOMP_RET_ERRNO | (libc::EPROTONOSUPPORT as u32),
        );
    }

    emit(&mut f, BPF_RET | BPF_K, 0, 0, SECCOMP_RET_ALLOW);
    f
}

pub fn install_seccomp(cred_enabled: bool, anon_exec: bool) -> Result<(), i32> {
    let f = build_seccomp_filter(cred_enabled, anon_exec);

    let prog = SockFprog {
        len: f.len() as libc::c_ushort,
        filter: f.as_ptr(),
    };

    if unsafe { libc::prctl(PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) } != 0 {
        return Err(-crate::mem_io::errno());
    }
    if unsafe {
        libc::prctl(
            PR_SET_SECCOMP,
            SECCOMP_MODE_FILTER,
            (&prog as *const SockFprog) as libc::c_ulong,
            0,
            0,
        )
    } != 0
    {
        return Err(-crate::mem_io::errno());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval_bpf(filter: &[SockFilter], nr: u32, args: [u64; 6]) -> u32 {
        let mut pc = 0usize;
        let mut acc = 0u32;
        while pc < filter.len() {
            let insn = filter[pc];
            match insn.code {
                c if c == (BPF_LD | BPF_W | BPF_ABS) => {
                    acc = match insn.k {
                        OFF_NR => nr,
                        OFF_ARGS_0 => args[0] as u32,
                        OFF_ARGS_1 => args[1] as u32,
                        OFF_ARGS_2 => args[2] as u32,
                        OFF_ARGS_3 => args[3] as u32,
                        other => panic!("unexpected BPF offset {other}"),
                    };
                    pc += 1;
                }
                c if c == (BPF_JMP | BPF_JEQ | BPF_K) => {
                    pc += 1 + if acc == insn.k {
                        insn.jt as usize
                    } else {
                        insn.jf as usize
                    };
                }
                c if c == (BPF_JMP | BPF_JSET | BPF_K) => {
                    pc += 1 + if (acc & insn.k) != 0 {
                        insn.jt as usize
                    } else {
                        insn.jf as usize
                    };
                }
                c if c == (BPF_RET | BPF_K) => return insn.k,
                other => panic!("unexpected BPF opcode {other:#x}"),
            }
        }
        panic!("BPF filter fell off the end");
    }

    #[test]
    fn seccomp_filter_bounds_and_actions() {
        let base = build_seccomp_filter(false, false);
        assert_eq!(base.last().map(|i| i.k), Some(SECCOMP_RET_ALLOW));
        for (idx, insn) in base.iter().enumerate() {
            if (insn.code & 0x07) == BPF_JMP {
                assert!(idx + 1 + (insn.jt as usize) < base.len());
                assert!(idx + 1 + (insn.jf as usize) < base.len());
            }
        }

        for nr in [
            libc::SYS_execve,
            libc::SYS_execveat,
            libc::SYS_openat,
            libc::SYS_inotify_add_watch,
            libc::SYS_bind,
            libc::SYS_connect,
        ] {
            assert_eq!(eval_bpf(&base, nr as u32, [0; 6]), SECCOMP_RET_TRACE);
        }
        assert_eq!(eval_bpf(&base, SYS_FCHMODAT2, [0; 6]), SECCOMP_RET_TRACE);
        for nr in [
            libc::SYS_read,
            libc::SYS_write,
            libc::SYS_close,
            libc::SYS_clock_gettime,
            libc::SYS_getuid,
            libc::SYS_geteuid,
            libc::SYS_capget,
            libc::SYS_mmap,
        ] {
            assert_eq!(eval_bpf(&base, nr as u32, [0; 6]), SECCOMP_RET_ALLOW);
        }

        let cred = build_seccomp_filter(true, false);
        for nr in [
            libc::SYS_getuid,
            libc::SYS_geteuid,
            libc::SYS_getgid,
            libc::SYS_getegid,
            libc::SYS_getgroups,
            libc::SYS_setuid,
            libc::SYS_setgid,
            libc::SYS_setgroups,
            libc::SYS_fchown,
            libc::SYS_fstat,
            libc::SYS_capget,
            libc::SYS_capset,
        ] {
            assert_eq!(eval_bpf(&cred, nr as u32, [0; 6]), SECCOMP_RET_TRACE);
        }
        assert_eq!(
            eval_bpf(
                &cred,
                libc::SYS_getsockopt as u32,
                [
                    0,
                    libc::SOL_SOCKET as u64,
                    libc::SO_PEERCRED as u64,
                    0,
                    0,
                    0
                ],
            ),
            SECCOMP_RET_TRACE
        );
        assert_eq!(
            eval_bpf(
                &cred,
                libc::SYS_getsockopt as u32,
                [0, libc::SOL_SOCKET as u64, libc::SO_ERROR as u64, 0, 0, 0],
            ),
            SECCOMP_RET_ALLOW
        );
        assert_eq!(
            eval_bpf(
                &cred,
                libc::SYS_getsockopt as u32,
                [
                    0,
                    libc::IPPROTO_TCP as u64,
                    libc::SO_PEERCRED as u64,
                    0,
                    0,
                    0
                ],
            ),
            SECCOMP_RET_ALLOW
        );

        let ae = build_seccomp_filter(false, true);
        let rw = [0, 0, (libc::PROT_READ | libc::PROT_WRITE) as u64, 0, 0, 0];
        let exec_anon = [
            0,
            0,
            (libc::PROT_READ | libc::PROT_EXEC) as u64,
            libc::MAP_ANONYMOUS as u64,
            0,
            0,
        ];
        let exec_file = [0, 0, (libc::PROT_READ | libc::PROT_EXEC) as u64, 0, 0, 0];
        assert_eq!(eval_bpf(&ae, libc::SYS_mmap as u32, rw), SECCOMP_RET_ALLOW);
        assert_eq!(
            eval_bpf(&ae, libc::SYS_mmap as u32, exec_anon),
            SECCOMP_RET_ALLOW
        );
        assert_eq!(
            eval_bpf(&ae, libc::SYS_mmap as u32, exec_file),
            SECCOMP_RET_TRACE
        );
        assert_eq!(
            eval_bpf(&ae, libc::SYS_mprotect as u32, exec_file),
            SECCOMP_RET_TRACE
        );
        assert_eq!(
            eval_bpf(&ae, libc::SYS_mprotect as u32, rw),
            SECCOMP_RET_ALLOW
        );
        assert_eq!(
            eval_bpf(&base, libc::SYS_mprotect as u32, exec_file),
            SECCOMP_RET_ALLOW
        );

        let audit_args = [
            libc::AF_NETLINK as u64,
            libc::SOCK_RAW as u64,
            u64::from(NETLINK_AUDIT),
            0,
            0,
            0,
        ];
        let route_args = [libc::AF_NETLINK as u64, libc::SOCK_RAW as u64, 0, 0, 0, 0];
        let packet_args = [libc::AF_PACKET as u64, libc::SOCK_RAW as u64, 0, 0, 0, 0];
        let inet_args = [libc::AF_INET as u64, libc::SOCK_STREAM as u64, 0, 0, 0, 0];
        let audit_ret = SECCOMP_RET_ERRNO | (libc::EPROTONOSUPPORT as u32);
        let packet_ret = SECCOMP_RET_ERRNO | (libc::EPERM as u32);
        let android_nl = build_seccomp_filter_inner(true, true, true);
        for (idx, insn) in android_nl.iter().enumerate() {
            if (insn.code & 0x07) == BPF_JMP {
                assert!(idx + 1 + (insn.jt as usize) < android_nl.len());
                assert!(idx + 1 + (insn.jf as usize) < android_nl.len());
            }
        }
        assert_eq!(
            eval_bpf(&android_nl, libc::SYS_socket as u32, audit_args),
            audit_ret
        );
        assert_eq!(
            eval_bpf(&android_nl, libc::SYS_socket as u32, route_args),
            audit_ret
        );
        assert_eq!(
            eval_bpf(&android_nl, libc::SYS_socket as u32, packet_args),
            packet_ret
        );
        assert_eq!(
            eval_bpf(&android_nl, libc::SYS_socket as u32, inet_args),
            SECCOMP_RET_ALLOW
        );
        assert_eq!(
            eval_bpf(
                &base,
                libc::SYS_prctl as u32,
                [libc::PR_SET_DUMPABLE as u64, 0, 0, 0, 0, 0],
            ),
            SECCOMP_RET_TRACE
        );
        assert_eq!(
            eval_bpf(
                &base,
                libc::SYS_prctl as u32,
                [libc::PR_SET_DUMPABLE as u64, 1, 0, 0, 0, 0],
            ),
            SECCOMP_RET_ALLOW
        );
        assert_eq!(
            eval_bpf(
                &base,
                libc::SYS_prctl as u32,
                [libc::PR_GET_DUMPABLE as u64, 0, 0, 0, 0, 0],
            ),
            SECCOMP_RET_ALLOW
        );
        assert_eq!(
            eval_bpf(&android_nl, libc::SYS_fchmod as u32, [0; 6]),
            SECCOMP_RET_TRACE
        );
        assert_eq!(
            eval_bpf(&base, libc::SYS_fchmod as u32, [0; 6]),
            SECCOMP_RET_ALLOW
        );
        let enotty_ret = SECCOMP_RET_ERRNO | (libc::ENOTTY as u32);
        for &cmd in &VFAT_IOCTL_CMDS {
            assert_eq!(
                eval_bpf(
                    &android_nl,
                    libc::SYS_ioctl as u32,
                    [3, u64::from(cmd), 0, 0, 0, 0],
                ),
                enotty_ret
            );
        }
        assert_eq!(
            eval_bpf(
                &android_nl,
                libc::SYS_ioctl as u32,
                [0, libc::TIOCGWINSZ, 0, 0, 0, 0],
            ),
            SECCOMP_RET_ALLOW
        );
        assert_eq!(
            eval_bpf(
                &base,
                libc::SYS_ioctl as u32,
                [3, u64::from(VFAT_IOCTL_CMDS[0]), 0, 0, 0, 0],
            ),
            SECCOMP_RET_ALLOW
        );
        assert_eq!(
            eval_bpf(
                &android_nl,
                libc::SYS_getsockopt as u32,
                [
                    0,
                    libc::SOL_SOCKET as u64,
                    libc::SO_PEERCRED as u64,
                    0,
                    0,
                    0
                ],
            ),
            SECCOMP_RET_TRACE
        );
        assert_eq!(
            eval_bpf(
                &android_nl,
                libc::SYS_getsockopt as u32,
                [0, libc::SOL_SOCKET as u64, libc::SO_ERROR as u64, 0, 0, 0],
            ),
            SECCOMP_RET_ALLOW
        );

        for filter in [&base, &ae] {
            for (idx, insn) in filter.iter().enumerate() {
                if (insn.code & 0x07) == BPF_JMP {
                    assert!(idx + 1 + (insn.jt as usize) < filter.len());
                    assert!(idx + 1 + (insn.jf as usize) < filter.len());
                }
            }
            assert_eq!(
                eval_bpf(filter, libc::SYS_socket as u32, audit_args),
                audit_ret
            );
            assert_eq!(
                eval_bpf(filter, libc::SYS_socket as u32, route_args),
                SECCOMP_RET_ALLOW
            );
            assert_eq!(
                eval_bpf(filter, libc::SYS_socket as u32, packet_args),
                SECCOMP_RET_ALLOW
            );
            assert_eq!(
                eval_bpf(filter, libc::SYS_socket as u32, inet_args),
                SECCOMP_RET_ALLOW
            );
        }
    }
}
