use crate::sysv_ipc::{
    SYS_SEMCTL, SYS_SEMGET, SYS_SEMOP, SYS_SEMTIMEDOP, SYS_SHMAT, SYS_SHMCTL, SYS_SHMDT, SYS_SHMGET,
};
use crate::v4l2::V4L2_IOCTL_CMDS;

const BPF_LD: u16 = 0x00;
const BPF_JMP: u16 = 0x05;
const BPF_RET: u16 = 0x06;
const BPF_W: u16 = 0x00;
const BPF_ABS: u16 = 0x20;
const BPF_JEQ: u16 = 0x10;
const BPF_JGE: u16 = 0x30;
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
#[cfg(any(target_arch = "aarch64", test))]
const OFF_ARGS_1_HI: u32 = OFF_ARGS_1 + 4;
const OFF_ARGS_2: u32 = 16 + 2 * 8;
#[cfg(any(target_arch = "aarch64", test))]
const OFF_ARGS_2_HI: u32 = OFF_ARGS_2 + 4;
const OFF_ARGS_3: u32 = 16 + 3 * 8;

const NETLINK_AUDIT: u32 = 9;
pub(crate) const CARACAL_ANON_MPROTECT_MAGIC: u32 = 0x4341_5241;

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

// Identical syscall number on both x86_64 and aarch64.
const SYS_IO_URING_SETUP: u32 = 425;

