use std::mem::size_of;

#[cfg(target_arch = "x86_64")]
#[allow(non_upper_case_globals)]
mod imp {
    use super::*;

    const NT_PRSTATUS: libc::c_int = 1;

    #[derive(Clone, Copy)]
    pub struct CaracalRegs {
        pub r: libc::user_regs_struct,
    }

    impl Default for CaracalRegs {
        fn default() -> Self {
            Self {
                // SAFETY: user_regs_struct is a plain-old-data C struct.
                r: unsafe { std::mem::zeroed() },
            }
        }
    }

    pub fn regs_get(pid: libc::pid_t, cr: &mut CaracalRegs) -> Result<(), i32> {
        let mut iov = libc::iovec {
            iov_base: (&mut cr.r as *mut libc::user_regs_struct).cast(),
            iov_len: size_of::<libc::user_regs_struct>(),
        };
        let rc = unsafe {
            libc::ptrace(
                libc::PTRACE_GETREGSET,
                pid,
                NT_PRSTATUS as usize as *mut libc::c_void,
                (&mut iov as *mut libc::iovec).cast::<libc::c_void>(),
            )
        };
        if rc != 0 {
            Err(-crate::mem_io::errno())
        } else {
            Ok(())
        }
    }

    pub fn regs_set(pid: libc::pid_t, cr: &CaracalRegs) -> Result<(), i32> {
        let iov = libc::iovec {
            iov_base: (&cr.r as *const libc::user_regs_struct).cast_mut().cast(),
            iov_len: size_of::<libc::user_regs_struct>(),
        };
        let rc = unsafe {
            libc::ptrace(
                libc::PTRACE_SETREGSET,
                pid,
                NT_PRSTATUS as usize as *mut libc::c_void,
                (&iov as *const libc::iovec)
                    .cast_mut()
                    .cast::<libc::c_void>(),
            )
        };
        if rc != 0 {
            Err(-crate::mem_io::errno())
        } else {
            Ok(())
        }
    }

    pub fn regs_get_nr(cr: &CaracalRegs) -> u64 {
        cr.r.orig_rax
    }

    pub fn regs_skip_syscall(pid: libc::pid_t, cr: &mut CaracalRegs) -> Result<(), i32> {
        cr.r.orig_rax = u64::MAX;
        regs_set(pid, cr)
    }

    pub fn regs_set_nr(cr: &mut CaracalRegs, nr: u64) {
        cr.r.orig_rax = nr;
        cr.r.rax = nr;
    }

    pub fn regs_rewind_syscall(cr: &mut CaracalRegs) {
        cr.r.rip = cr.r.rip.wrapping_sub(2); // syscall (0f 05)
    }

    pub fn regs_get_arg(cr: &CaracalRegs, idx: usize) -> u64 {
        match idx {
            0 => cr.r.rdi,
            1 => cr.r.rsi,
            2 => cr.r.rdx,
            3 => cr.r.r10,
            4 => cr.r.r8,
            5 => cr.r.r9,
            _ => 0,
        }
    }

    pub fn regs_set_arg(cr: &mut CaracalRegs, idx: usize, val: u64) {
        match idx {
            0 => cr.r.rdi = val,
            1 => cr.r.rsi = val,
            2 => cr.r.rdx = val,
            3 => cr.r.r10 = val,
            4 => cr.r.r8 = val,
            5 => cr.r.r9 = val,
            _ => {}
        }
    }

    pub fn regs_get_ret(cr: &CaracalRegs) -> i64 {
        cr.r.rax as i64
    }

    pub fn regs_set_ret(cr: &mut CaracalRegs, val: i64) {
        cr.r.rax = val as u64;
    }

    pub fn regs_get_sp(cr: &CaracalRegs) -> u64 {
        // Stay well below the 128-byte x86_64 SysV ABI red zone.
        cr.r.rsp.wrapping_sub(128)
    }
}

#[cfg(target_arch = "aarch64")]
mod imp {
    use super::*;

