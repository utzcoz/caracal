use core::ffi::{c_char, CStr};
use core::mem;
use core::ptr;
use libc::{
    dlclose, dlopen, dlsym, shmat, shmctl, shmdt, shmget, IPC_CREAT, IPC_PRIVATE, IPC_RMID,
    RTLD_LAZY,
};

fn main() {
    // 1. Test pthreads inside guest.
    let handle = std::thread::spawn(|| 42i32);
    let val = handle.join().expect("thread join failed");
    assert_eq!(val, 42);

    // 2. Test dynamic library loading (dlopen / dlsym) inside guest.
    unsafe {
        let libm = dlopen(c"libm.so.6".as_ptr(), RTLD_LAZY);
        assert!(!libm.is_null(), "dlopen libm.so.6 failed");
        let sym = dlsym(libm, c"sqrt".as_ptr());
        assert!(!sym.is_null(), "dlsym sqrt failed");
        let sqrt_fn: extern "C" fn(f64) -> f64 = mem::transmute(sym);
        let r = sqrt_fn(144.0);
        assert!(r > 11.99 && r < 12.01, "unexpected sqrt(144.0) = {r}");
        dlclose(libm);

        // 3. Test SysV shm through LD_PRELOAD shim.
        let shmid = shmget(IPC_PRIVATE, 4096, IPC_CREAT | 0o600);
        assert!(shmid >= 0x10000, "expected shmid >= 0x10000, got {shmid}");
        let p = shmat(shmid, ptr::null(), 0).cast::<c_char>();
        assert_ne!(p.cast::<libc::c_void>(), libc::MAP_FAILED);
        ptr::copy_nonoverlapping(c"compat-ok".as_ptr(), p, 10);
        assert_eq!(CStr::from_ptr(p).to_bytes(), b"compat-ok");
        assert_eq!(shmctl(shmid, IPC_RMID, ptr::null_mut()), 0);
        assert_eq!(shmdt(p.cast::<libc::c_void>()), 0);
    }

    println!("compat pthread+dlopen+shm PASS");
}
