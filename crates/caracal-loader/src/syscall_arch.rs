#[cfg(target_arch = "x86_64")]
mod imp {
    use core::arch::asm;

    pub const SYS_WRITE: i64 = 1;
    pub const SYS_CLOSE: i64 = 3;
    pub const SYS_MMAP: i64 = 9;
    pub const SYS_MPROTECT: i64 = 10;
    pub const SYS_MUNMAP: i64 = 11;
    pub const SYS_PREAD64: i64 = 17;
    pub const SYS_EXIT: i64 = 60;
    pub const SYS_OPENAT: i64 = 257;

    pub const AT_FDCWD: i64 = -100;

    #[inline(always)]
    pub unsafe fn syscall1(nr: i64, a1: i64) -> i64 {
        let ret: i64;
        asm!(
            "syscall",
            inlateout("rax") nr => ret,
            in("rdi") a1,
            lateout("rcx") _,
            lateout("r11") _,
        );
        ret
    }

    #[inline(always)]
    pub unsafe fn syscall2(nr: i64, a1: i64, a2: i64) -> i64 {
        let ret: i64;
        asm!(
            "syscall",
            inlateout("rax") nr => ret,
            in("rdi") a1,
            in("rsi") a2,
            lateout("rcx") _,
            lateout("r11") _,
        );
        ret
    }

    #[inline(always)]
    pub unsafe fn syscall3(nr: i64, a1: i64, a2: i64, a3: i64) -> i64 {
        let ret: i64;
        asm!(
            "syscall",
            inlateout("rax") nr => ret,
            in("rdi") a1,
            in("rsi") a2,
            in("rdx") a3,
            lateout("rcx") _,
            lateout("r11") _,
        );
        ret
    }

    #[inline(always)]
    pub unsafe fn syscall4(nr: i64, a1: i64, a2: i64, a3: i64, a4: i64) -> i64 {
        let ret: i64;
        asm!(
            "syscall",
            inlateout("rax") nr => ret,
            in("rdi") a1,
            in("rsi") a2,
            in("rdx") a3,
            in("r10") a4,
            lateout("rcx") _,
            lateout("r11") _,
        );
        ret
    }

    #[inline(always)]
    pub unsafe fn syscall6(nr: i64, a1: i64, a2: i64, a3: i64, a4: i64, a5: i64, a6: i64) -> i64 {
        let ret: i64;
        asm!(
            "syscall",
            inlateout("rax") nr => ret,
            in("rdi") a1,
            in("rsi") a2,
            in("rdx") a3,
            in("r10") a4,
            in("r8") a5,
            in("r9") a6,
            lateout("rcx") _,
            lateout("r11") _,
        );
        ret
    }

    #[inline(always)]
    pub unsafe fn jump_to_entry(new_sp: *mut u64, entry: u64) -> ! {
        asm!(
            "mov rsp, rdi",
            "xor rdx, rdx",
            "xor rbp, rbp",
            "jmp rax",
            in("rdi") new_sp,
            in("rax") entry,
            options(noreturn),
        );
    }
}

#[cfg(target_arch = "aarch64")]
mod imp {
    use core::arch::asm;

    pub const SYS_OPENAT: i64 = 56;
    pub const SYS_CLOSE: i64 = 57;
    pub const SYS_WRITE: i64 = 64;
    pub const SYS_PREAD64: i64 = 67;
    pub const SYS_EXIT: i64 = 93;
    pub const SYS_MUNMAP: i64 = 215;
    pub const SYS_MMAP: i64 = 222;
    pub const SYS_MPROTECT: i64 = 226;

    pub const AT_FDCWD: i64 = -100;

    #[inline(always)]
    pub unsafe fn syscall1(nr: i64, a1: i64) -> i64 {
        let ret: i64;
        asm!(
            "svc #0",
            in("x8") nr,
            inlateout("x0") a1 => ret,
        );
        ret
    }

    #[inline(always)]
    pub unsafe fn syscall2(nr: i64, a1: i64, a2: i64) -> i64 {
        let ret: i64;
        asm!(
            "svc #0",
            in("x8") nr,
            inlateout("x0") a1 => ret,
            in("x1") a2,
        );
        ret
    }

    #[inline(always)]
    pub unsafe fn syscall3(nr: i64, a1: i64, a2: i64, a3: i64) -> i64 {
        let ret: i64;
        asm!(
            "svc #0",
            in("x8") nr,
            inlateout("x0") a1 => ret,
            in("x1") a2,
            in("x2") a3,
        );
        ret
    }

    #[inline(always)]
    pub unsafe fn syscall4(nr: i64, a1: i64, a2: i64, a3: i64, a4: i64) -> i64 {
        let ret: i64;
        asm!(
            "svc #0",
            in("x8") nr,
            inlateout("x0") a1 => ret,
            in("x1") a2,
            in("x2") a3,
            in("x3") a4,
        );
        ret
    }

    #[inline(always)]
    pub unsafe fn syscall6(nr: i64, a1: i64, a2: i64, a3: i64, a4: i64, a5: i64, a6: i64) -> i64 {
        let ret: i64;
        asm!(
            "svc #0",
            in("x8") nr,
            inlateout("x0") a1 => ret,
            in("x1") a2,
            in("x2") a3,
            in("x3") a4,
            in("x4") a5,
            in("x5") a6,
        );
        ret
    }

    #[inline(always)]
    pub unsafe fn jump_to_entry(new_sp: *mut u64, entry: u64) -> ! {
        asm!(
            "mov sp, x1",
            "mov x0, #0",
            "mov x29, #0",
            "mov x30, #0",
            "br x2",
            in("x1") new_sp,
            in("x2") entry,
            options(noreturn),
        );
    }
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
compile_error!("caracal-loader only supports x86_64 and aarch64");

pub use imp::*;