    const NT_PRSTATUS: libc::c_int = 1;
    const NT_ARM_SYSTEM_CALL: libc::c_int = 0x404;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct UserPtRegs {
        pub regs: [u64; 31],
        pub sp: u64,
        pub pc: u64,
        pub pstate: u64,
    }

    #[derive(Clone, Copy, Default)]
    pub struct CaracalRegs {
        pub r: UserPtRegs,
        pub pending_nr: i32,
        pub nr_dirty: bool,
    }

    pub fn regs_get(pid: libc::pid_t, cr: &mut CaracalRegs) -> Result<(), i32> {
        let mut iov = libc::iovec {
            iov_base: (&mut cr.r as *mut UserPtRegs).cast(),
            iov_len: size_of::<UserPtRegs>(),
        };
        let rc = unsafe {
            libc::ptrace(
                libc::PTRACE_GETREGSET,
                pid,
                NT_PRSTATUS as usize as *mut libc::c_void,
                (&mut iov as *mut libc::iovec).cast::<libc::c_void>(),
            )
        };
        if rc != 0 {
            return Err(-crate::mem_io::errno());
        }
        cr.pending_nr = cr.r.regs[8] as i32;
        cr.nr_dirty = false;
        Ok(())
    }

    pub fn regs_set(pid: libc::pid_t, cr: &CaracalRegs) -> Result<(), i32> {
        let iov = libc::iovec {
            iov_base: (&cr.r as *const UserPtRegs).cast_mut().cast(),
            iov_len: size_of::<UserPtRegs>(),
        };
        let rc = unsafe {
            libc::ptrace(
                libc::PTRACE_SETREGSET,
                pid,
                NT_PRSTATUS as usize as *mut libc::c_void,
                (&iov as *const libc::iovec)
                    .cast_mut()
                    .cast::<libc::c_void>(),
            )
        };
        if rc != 0 {
            return Err(-crate::mem_io::errno());
        }
        if cr.nr_dirty {
            let nr = cr.pending_nr;
            let siov = libc::iovec {
                iov_base: (&nr as *const i32).cast_mut().cast(),
                iov_len: size_of::<i32>(),
            };
            let src = unsafe {
                libc::ptrace(
                    libc::PTRACE_SETREGSET,
                    pid,
                    NT_ARM_SYSTEM_CALL as usize as *mut libc::c_void,
                    (&siov as *const libc::iovec)
                        .cast_mut()
                        .cast::<libc::c_void>(),
                )
            };
            if src != 0 {
                return Err(-crate::mem_io::errno());
            }
        }
        Ok(())
    }

    pub fn regs_get_nr(cr: &CaracalRegs) -> u64 {
        cr.r.regs[8]
    }

    pub fn regs_skip_syscall(pid: libc::pid_t, cr: &mut CaracalRegs) -> Result<(), i32> {
        cr.pending_nr = -1;
        cr.nr_dirty = true;
        regs_set(pid, cr)
    }

    pub fn regs_set_nr(cr: &mut CaracalRegs, nr: u64) {
        cr.r.regs[8] = nr;
        cr.pending_nr = nr as i32;
        cr.nr_dirty = true;
    }

    pub fn regs_rewind_syscall(cr: &mut CaracalRegs) {
        cr.r.pc = cr.r.pc.wrapping_sub(4); // svc #0
    }

    pub fn regs_get_arg(cr: &CaracalRegs, idx: usize) -> u64 {
        if idx <= 5 {
            cr.r.regs[idx]
        } else {
            0
        }
    }

    pub fn regs_set_arg(cr: &mut CaracalRegs, idx: usize, val: u64) {
        if idx <= 5 {
            cr.r.regs[idx] = val;
        }
    }

    pub fn regs_get_ret(cr: &CaracalRegs) -> i64 {
        cr.r.regs[0] as i64
    }

    pub fn regs_set_ret(cr: &mut CaracalRegs, val: i64) {
        cr.r.regs[0] = val as u64;
    }

    pub fn regs_get_sp(cr: &CaracalRegs) -> u64 {
        cr.r.sp
    }
}

#[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
compile_error!("Unsupported architecture: caracal-tracebox supports x86_64 and aarch64 only");

pub use imp::*;
