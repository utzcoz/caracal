use core::ffi::{c_char, c_int, CStr};
use core::ptr;
use libc::{
    _exit, fork, sembuf, semctl, semget, semop, shmat, shmctl, shmdt, shmget, size_t, timespec,
    waitpid, EAGAIN, IPC_CREAT, IPC_NOWAIT, IPC_PRIVATE, IPC_RMID, WEXITSTATUS, WIFEXITED,
};

extern "C" {
    fn semtimedop(
        semid: c_int,
        sops: *mut sembuf,
        nsops: size_t,
        timeout: *const timespec,
    ) -> c_int;
}

const CMD_SETVAL: c_int = 16;

fn errno() -> c_int {
    unsafe { *libc::__errno_location() }
}

fn main() {
    unsafe {
        let shmid = shmget(IPC_PRIVATE, 4096, IPC_CREAT | 0o600);
        assert!(shmid >= 0x10000, "expected shmid >= 0x10000, got {shmid}");

        let p = shmat(shmid, ptr::null(), 0).cast::<c_char>();
        assert_ne!(p.cast::<libc::c_void>(), libc::MAP_FAILED);
        ptr::copy_nonoverlapping(c"parent".as_ptr(), p, 7);

        let semid = semget(IPC_PRIVATE, 1, IPC_CREAT | 0o600);
        assert!(semid >= 0x20000, "expected semid >= 0x20000, got {semid}");
        assert_eq!(semctl(semid, 0, CMD_SETVAL, 0usize), 0);

        let mut op_wait_nb = sembuf {
            sem_num: 0,
            sem_op: -1,
            sem_flg: IPC_NOWAIT as i16,
        };
        assert_eq!(semop(semid, &mut op_wait_nb, 1), -1);
        assert_eq!(errno(), EAGAIN);

        let ts = timespec {
            tv_sec: 0,
            tv_nsec: 50_000_000,
        };
        let mut op_wait = sembuf {
            sem_num: 0,
            sem_op: -1,
            sem_flg: 0,
        };
        assert_eq!(semtimedop(semid, &mut op_wait, 1, &ts), -1);
        assert_eq!(errno(), EAGAIN);

        let pid = fork();
        assert!(pid >= 0);
        if pid == 0 {
            assert_eq!(CStr::from_ptr(p).to_bytes(), b"parent");
            ptr::copy_nonoverlapping(c"child-ok".as_ptr(), p, 9);
            let mut op_post = sembuf {
                sem_num: 0,
                sem_op: 1,
                sem_flg: 0,
            };
            assert_eq!(semop(semid, &mut op_post, 1), 0);
            _exit(0);
        }

        assert_eq!(semop(semid, &mut op_wait, 1), 0);
        assert_eq!(CStr::from_ptr(p).to_bytes(), b"child-ok");

        let mut status: c_int = 0;
        assert_eq!(waitpid(pid, &mut status, 0), pid);
        assert!(WIFEXITED(status) && WEXITSTATUS(status) == 0);

        assert_eq!(shmctl(shmid, IPC_RMID, ptr::null_mut()), 0);
        assert_eq!(shmdt(p.cast::<libc::c_void>()), 0);
        assert_eq!(semctl(semid, 0, IPC_RMID), 0);
    }

    println!("shim SysV IPC test PASS");
}