// Android 6.1 arm64 kernels often use VA_BITS=39 (TASK_SIZE = 0x80_0000_0000).
// Node 24 / V8's kEmptyBackingStoreBuffer sits above 0x80_0000_0000, causing
// write(fd, ptr, 0) to return -EFAULT instead of 0.
#[cfg(any(target_arch = "aarch64", test))]
pub(crate) const ARM64_VA39_HIGH_PTR_HI32: u32 = 0x80;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SpecialRule {
    GetsockoptPeerCred,
    SetsockoptPassCred,
    MmapAnonExec,
    MprotectAnonExec,
    PrctlDumpable,
    IoctlAndroid,
    IoctlHost,
    SocketAndroid,
    SocketHost,
    XattrEopnotsupp,
    IoUringEnosys,
    #[cfg(any(target_arch = "aarch64", test))]
    WriteZeroLenHighPtr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RuleKind {
    Trace,
    Special(SpecialRule),
}

#[derive(Clone, Copy)]
enum Target {
    Next,
    Label(usize),
}

enum SymInsn {
    Ld {
        k: u32,
    },
    Jmp {
        op: u16,
        k: u32,
        jt: Target,
        jf: Target,
    },
    Ret {
        k: u32,
    },
}

struct BpfBuilder {
    insns: Vec<SymInsn>,
    label_pos: Vec<Option<usize>>,
}

impl BpfBuilder {
    fn new() -> Self {
        Self {
            insns: Vec::with_capacity(200),
            label_pos: Vec::with_capacity(128),
        }
    }

    fn new_label(&mut self) -> usize {
        let id = self.label_pos.len();
        self.label_pos.push(None);
        id
    }

    fn bind(&mut self, label: usize) {
        self.label_pos[label] = Some(self.insns.len());
    }

    fn ld_abs(&mut self, off: u32) {
        self.insns.push(SymInsn::Ld { k: off });
    }

    fn jmp(&mut self, op: u16, k: u32, jt: Target, jf: Target) {
        self.insns.push(SymInsn::Jmp { op, k, jt, jf });
    }

    fn ret(&mut self, k: u32) {
        self.insns.push(SymInsn::Ret { k });
    }

    fn resolve_target(&self, pc: usize, target: Target) -> u8 {
        match target {
            Target::Next => 0,
            Target::Label(lbl) => {
                let dest = self.label_pos[lbl].expect("unbound BPF label");
                let rel = dest.checked_sub(pc + 1).expect("BPF jump must be forward");
                u8::try_from(rel).expect("BPF jump offset exceeds u8::MAX")
            }
        }
    }

    fn finalize(self) -> Vec<SockFilter> {
        let mut out = Vec::with_capacity(self.insns.len());
        for (pc, insn) in self.insns.iter().enumerate() {
            match *insn {
                SymInsn::Ld { k } => out.push(SockFilter {
                    code: BPF_LD | BPF_W | BPF_ABS,
                    jt: 0,
                    jf: 0,
                    k,
                }),
                SymInsn::Jmp { op, k, jt, jf } => out.push(SockFilter {
                    code: BPF_JMP | op | BPF_K,
                    jt: self.resolve_target(pc, jt),
                    jf: self.resolve_target(pc, jf),
                    k,
                }),
                SymInsn::Ret { k } => out.push(SockFilter {
                    code: BPF_RET | BPF_K,
                    jt: 0,
                    jf: 0,
                    k,
                }),
            }
        }
        out
    }
}

fn emit_bst(
    b: &mut BpfBuilder,
    rules: &[(u32, RuleKind)],
    allow_lbl: usize,
    trace_lbl: usize,
    special_lbls: &[Option<usize>; 12],
) {
    if rules.is_empty() {
        b.ret(SECCOMP_RET_ALLOW);
        return;
    }
    if rules.len() == 1 {
        let (nr, kind) = rules[0];
        let jt = match kind {
            RuleKind::Trace => Target::Label(trace_lbl),
            RuleKind::Special(sp) => Target::Label(special_lbls[sp as usize].expect("special lbl")),
        };
        b.jmp(BPF_JEQ, nr, jt, Target::Label(allow_lbl));
        return;
    }
    let mid = rules.len() / 2;
    let pivot = rules[mid].0;
    let right_lbl = b.new_label();
    b.jmp(BPF_JGE, pivot, Target::Label(right_lbl), Target::Next);
    emit_bst(b, &rules[..mid], allow_lbl, trace_lbl, special_lbls);
    b.bind(right_lbl);
    emit_bst(b, &rules[mid..], allow_lbl, trace_lbl, special_lbls);
}

fn emit_u32_bst(b: &mut BpfBuilder, entries: &[(u32, Target)], miss_target: Target) {
    if entries.is_empty() {
        b.ret(SECCOMP_RET_ALLOW);
        return;
    }
    if entries.len() == 1 {
        let (val, target) = entries[0];
        b.jmp(BPF_JEQ, val, target, miss_target);
        return;
    }
    let mid = entries.len() / 2;
    let pivot = entries[mid].0;
    let right_lbl = b.new_label();
    b.jmp(BPF_JGE, pivot, Target::Label(right_lbl), Target::Next);
    emit_u32_bst(b, &entries[..mid], miss_target);
    b.bind(right_lbl);
    emit_u32_bst(b, &entries[mid..], miss_target);
}

fn collect_rules(
    cred_enabled: bool,
    anon_exec: bool,
    android_restrictions: bool,
) -> Vec<(u32, RuleKind)> {
    let mut rules: Vec<(u32, RuleKind)> = Vec::with_capacity(80);
    let mut push_trace = |nr: u32| rules.push((nr, RuleKind::Trace));

    // Always trace execve / execveat.
    push_trace(libc::SYS_execve as u32);
    push_trace(libc::SYS_execveat as u32);

    // Path-bearing syscalls (portable across x86_64 and aarch64).
    push_trace(libc::SYS_openat as u32);
    push_trace(SYS_OPENAT2);
    push_trace(libc::SYS_newfstatat as u32);
    push_trace(libc::SYS_faccessat as u32);
    push_trace(SYS_FACCESSAT2);
    push_trace(libc::SYS_readlinkat as u32);
    push_trace(libc::SYS_mkdirat as u32);
    push_trace(libc::SYS_mknodat as u32);
    push_trace(libc::SYS_unlinkat as u32);
    push_trace(libc::SYS_symlinkat as u32);
    push_trace(libc::SYS_linkat as u32);
    push_trace(libc::SYS_renameat as u32);
    push_trace(SYS_RENAMEAT2);
    push_trace(libc::SYS_fchmodat as u32);
    push_trace(SYS_FCHMODAT2);
    push_trace(libc::SYS_fchownat as u32);
    push_trace(libc::SYS_utimensat as u32);
    push_trace(SYS_STATX);
    push_trace(libc::SYS_statfs as u32);
    push_trace(libc::SYS_inotify_add_watch as u32);
    push_trace(libc::SYS_chdir as u32);
    push_trace(libc::SYS_fchdir as u32);
    push_trace(libc::SYS_getcwd as u32);
    push_trace(libc::SYS_truncate as u32);
    if !android_restrictions {
        push_trace(libc::SYS_getxattr as u32);
        push_trace(libc::SYS_lgetxattr as u32);
        push_trace(libc::SYS_setxattr as u32);
        push_trace(libc::SYS_lsetxattr as u32);
        push_trace(libc::SYS_listxattr as u32);
        push_trace(libc::SYS_llistxattr as u32);
        push_trace(libc::SYS_removexattr as u32);
        push_trace(libc::SYS_lremovexattr as u32);
    }

    // AF_UNIX socket path translation for Wayland/broker/IPC sockets.
    push_trace(libc::SYS_bind as u32);
    push_trace(libc::SYS_connect as u32);

    // Emulate SysV shared memory and semaphores without LD_PRELOAD.
    push_trace(SYS_SHMGET as u32);
    push_trace(SYS_SHMAT as u32);
    push_trace(SYS_SHMCTL as u32);
    push_trace(SYS_SHMDT as u32);
    push_trace(SYS_SEMGET as u32);
    push_trace(SYS_SEMOP as u32);
    push_trace(SYS_SEMTIMEDOP as u32);
    push_trace(SYS_SEMCTL as u32);

    // Legacy x86_64 non-*at syscalls.
    #[cfg(target_arch = "x86_64")]
    {
        push_trace(libc::SYS_open as u32);
        push_trace(libc::SYS_creat as u32);
        push_trace(libc::SYS_stat as u32);
        push_trace(libc::SYS_lstat as u32);
        push_trace(libc::SYS_access as u32);
        push_trace(libc::SYS_readlink as u32);
        push_trace(libc::SYS_mkdir as u32);
        push_trace(libc::SYS_mknod as u32);
        push_trace(libc::SYS_rmdir as u32);
        push_trace(libc::SYS_unlink as u32);
        push_trace(libc::SYS_symlink as u32);
        push_trace(libc::SYS_link as u32);
        push_trace(libc::SYS_rename as u32);
        push_trace(libc::SYS_chmod as u32);
        push_trace(libc::SYS_chown as u32);
        push_trace(libc::SYS_lchown as u32);
    }

    if cred_enabled {
        push_trace(libc::SYS_getuid as u32);
        push_trace(libc::SYS_geteuid as u32);
        push_trace(libc::SYS_getgid as u32);
        push_trace(libc::SYS_getegid as u32);
        push_trace(libc::SYS_getresuid as u32);
        push_trace(libc::SYS_getresgid as u32);
        push_trace(libc::SYS_setuid as u32);
        push_trace(libc::SYS_setgid as u32);
        push_trace(libc::SYS_setreuid as u32);
        push_trace(libc::SYS_setregid as u32);
        push_trace(libc::SYS_setresuid as u32);
        push_trace(libc::SYS_setresgid as u32);
        push_trace(libc::SYS_setfsuid as u32);
        push_trace(libc::SYS_setfsgid as u32);
        push_trace(libc::SYS_setgroups as u32);
        push_trace(libc::SYS_getgroups as u32);
        push_trace(libc::SYS_fchown as u32);
        push_trace(libc::SYS_fstat as u32);
        push_trace(libc::SYS_capget as u32);
        push_trace(libc::SYS_capset as u32);
        push_trace(libc::SYS_sendmsg as u32);
        push_trace(libc::SYS_recvmsg as u32);
        rules.push((
            libc::SYS_getsockopt as u32,
            RuleKind::Special(SpecialRule::GetsockoptPeerCred),
        ));
        rules.push((
            libc::SYS_setsockopt as u32,
            RuleKind::Special(SpecialRule::SetsockoptPassCred),
        ));
    }

    if anon_exec {
        rules.push((
            libc::SYS_mmap as u32,
            RuleKind::Special(SpecialRule::MmapAnonExec),
        ));
        rules.push((
            libc::SYS_mprotect as u32,
            RuleKind::Special(SpecialRule::MprotectAnonExec),
        ));
    }

    // Keep tracees dumpable so /proc/<pid>/{cwd,fd,maps} remain accessible to
    // the tracer (required by path translation and --anon-exec for apps like
    // KeePassXC, gpg-agent, and ssh-agent).
    rules.push((
        libc::SYS_prctl as u32,
        RuleKind::Special(SpecialRule::PrctlDumpable),
    ));

    // On Android, trace fchmod so setattr on /dev/pts/* can be emulated as success
    // without hitting untrusted_app_all_devpts SELinux denials during PTY setup.
    // Trap only the 6 virtual V4L2 ioctl commands on all platforms, and also
    // reject VFAT/MSDOS ioctl probes (used by Wine) with ENOTTY on Android.
    if android_restrictions {
        // Android SELinux denies io_uring anon_inode creation; returning ENOSYS
        // lets Node 24 / Electron / Tokio fall back cleanly without AVC noise.
        rules.push((
            SYS_IO_URING_SETUP,
            RuleKind::Special(SpecialRule::IoUringEnosys),
        ));
        #[cfg(target_arch = "aarch64")]
        rules.push((
            libc::SYS_write as u32,
            RuleKind::Special(SpecialRule::WriteZeroLenHighPtr),
        ));
        // Android app_data_file does not expose Linux fscaps/ACLs and leaks host
        // security.selinux labels; returning EOPNOTSUPP in BPF avoids trapping
        // every llistxattr/lgetxattr call (e.g. ~62% of traps in `ls -la`).
        for nr in [
            libc::SYS_getxattr,
            libc::SYS_lgetxattr,
            libc::SYS_setxattr,
            libc::SYS_lsetxattr,
            libc::SYS_listxattr,
            libc::SYS_llistxattr,
            libc::SYS_removexattr,
            libc::SYS_lremovexattr,
        ] {
            rules.push((nr as u32, RuleKind::Special(SpecialRule::XattrEopnotsupp)));
        }
        rules.push((libc::SYS_fchmod as u32, RuleKind::Trace));
        rules.push((
            libc::SYS_ioctl as u32,
            RuleKind::Special(SpecialRule::IoctlAndroid),
        ));
    } else {
        rules.push((
            libc::SYS_ioctl as u32,
            RuleKind::Special(SpecialRule::IoctlHost),
        ));
    }

    // Android SELinux denies NETLINK_AUDIT with EACCES, denies netlink_route_socket
    // bind, and denies packet_socket creation.
    if android_restrictions {
        rules.push((
            libc::SYS_socket as u32,
            RuleKind::Special(SpecialRule::SocketAndroid),
        ));
    } else {
        rules.push((
            libc::SYS_socket as u32,
            RuleKind::Special(SpecialRule::SocketHost),
        ));
    }

    rules.sort_by_key(|(nr, _)| *nr);
    for w in rules.windows(2) {
        assert_ne!(w[0].0, w[1].0, "duplicate seccomp rule for nr={}", w[0].0);
    }
    rules
}

fn build_seccomp_filter(cred_enabled: bool, anon_exec: bool) -> Vec<SockFilter> {
    build_seccomp_filter_inner(cred_enabled, anon_exec, cfg!(target_os = "android"))
}

fn build_seccomp_filter_inner(
    cred_enabled: bool,
    anon_exec: bool,
    android_restrictions: bool,
) -> Vec<SockFilter> {
    let rules = collect_rules(cred_enabled, anon_exec, android_restrictions);
    let mut b = BpfBuilder::new();
    let trace_lbl = b.new_label();
    let allow_lbl = b.new_label();
    let mut special_lbls = [None; 12];
    for &(_, kind) in &rules {
        if let RuleKind::Special(sp) = kind {
            special_lbls[sp as usize] = Some(b.new_label());
        }
    }

    // Load syscall number and dispatch via balanced binary search tree.
    b.ld_abs(OFF_NR);
    emit_bst(&mut b, &rules, allow_lbl, trace_lbl, &special_lbls);

    // Trap getsockopt(fd, SOL_SOCKET, SO_PEERCRED, ...) only.
    if let Some(lbl) = special_lbls[SpecialRule::GetsockoptPeerCred as usize] {
        b.bind(lbl);
        b.ld_abs(OFF_ARGS_1);
        b.jmp(
            BPF_JEQ,
            libc::SOL_SOCKET as u32,
            Target::Next,
            Target::Label(allow_lbl),
        );
        b.ld_abs(OFF_ARGS_2);
        b.jmp(
            BPF_JEQ,
            libc::SO_PEERCRED as u32,
            Target::Label(trace_lbl),
            Target::Label(allow_lbl),
        );
    }

    // Trap setsockopt(fd, SOL_SOCKET, SO_PASSCRED, ...) only.
    if let Some(lbl) = special_lbls[SpecialRule::SetsockoptPassCred as usize] {
        b.bind(lbl);
        b.ld_abs(OFF_ARGS_1);
        b.jmp(
            BPF_JEQ,
            libc::SOL_SOCKET as u32,
            Target::Next,
            Target::Label(allow_lbl),
        );
        b.ld_abs(OFF_ARGS_2);
        b.jmp(
            BPF_JEQ,
            libc::SO_PASSCRED as u32,
            Target::Label(trace_lbl),
            Target::Label(allow_lbl),
        );
    }

    // Trap mmap only when PROT_EXEC is set AND MAP_ANONYMOUS is NOT set.
    if let Some(lbl) = special_lbls[SpecialRule::MmapAnonExec as usize] {
        b.bind(lbl);
        b.ld_abs(OFF_ARGS_2);
        b.jmp(
            BPF_JSET,
            libc::PROT_EXEC as u32,
            Target::Next,
            Target::Label(allow_lbl),
        );
        b.ld_abs(OFF_ARGS_3);
        b.jmp(
            BPF_JSET,
            libc::MAP_ANONYMOUS as u32,
            Target::Label(allow_lbl),
            Target::Label(trace_lbl),
        );
    }

    // Trap mprotect(..., PROT_EXEC) unless tagged as already-anonymous by
    // caracal-loader or tracebox's own --anon-exec rewind (kernel ignores arg3).
    if let Some(lbl) = special_lbls[SpecialRule::MprotectAnonExec as usize] {
        b.bind(lbl);
        b.ld_abs(OFF_ARGS_2);
        b.jmp(
            BPF_JSET,
            libc::PROT_EXEC as u32,
            Target::Next,
            Target::Label(allow_lbl),
        );
        b.ld_abs(OFF_ARGS_3);
        b.jmp(
            BPF_JEQ,
            CARACAL_ANON_MPROTECT_MAGIC,
            Target::Label(allow_lbl),
            Target::Label(trace_lbl),
        );
    }

    // Trap prctl(PR_SET_DUMPABLE, 0).
    if let Some(lbl) = special_lbls[SpecialRule::PrctlDumpable as usize] {
        b.bind(lbl);
        b.ld_abs(OFF_ARGS_0);
        b.jmp(
            BPF_JEQ,
            libc::PR_SET_DUMPABLE as u32,
            Target::Next,
            Target::Label(allow_lbl),
        );
        b.ld_abs(OFF_ARGS_1);
        b.jmp(
            BPF_JEQ,
            0,
            Target::Label(trace_lbl),
            Target::Label(allow_lbl),
        );
    }

    // Trace the 6 V4L2 ioctl commands on all platforms, and reject VFAT/MSDOS
    // ioctl probes with ENOTTY on Android.
    if let Some(lbl) = special_lbls[SpecialRule::IoctlAndroid as usize] {
        b.bind(lbl);
        b.ld_abs(OFF_ARGS_1);
        let enotty_lbl = b.new_label();
        let mut entries: Vec<(u32, Target)> =
            Vec::with_capacity(V4L2_IOCTL_CMDS.len() + VFAT_IOCTL_CMDS.len());
        for &cmd in &V4L2_IOCTL_CMDS {
            entries.push((cmd, Target::Label(trace_lbl)));
        }
        for &cmd in &VFAT_IOCTL_CMDS {
            entries.push((cmd, Target::Label(enotty_lbl)));
        }
        entries.sort_by_key(|(cmd, _)| *cmd);
        emit_u32_bst(&mut b, &entries, Target::Label(allow_lbl));
        b.bind(enotty_lbl);
        b.ret(SECCOMP_RET_ERRNO | (libc::ENOTTY as u32));
    }

    if let Some(lbl) = special_lbls[SpecialRule::IoctlHost as usize] {
        b.bind(lbl);
        b.ld_abs(OFF_ARGS_1);
        let mut entries: Vec<(u32, Target)> = V4L2_IOCTL_CMDS
            .iter()
            .map(|&cmd| (cmd, Target::Label(trace_lbl)))
            .collect();
        entries.sort_by_key(|(cmd, _)| *cmd);
        emit_u32_bst(&mut b, &entries, Target::Label(allow_lbl));
    }

    if let Some(lbl) = special_lbls[SpecialRule::SocketAndroid as usize] {
        b.bind(lbl);
        b.ld_abs(OFF_ARGS_0);
        let netlink_lbl = b.new_label();
        let packet_lbl = b.new_label();
        b.jmp(
            BPF_JEQ,
            libc::AF_NETLINK as u32,
            Target::Label(netlink_lbl),
            Target::Next,
        );
        b.jmp(
            BPF_JEQ,
            libc::AF_PACKET as u32,
            Target::Label(packet_lbl),
            Target::Label(allow_lbl),
        );
        b.bind(netlink_lbl);
        b.ret(SECCOMP_RET_ERRNO | (libc::EPROTONOSUPPORT as u32));
        b.bind(packet_lbl);
        b.ret(SECCOMP_RET_ERRNO | (libc::EPERM as u32));
    }

    if let Some(lbl) = special_lbls[SpecialRule::SocketHost as usize] {
        b.bind(lbl);
        b.ld_abs(OFF_ARGS_0);
        b.jmp(
            BPF_JEQ,
            libc::AF_NETLINK as u32,
            Target::Next,
            Target::Label(allow_lbl),
        );
        b.ld_abs(OFF_ARGS_2);
        b.jmp(
            BPF_JEQ,
            NETLINK_AUDIT,
            Target::Next,
            Target::Label(allow_lbl),
        );
        b.ret(SECCOMP_RET_ERRNO | (libc::EPROTONOSUPPORT as u32));
    }

    if let Some(lbl) = special_lbls[SpecialRule::XattrEopnotsupp as usize] {
        b.bind(lbl);
        b.ret(SECCOMP_RET_ERRNO | (libc::EOPNOTSUPP as u32));
    }

    if let Some(lbl) = special_lbls[SpecialRule::IoUringEnosys as usize] {
        b.bind(lbl);
        b.ret(SECCOMP_RET_ERRNO | (libc::ENOSYS as u32));
    }

    // Zero-cost fast path: only trap write(fd, buf, 0) when buf >= 0x80_0000_0000.
    #[cfg(any(target_arch = "aarch64", test))]
    if let Some(lbl) = special_lbls[SpecialRule::WriteZeroLenHighPtr as usize] {
        b.bind(lbl);
        b.ld_abs(OFF_ARGS_2);
        b.jmp(BPF_JEQ, 0, Target::Next, Target::Label(allow_lbl));
        b.ld_abs(OFF_ARGS_2_HI);
        b.jmp(BPF_JEQ, 0, Target::Next, Target::Label(allow_lbl));
        b.ld_abs(OFF_ARGS_1_HI);
        b.jmp(
            BPF_JGE,
            ARM64_VA39_HIGH_PTR_HI32,
            Target::Label(trace_lbl),
            Target::Label(allow_lbl),
        );
    }

    b.bind(trace_lbl);
    b.ret(SECCOMP_RET_TRACE);
    b.bind(allow_lbl);
    b.ret(SECCOMP_RET_ALLOW);

    b.finalize()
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

    fn eval_bpf_steps(filter: &[SockFilter], nr: u32, args: [u64; 6]) -> (u32, usize) {
        let mut pc = 0usize;
        let mut acc = 0u32;
        let mut steps = 0usize;
        while pc < filter.len() {
            steps += 1;
            let insn = filter[pc];
            match insn.code {
                c if c == (BPF_LD | BPF_W | BPF_ABS) => {
                    acc = match insn.k {
                        OFF_NR => nr,
                        OFF_ARGS_0 => args[0] as u32,
                        OFF_ARGS_1 => args[1] as u32,
                        OFF_ARGS_1_HI => (args[1] >> 32) as u32,
                        OFF_ARGS_2 => args[2] as u32,
                        OFF_ARGS_2_HI => (args[2] >> 32) as u32,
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
                c if c == (BPF_JMP | BPF_JGE | BPF_K) => {
                    pc += 1 + if acc >= insn.k {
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
                c if c == (BPF_RET | BPF_K) => return (insn.k, steps),
                other => panic!("unexpected BPF opcode {other:#x}"),
            }
        }
        panic!("BPF filter fell off the end");
    }

    fn eval_bpf(filter: &[SockFilter], nr: u32, args: [u64; 6]) -> u32 {
        eval_bpf_steps(filter, nr, args).0
    }

    fn ref_action(rules: &[(u32, RuleKind)], nr: u32, args: [u64; 6]) -> u32 {
        let Some(&(_, kind)) = rules.iter().find(|&&(r, _)| r == nr) else {
            return SECCOMP_RET_ALLOW;
        };
        match kind {
            RuleKind::Trace => SECCOMP_RET_TRACE,
            RuleKind::Special(SpecialRule::GetsockoptPeerCred) => {
                if args[1] as u32 == libc::SOL_SOCKET as u32
                    && args[2] as u32 == libc::SO_PEERCRED as u32
                {
                    SECCOMP_RET_TRACE
                } else {
                    SECCOMP_RET_ALLOW
                }
            }
            RuleKind::Special(SpecialRule::SetsockoptPassCred) => {
                if args[1] as u32 == libc::SOL_SOCKET as u32
                    && args[2] as u32 == libc::SO_PASSCRED as u32
                {
                    SECCOMP_RET_TRACE
                } else {
                    SECCOMP_RET_ALLOW
                }
            }
            RuleKind::Special(SpecialRule::MmapAnonExec) => {
                if (args[2] as u32 & libc::PROT_EXEC as u32) != 0
                    && (args[3] as u32 & libc::MAP_ANONYMOUS as u32) == 0
                {
                    SECCOMP_RET_TRACE
                } else {
                    SECCOMP_RET_ALLOW
                }
            }
            RuleKind::Special(SpecialRule::MprotectAnonExec) => {
                if (args[2] as u32 & libc::PROT_EXEC as u32) != 0
                    && args[3] as u32 != CARACAL_ANON_MPROTECT_MAGIC
                {
                    SECCOMP_RET_TRACE
                } else {
                    SECCOMP_RET_ALLOW
                }
            }
            RuleKind::Special(SpecialRule::PrctlDumpable) => {
                if args[0] as u32 == libc::PR_SET_DUMPABLE as u32 && args[1] as u32 == 0 {
                    SECCOMP_RET_TRACE
                } else {
                    SECCOMP_RET_ALLOW
                }
            }
            RuleKind::Special(SpecialRule::IoctlAndroid) => {
                let cmd = args[1] as u32;
                if V4L2_IOCTL_CMDS.contains(&cmd) {
                    SECCOMP_RET_TRACE
                } else if VFAT_IOCTL_CMDS.contains(&cmd) {
                    SECCOMP_RET_ERRNO | (libc::ENOTTY as u32)
                } else {
                    SECCOMP_RET_ALLOW
                }
            }
            RuleKind::Special(SpecialRule::IoctlHost) => {
                if V4L2_IOCTL_CMDS.contains(&(args[1] as u32)) {
                    SECCOMP_RET_TRACE
                } else {
                    SECCOMP_RET_ALLOW
                }
            }
            RuleKind::Special(SpecialRule::SocketAndroid) => {
                let dom = args[0] as u32;
                if dom == libc::AF_NETLINK as u32 {
                    SECCOMP_RET_ERRNO | (libc::EPROTONOSUPPORT as u32)
                } else if dom == libc::AF_PACKET as u32 {
                    SECCOMP_RET_ERRNO | (libc::EPERM as u32)
                } else {
                    SECCOMP_RET_ALLOW
                }
            }
            RuleKind::Special(SpecialRule::SocketHost) => {
                if args[0] as u32 == libc::AF_NETLINK as u32 && args[2] as u32 == NETLINK_AUDIT {
                    SECCOMP_RET_ERRNO | (libc::EPROTONOSUPPORT as u32)
                } else {
                    SECCOMP_RET_ALLOW
                }
            }
            RuleKind::Special(SpecialRule::XattrEopnotsupp) => {
                SECCOMP_RET_ERRNO | (libc::EOPNOTSUPP as u32)
            }
            RuleKind::Special(SpecialRule::IoUringEnosys) => {
                SECCOMP_RET_ERRNO | (libc::ENOSYS as u32)
            }
            #[cfg(any(target_arch = "aarch64", test))]
            RuleKind::Special(SpecialRule::WriteZeroLenHighPtr) => {
                if args[2] == 0 && (args[1] >> 32) as u32 >= ARM64_VA39_HIGH_PTR_HI32 {
                    SECCOMP_RET_TRACE
                } else {
                    SECCOMP_RET_ALLOW
                }
            }
        }
    }

    #[test]
    fn seccomp_bst_exhaustive_equivalence_and_depth() {
        let arg_sets: &[[u64; 6]] = &[
            [0; 6],
            [
                0,
                libc::SOL_SOCKET as u64,
                libc::SO_PEERCRED as u64,
                0,
                0,
                0,
            ],
            [
                0,
                libc::SOL_SOCKET as u64,
                libc::SO_PASSCRED as u64,
                0,
                0,
                0,
            ],
            [0, libc::SOL_SOCKET as u64, libc::SO_ERROR as u64, 0, 0, 0],
            [0, 0, (libc::PROT_READ | libc::PROT_EXEC) as u64, 0, 0, 0],
            [
                0,
                0,
                (libc::PROT_READ | libc::PROT_EXEC) as u64,
                u64::from(CARACAL_ANON_MPROTECT_MAGIC),
                0,
                0,
            ],
            [
                0,
                0,
                (libc::PROT_READ | libc::PROT_EXEC) as u64,
                libc::MAP_ANONYMOUS as u64,
                0,
                0,
            ],
            [libc::PR_SET_DUMPABLE as u64, 0, 0, 0, 0, 0],
            [libc::PR_SET_DUMPABLE as u64, 1, 0, 0, 0, 0],
            [3, u64::from(VFAT_IOCTL_CMDS[0]), 0, 0, 0, 0],
            [3, u64::from(V4L2_IOCTL_CMDS[0]), 0, 0, 0, 0],
            [3, u64::from(V4L2_IOCTL_CMDS[1]), 0, 0, 0, 0],
            [3, u64::from(V4L2_IOCTL_CMDS[2]), 0, 0, 0, 0],
            [3, u64::from(V4L2_IOCTL_CMDS[3]), 0, 0, 0, 0],
            [3, u64::from(V4L2_IOCTL_CMDS[4]), 0, 0, 0, 0],
            [3, u64::from(V4L2_IOCTL_CMDS[5]), 0, 0, 0, 0],
            [3, libc::TIOCGWINSZ, 0, 0, 0, 0],
            [
                libc::AF_NETLINK as u64,
                libc::SOCK_RAW as u64,
                u64::from(NETLINK_AUDIT),
                0,
                0,
                0,
            ],
            [libc::AF_NETLINK as u64, libc::SOCK_RAW as u64, 0, 0, 0, 0],
            [libc::AF_PACKET as u64, libc::SOCK_RAW as u64, 0, 0, 0, 0],
        ];
        for cred in [false, true] {
            for anon in [false, true] {
                for android in [false, true] {
                    let rules = collect_rules(cred, anon, android);
                    let filter = build_seccomp_filter_inner(cred, anon, android);
                    let mut max_steps = 0usize;
                    for nr in 0..=512u32 {
                        let (got, steps) = eval_bpf_steps(&filter, nr, [0; 6]);
                        max_steps = max_steps.max(steps);
                        assert_eq!(got, ref_action(&rules, nr, [0; 6]));
                        if rules
                            .iter()
                            .any(|&(r, k)| r == nr && matches!(k, RuleKind::Special(_)))
                        {
                            for &args in arg_sets {
                                let (g, s) = eval_bpf_steps(&filter, nr, args);
                                max_steps = max_steps.max(s);
                                assert_eq!(g, ref_action(&rules, nr, args));
                            }
                        }
                    }
                    assert!(
                        max_steps <= 16,
                        "BST exceeded step bound: {max_steps} (cred={cred} anon={anon} android={android})"
                    );
                }
            }
        }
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
        for nr in [
            SYS_SHMGET,
            SYS_SHMAT,
            SYS_SHMCTL,
            SYS_SHMDT,
            SYS_SEMGET,
            SYS_SEMOP,
            SYS_SEMTIMEDOP,
            SYS_SEMCTL,
            libc::SYS_sendmsg,
            libc::SYS_recvmsg,
        ] {
            assert_eq!(eval_bpf(&cred, nr as u32, [0; 6]), SECCOMP_RET_TRACE);
        }
        assert_eq!(
            eval_bpf(
                &cred,
                libc::SYS_setsockopt as u32,
                [
                    0,
                    libc::SOL_SOCKET as u64,
                    libc::SO_PASSCRED as u64,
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
                libc::SYS_setsockopt as u32,
                [
                    0,
                    libc::SOL_SOCKET as u64,
                    libc::SO_REUSEADDR as u64,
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
        let exec_anon_tagged = [
            0,
            0,
            (libc::PROT_READ | libc::PROT_EXEC) as u64,
            u64::from(CARACAL_ANON_MPROTECT_MAGIC),
            0,
            0,
        ];
        assert_eq!(
            eval_bpf(&ae, libc::SYS_mprotect as u32, exec_anon_tagged),
            SECCOMP_RET_ALLOW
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
        let eopnotsupp_ret = SECCOMP_RET_ERRNO | (libc::EOPNOTSUPP as u32);
        for nr in [
            libc::SYS_getxattr,
            libc::SYS_lgetxattr,
            libc::SYS_setxattr,
            libc::SYS_lsetxattr,
            libc::SYS_listxattr,
            libc::SYS_llistxattr,
            libc::SYS_removexattr,
            libc::SYS_lremovexattr,
        ] {
            assert_eq!(eval_bpf(&android_nl, nr as u32, [0; 6]), eopnotsupp_ret);
            assert_eq!(eval_bpf(&base, nr as u32, [0; 6]), SECCOMP_RET_TRACE);
        }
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
            assert_eq!(
                eval_bpf(
                    &base,
                    libc::SYS_ioctl as u32,
                    [3, u64::from(cmd), 0, 0, 0, 0],
                ),
                SECCOMP_RET_ALLOW
            );
        }
        for &cmd in &V4L2_IOCTL_CMDS {
            assert_eq!(
                eval_bpf(
                    &android_nl,
                    libc::SYS_ioctl as u32,
                    [3, u64::from(cmd), 0, 0, 0, 0],
                ),
                SECCOMP_RET_TRACE
            );
            assert_eq!(
                eval_bpf(
                    &base,
                    libc::SYS_ioctl as u32,
                    [3, u64::from(cmd), 0, 0, 0, 0],
                ),
                SECCOMP_RET_TRACE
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
                [0, libc::TIOCGWINSZ, 0, 0, 0, 0],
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

    #[test]
    fn android_blocks_io_uring_setup_with_enosys() {
        let host = build_seccomp_filter_inner(false, false, false);
        assert_eq!(
            eval_bpf(&host, SYS_IO_URING_SETUP, [0; 6]),
            SECCOMP_RET_ALLOW
        );
        let android = build_seccomp_filter_inner(true, true, true);
        assert_eq!(
            eval_bpf(&android, SYS_IO_URING_SETUP, [0; 6]),
            SECCOMP_RET_ERRNO | (libc::ENOSYS as u32)
        );
    }

    #[test]
    fn write_zero_len_high_ptr_bpf_rule() {
        let mut b = BpfBuilder::new();
        let trace_lbl = b.new_label();
        let allow_lbl = b.new_label();
        b.ld_abs(OFF_ARGS_2);
        b.jmp(BPF_JEQ, 0, Target::Next, Target::Label(allow_lbl));
        b.ld_abs(OFF_ARGS_2_HI);
        b.jmp(BPF_JEQ, 0, Target::Next, Target::Label(allow_lbl));
        b.ld_abs(OFF_ARGS_1_HI);
        b.jmp(
            BPF_JGE,
            ARM64_VA39_HIGH_PTR_HI32,
            Target::Label(trace_lbl),
            Target::Label(allow_lbl),
        );
        b.bind(trace_lbl);
        b.ret(SECCOMP_RET_TRACE);
        b.bind(allow_lbl);
        b.ret(SECCOMP_RET_ALLOW);
        let filter = b.finalize();

        let nr = libc::SYS_write as u32;
        assert_eq!(
            eval_bpf(&filter, nr, [2, 0x0000_0080_0000_0000, 1, 0, 0, 0]),
            SECCOMP_RET_ALLOW
        );
        assert_eq!(
            eval_bpf(&filter, nr, [2, 0x0000_ffff_0000_0000, 1u64 << 32, 0, 0, 0]),
            SECCOMP_RET_ALLOW
        );
        assert_eq!(
            eval_bpf(&filter, nr, [2, 0x0000_007f_ffff_ffff, 0, 0, 0, 0]),
            SECCOMP_RET_ALLOW
        );
        assert_eq!(
            eval_bpf(&filter, nr, [2, 0x0000_0080_0000_0000, 0, 0, 0, 0]),
            SECCOMP_RET_TRACE
        );
        assert_eq!(
            eval_bpf(&filter, nr, [2, 0x0000_ffff_0000_1234, 0, 0, 0, 0]),
            SECCOMP_RET_TRACE
        );
    }
}
