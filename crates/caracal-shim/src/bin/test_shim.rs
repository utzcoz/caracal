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

        // Verify SCM_CREDENTIALS sendmsg/recvmsg round-trip passes cleanly under LD_PRELOAD.
        let mut sv = [-1 as c_int; 2];
        assert_eq!(
            libc::socketpair(libc::AF_UNIX, libc::SOCK_STREAM, 0, sv.as_mut_ptr()),
            0
        );
        let enable: c_int = 1;
        assert_eq!(
            libc::setsockopt(
                sv[1],
                libc::SOL_SOCKET,
                libc::SO_PASSCRED,
                (&enable as *const c_int).cast(),
                core::mem::size_of::<c_int>() as libc::socklen_t,
            ),
            0
        );
        let align = core::mem::size_of::<usize>();
        let hdr_sz = (core::mem::size_of::<libc::cmsghdr>() + align - 1) & !(align - 1);
        let data_sz = core::mem::size_of::<libc::ucred>();
        let ctrl_space = (hdr_sz + data_sz + align - 1) & !(align - 1);
        let mut tx_ctrl = vec![0usize; ctrl_space.div_ceil(align)];
        let tx_hdr = libc::cmsghdr {
            cmsg_len: (hdr_sz + data_sz) as _,
            cmsg_level: libc::SOL_SOCKET,
            cmsg_type: libc::SCM_CREDENTIALS,
        };
        let tx_cred = libc::ucred {
            pid: libc::getpid(),
            uid: libc::getuid(),
            gid: libc::getgid(),
        };
        ptr::write_unaligned(tx_ctrl.as_mut_ptr().cast::<libc::cmsghdr>(), tx_hdr);
        ptr::write_unaligned(
            tx_ctrl
                .as_mut_ptr()
                .cast::<u8>()
                .add(hdr_sz)
                .cast::<libc::ucred>(),
            tx_cred,
        );
        let mut tx_byte = [b'X'; 1];
        let mut tx_iov = libc::iovec {
            iov_base: tx_byte.as_mut_ptr().cast(),
            iov_len: 1,
        };
        let mut tx_msg: libc::msghdr = core::mem::zeroed();
        tx_msg.msg_iov = &mut tx_iov;
        tx_msg.msg_iovlen = 1;
        tx_msg.msg_control = tx_ctrl.as_mut_ptr().cast();
        tx_msg.msg_controllen = (hdr_sz + data_sz) as _;
        assert_eq!(libc::sendmsg(sv[0], &tx_msg, 0), 1);

        let mut rx_ctrl = vec![0usize; ctrl_space.div_ceil(align)];
        let mut rx_byte = [0u8; 1];
        let mut rx_iov = libc::iovec {
            iov_base: rx_byte.as_mut_ptr().cast(),
            iov_len: 1,
        };
        let mut rx_msg: libc::msghdr = core::mem::zeroed();
        rx_msg.msg_iov = &mut rx_iov;
        rx_msg.msg_iovlen = 1;
        rx_msg.msg_control = rx_ctrl.as_mut_ptr().cast();
        rx_msg.msg_controllen = ctrl_space as _;
        assert_eq!(libc::recvmsg(sv[1], &mut rx_msg, 0), 1);
        assert_eq!(rx_byte[0], b'X');
        let rx_cred = ptr::read_unaligned(
            rx_ctrl
                .as_ptr()
                .cast::<u8>()
                .add(hdr_sz)
                .cast::<libc::ucred>(),
        );
        assert_eq!(rx_cred.pid, libc::getpid());
        assert_eq!(rx_cred.uid, libc::getuid());
        assert_eq!(rx_cred.gid, libc::getgid());
        libc::close(sv[0]);
        libc::close(sv[1]);
    }

    println!("shim SysV IPC test PASS");
}
