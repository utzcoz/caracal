const LANDLOCK_CREATE_RULESET_VERSION: u32 = 1 << 0;

#[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
const SYS_LANDLOCK_CREATE_RULESET: libc::c_long = 444;

pub fn landlock_abi() -> i32 {
    #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
    {
        let abi = unsafe {
            libc::syscall(
                SYS_LANDLOCK_CREATE_RULESET,
                std::ptr::null::<libc::c_void>(),
                0usize,
                LANDLOCK_CREATE_RULESET_VERSION,
            )
        };
        if abi < 0 {
            0
        } else {
            abi as i32
        }
    }
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn landlock_abi_is_non_negative() {
        assert!(landlock_abi() >= 0);
    }
}
