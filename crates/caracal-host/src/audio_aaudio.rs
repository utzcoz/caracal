use std::cell::UnsafeCell;
use std::os::unix::io::RawFd;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;
use std::thread::{self, JoinHandle};
use std::time::Duration;

#[cfg(target_os = "android")]
use caracal_proto::{AUDIO_BYTES_PER_FRAME, AUDIO_CHANNELS, AUDIO_RATE};

use crate::broker::{accept_peer, listen_unix};
use crate::{log_info, log_warn};

// Power-of-two ring buffer: 65536 B (~341 ms at 48 kHz stereo s16le).
const RING_SIZE: usize = 65_536;
const RING_MASK: usize = RING_SIZE - 1;

// Exact 1 kHz sine wave at 48 kHz (48 samples/cycle, peak amplitude 16000).
const K_SINE_1KHZ_48: [i16; 48] = [
    0, 2088, 4141, 6123, 8000, 9740, 11314, 12694, 13856, 14782, 15455, 15863, 16000, 15863, 15455,
    14782, 13856, 12694, 11314, 9740, 8000, 6123, 4141, 2088, 0, -2088, -4141, -6123, -8000, -9740,
    -11314, -12694, -13856, -14782, -15455, -15863, -16000, -15863, -15455, -14782, -13856, -12694,
    -11314, -9740, -8000, -6123, -4141, -2088,
];

struct SpscRing {
    buf: UnsafeCell<[u8; RING_SIZE]>,
    read_pos: AtomicU32,
    write_pos: AtomicU32,
}

unsafe impl Sync for SpscRing {}
unsafe impl Send for SpscRing {}

impl SpscRing {
    const fn new() -> Self {
        Self {
            buf: UnsafeCell::new([0u8; RING_SIZE]),
            read_pos: AtomicU32::new(0),
            write_pos: AtomicU32::new(0),
        }
    }

    #[inline]
    fn reset(&self) {
        self.read_pos.store(0, Ordering::Release);
        self.write_pos.store(0, Ordering::Release);
    }

    #[inline]
    fn write(&self, src: &[u8]) -> usize {
        let wp = self.write_pos.load(Ordering::Relaxed);
        let rp = self.read_pos.load(Ordering::Acquire);
        let used = wp.wrapping_sub(rp) as usize;
        let avail = RING_SIZE.saturating_sub(used);
        let to_write = src.len().min(avail);
        if to_write == 0 {
            return 0;
        }

        let idx = (wp as usize) & RING_MASK;
        let first = (RING_SIZE - idx).min(to_write);
        let buf_ptr = self.buf.get().cast::<u8>();
        unsafe {
            ptr::copy_nonoverlapping(src.as_ptr(), buf_ptr.add(idx), first);
            if to_write > first {
                ptr::copy_nonoverlapping(src.as_ptr().add(first), buf_ptr, to_write - first);
            }
        }
        self.write_pos
            .store(wp.wrapping_add(to_write as u32), Ordering::Release);
        to_write
    }

    #[inline]
    fn read(&self, dst: &mut [u8]) -> usize {
        let rp = self.read_pos.load(Ordering::Relaxed);
        let wp = self.write_pos.load(Ordering::Acquire);
        let avail = wp.wrapping_sub(rp) as usize;
        let to_read = dst.len().min(avail);
        if to_read == 0 {
            return 0;
        }

        let idx = (rp as usize) & RING_MASK;
        let first = (RING_SIZE - idx).min(to_read);
        let buf_ptr = self.buf.get().cast::<u8>();
        unsafe {
            ptr::copy_nonoverlapping(buf_ptr.add(idx), dst.as_mut_ptr(), first);
            if to_read > first {
                ptr::copy_nonoverlapping(buf_ptr, dst.as_mut_ptr().add(first), to_read - first);
            }
        }
        self.read_pos
            .store(rp.wrapping_add(to_read as u32), Ordering::Release);
        to_read
    }
}

// Minimal AAudio FFI matching Android NDK <aaudio/AAudio.h>.
#[cfg(target_os = "android")]
#[repr(C)]
struct AAudioStreamBuilder {
    _private: [u8; 0],
}

#[repr(C)]
struct AAudioStream {
    _private: [u8; 0],
}

#[cfg(target_os = "android")]
type AAudioResult = i32;
type AAudioDirection = i32;
#[cfg(target_os = "android")]
type AAudioDataCallbackResult = i32;

#[cfg(target_os = "android")]
const AAUDIO_OK: AAudioResult = 0;
const AAUDIO_DIRECTION_OUTPUT: AAudioDirection = 0;
const AAUDIO_DIRECTION_INPUT: AAudioDirection = 1;
#[cfg(target_os = "android")]
const AAUDIO_FORMAT_PCM_I16: i32 = 1;
#[cfg(target_os = "android")]
const AAUDIO_SHARING_MODE_SHARED: i32 = 1;
#[cfg(target_os = "android")]
const AAUDIO_PERFORMANCE_MODE_LOW_LATENCY: i32 = 12;
#[cfg(target_os = "android")]
const AAUDIO_CALLBACK_RESULT_CONTINUE: AAudioDataCallbackResult = 0;

#[cfg(target_os = "android")]
type AAudioStreamDataCallback = unsafe extern "C" fn(
    stream: *mut AAudioStream,
    user_data: *mut libc::c_void,
    audio_data: *mut libc::c_void,
    num_frames: i32,
) -> AAudioDataCallbackResult;

#[cfg(target_os = "android")]
type AAudioStreamErrorCallback = unsafe extern "C" fn(
    stream: *mut AAudioStream,
    user_data: *mut libc::c_void,
    error: AAudioResult,
);

#[cfg(target_os = "android")]
#[link(name = "aaudio")]
extern "C" {
    fn AAudio_createStreamBuilder(builder: *mut *mut AAudioStreamBuilder) -> AAudioResult;
    fn AAudioStreamBuilder_delete(builder: *mut AAudioStreamBuilder) -> AAudioResult;
    fn AAudioStreamBuilder_setDirection(
        builder: *mut AAudioStreamBuilder,
        direction: AAudioDirection,
    );
    fn AAudioStreamBuilder_setFormat(builder: *mut AAudioStreamBuilder, format: i32);
    fn AAudioStreamBuilder_setChannelCount(builder: *mut AAudioStreamBuilder, channel_count: i32);
    fn AAudioStreamBuilder_setSampleRate(builder: *mut AAudioStreamBuilder, sample_rate: i32);
    fn AAudioStreamBuilder_setSharingMode(builder: *mut AAudioStreamBuilder, sharing_mode: i32);
    fn AAudioStreamBuilder_setPerformanceMode(builder: *mut AAudioStreamBuilder, mode: i32);
    fn AAudioStreamBuilder_setDataCallback(
        builder: *mut AAudioStreamBuilder,
        callback: AAudioStreamDataCallback,
        user_data: *mut libc::c_void,
    );
    fn AAudioStreamBuilder_setErrorCallback(
        builder: *mut AAudioStreamBuilder,
        callback: AAudioStreamErrorCallback,
        user_data: *mut libc::c_void,
    );
    fn AAudioStreamBuilder_openStream(
        builder: *mut AAudioStreamBuilder,
        stream: *mut *mut AAudioStream,
    ) -> AAudioResult;
    fn AAudioStream_requestStart(stream: *mut AAudioStream) -> AAudioResult;
    fn AAudioStream_requestStop(stream: *mut AAudioStream) -> AAudioResult;
    fn AAudioStream_close(stream: *mut AAudioStream) -> AAudioResult;
}

struct AudioState {
    out_listen_fd: RawFd,
    in_listen_fd: RawFd,
    out_thread: Option<JoinHandle<()>>,
    in_thread: Option<JoinHandle<()>>,
}

impl AudioState {
    const fn new() -> Self {
        Self {
            out_listen_fd: -1,
            in_listen_fd: -1,
            out_thread: None,
            in_thread: None,
        }
    }
}

static AUDIO_LOCK: Mutex<AudioState> = Mutex::new(AudioState::new());
static AUDIO_RUNNING: AtomicBool = AtomicBool::new(false);
static OUT_RING: SpscRing = SpscRing::new();
static IN_RING: SpscRing = SpscRing::new();
static OUT_NEED_REOPEN: AtomicBool = AtomicBool::new(false);
static IN_NEED_REOPEN: AtomicBool = AtomicBool::new(false);

fn lock_unpoison<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[inline]
fn last_errno() -> i32 {
    std::io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::EIO)
}

#[cfg(target_os = "android")]
unsafe extern "C" fn out_data_cb(
    _stream: *mut AAudioStream,
    _user_data: *mut libc::c_void,
    audio_data: *mut libc::c_void,
    num_frames: i32,
) -> AAudioDataCallbackResult {
    if num_frames <= 0 || audio_data.is_null() {
        return AAUDIO_CALLBACK_RESULT_CONTINUE;
    }
    let want = (num_frames as usize) * (AUDIO_BYTES_PER_FRAME as usize);
    let dst = core::slice::from_raw_parts_mut(audio_data.cast::<u8>(), want);
    let got = OUT_RING.read(dst);
    if got < want {
        dst[got..].fill(0);
    }
    AAUDIO_CALLBACK_RESULT_CONTINUE
}

#[cfg(target_os = "android")]
unsafe extern "C" fn out_error_cb(
    _stream: *mut AAudioStream,
    _user_data: *mut libc::c_void,
    error: AAudioResult,
) {
    log_warn(&format!(
        "CaracalAudio: AAudio output stream error={error}, scheduling reopen"
    ));
    OUT_NEED_REOPEN.store(true, Ordering::Release);
}

#[cfg(target_os = "android")]
unsafe extern "C" fn in_data_cb(
    _stream: *mut AAudioStream,
    _user_data: *mut libc::c_void,
    audio_data: *mut libc::c_void,
    num_frames: i32,
) -> AAudioDataCallbackResult {
    if num_frames <= 0 || audio_data.is_null() {
        return AAUDIO_CALLBACK_RESULT_CONTINUE;
    }
    let bytes = (num_frames as usize) * (AUDIO_BYTES_PER_FRAME as usize);
    let src = core::slice::from_raw_parts(audio_data.cast::<u8>(), bytes);
    let _ = IN_RING.write(src);
    AAUDIO_CALLBACK_RESULT_CONTINUE
}

#[cfg(target_os = "android")]
unsafe extern "C" fn in_error_cb(
    _stream: *mut AAudioStream,
    _user_data: *mut libc::c_void,
    error: AAudioResult,
) {
    log_warn(&format!(
        "CaracalAudio: AAudio input stream error={error}, scheduling reopen"
    ));
    IN_NEED_REOPEN.store(true, Ordering::Release);
}

#[cfg(target_os = "android")]
fn open_aaudio_stream(
    dir: AAudioDirection,
    data_cb: AAudioStreamDataCallback,
    error_cb: AAudioStreamErrorCallback,
) -> *mut AAudioStream {
    let mut builder: *mut AAudioStreamBuilder = ptr::null_mut();
    let res = unsafe { AAudio_createStreamBuilder(&mut builder) };
    if res != AAUDIO_OK || builder.is_null() {
        log_warn(&format!(
            "CaracalAudio: AAudio_createStreamBuilder failed: {res}"
        ));
        return ptr::null_mut();
    }

    unsafe {
        AAudioStreamBuilder_setDirection(builder, dir);
        AAudioStreamBuilder_setFormat(builder, AAUDIO_FORMAT_PCM_I16);
        AAudioStreamBuilder_setChannelCount(builder, AUDIO_CHANNELS as i32);
        AAudioStreamBuilder_setSampleRate(builder, AUDIO_RATE as i32);
        AAudioStreamBuilder_setSharingMode(builder, AAUDIO_SHARING_MODE_SHARED);
        AAudioStreamBuilder_setPerformanceMode(builder, AAUDIO_PERFORMANCE_MODE_LOW_LATENCY);
        AAudioStreamBuilder_setDataCallback(builder, data_cb, ptr::null_mut());
        AAudioStreamBuilder_setErrorCallback(builder, error_cb, ptr::null_mut());
    }

    let mut stream: *mut AAudioStream = ptr::null_mut();
    let res = unsafe { AAudioStreamBuilder_openStream(builder, &mut stream) };
    unsafe {
        AAudioStreamBuilder_delete(builder);
    }
    if res != AAUDIO_OK || stream.is_null() {
        log_warn(&format!(
            "CaracalAudio: AAudio openStream(dir={dir}) failed: {res}"
        ));
        return ptr::null_mut();
    }

    let res = unsafe { AAudioStream_requestStart(stream) };
    if res != AAUDIO_OK {
        log_warn(&format!(
            "CaracalAudio: AAudio requestStart(dir={dir}) failed: {res}"
        ));
        unsafe {
            AAudioStream_close(stream);
        }
        return ptr::null_mut();
    }
    stream
}

#[cfg(target_os = "android")]
fn close_aaudio_stream(stream: &mut *mut AAudioStream) {
    if !stream.is_null() {
        unsafe {
            let _ = AAudioStream_requestStop(*stream);
            let _ = AAudioStream_close(*stream);
        }
        *stream = ptr::null_mut();
    }
}

#[cfg(not(target_os = "android"))]
fn open_aaudio_stream(_dir: AAudioDirection, _is_output: bool) -> *mut AAudioStream {
    ptr::null_mut()
}

#[cfg(not(target_os = "android"))]
fn close_aaudio_stream(_stream: &mut *mut AAudioStream) {}

fn open_output_stream() -> *mut AAudioStream {
    #[cfg(target_os = "android")]
    {
        open_aaudio_stream(AAUDIO_DIRECTION_OUTPUT, out_data_cb, out_error_cb)
    }
    #[cfg(not(target_os = "android"))]
    {
        open_aaudio_stream(AAUDIO_DIRECTION_OUTPUT, true)
    }
}

fn open_input_stream() -> *mut AAudioStream {
    #[cfg(target_os = "android")]
    {
        open_aaudio_stream(AAUDIO_DIRECTION_INPUT, in_data_cb, in_error_cb)
    }
    #[cfg(not(target_os = "android"))]
    {
        open_aaudio_stream(AAUDIO_DIRECTION_INPUT, false)
    }
}

fn send_all_nosig(fd: RawFd, buf: &[u8]) -> Result<(), i32> {
    let mut sent = 0usize;
    while sent < buf.len() {
        let n = unsafe {
            libc::send(
                fd,
                buf.as_ptr().add(sent).cast(),
                buf.len() - sent,
                libc::MSG_NOSIGNAL,
            )
        };
        if n < 0 {
            let err = last_errno();
            if err == libc::EINTR {
                continue;
            }
            return Err(-err);
        }
        if n == 0 {
            return Err(-libc::EPIPE);
        }
        sent += n as usize;
    }
    Ok(())
}

fn audio_out_thread_fn(listen_fd: RawFd) {
    log_info("CaracalAudio: audio_out.sock thread started");

    while AUDIO_RUNNING.load(Ordering::Acquire) {
        let Ok(cfd) = accept_peer(listen_fd, &AUDIO_RUNNING) else {
            if !AUDIO_RUNNING.load(Ordering::Acquire) {
                break;
            }
            thread::sleep(Duration::from_millis(50));
            continue;
        };

        OUT_RING.reset();
        OUT_NEED_REOPEN.store(false, Ordering::Release);
        let mut stream = open_output_stream();
        let status = if stream.is_null() {
            "unavailable"
        } else {
            "ok"
        };
        log_info(&format!(
            "CaracalAudio: audio_out.sock connected fd={cfd} aaudio={status}"
        ));

        let mut buf = [0u8; 1920]; // 10 ms at 48 kHz stereo s16le
        while AUDIO_RUNNING.load(Ordering::Acquire) {
            if OUT_NEED_REOPEN.swap(false, Ordering::AcqRel) {
                close_aaudio_stream(&mut stream);
                stream = open_output_stream();
            }

            let mut pfd = libc::pollfd {
                fd: cfd,
                events: libc::POLLIN,
                revents: 0,
            };
            let pr = unsafe { libc::poll(&mut pfd, 1, 100) };
            if pr < 0 {
                if last_errno() == libc::EINTR {
                    continue;
                }
                break;
            }
            if pr == 0 {
                continue;
            }

            let n = unsafe { libc::recv(cfd, buf.as_mut_ptr().cast(), buf.len(), 0) };
            if n < 0 {
                let err = last_errno();
                if err == libc::EINTR || err == libc::EAGAIN || err == libc::EWOULDBLOCK {
                    continue;
                }
                break;
            }
            if n == 0 {
                break;
            }

            if !stream.is_null() {
                let total = n as usize;
                let mut off = 0usize;
                let mut spins = 0u32;
                while off < total && AUDIO_RUNNING.load(Ordering::Acquire) {
                    off += OUT_RING.write(&buf[off..total]);
                    if off < total {
                        spins += 1;
                        if spins > 50 {
                            break; // Drop excess rather than stall client.
                        }
                        thread::sleep(Duration::from_millis(1));
                    }
                }
            }
        }

        close_aaudio_stream(&mut stream);
        unsafe {
            libc::close(cfd);
        }
        log_info("CaracalAudio: audio_out.sock disconnected");
    }

    log_info("CaracalAudio: audio_out.sock thread exiting");
}

fn audio_in_thread_fn(listen_fd: RawFd) {
    log_info("CaracalAudio: audio_in.sock thread started");

    while AUDIO_RUNNING.load(Ordering::Acquire) {
        let Ok(cfd) = accept_peer(listen_fd, &AUDIO_RUNNING) else {
            if !AUDIO_RUNNING.load(Ordering::Acquire) {
                break;
            }
            thread::sleep(Duration::from_millis(50));
            continue;
        };

        IN_RING.reset();
        IN_NEED_REOPEN.store(false, Ordering::Release);
        let mut stream = open_input_stream();
        let mut synthetic = stream.is_null();
        if synthetic {
            log_info(&format!(
                "CaracalAudio: audio_in.sock connected fd={cfd} using synthetic 1 kHz sine fallback"
            ));
        } else {
            log_info(&format!(
                "CaracalAudio: audio_in.sock connected fd={cfd} using AAudio capture"
            ));
        }

        let mut phase = 0usize;
        let mut chunk = [0u8; 1920]; // 480 frames = 10 ms at 48 kHz stereo s16le

        while AUDIO_RUNNING.load(Ordering::Acquire) {
            if !synthetic && IN_NEED_REOPEN.swap(false, Ordering::AcqRel) {
                close_aaudio_stream(&mut stream);
                stream = open_input_stream();
                if stream.is_null() {
                    log_warn(
                        "CaracalAudio: AAudio capture reopen failed, switching to synthetic 1 kHz sine",
                    );
                    synthetic = true;
                }
            }

            if synthetic {
                for i in 0..480 {
                    let s = K_SINE_1KHZ_48[phase];
                    phase = (phase + 1) % 48;
                    let le = s.to_le_bytes();
                    let off = i * 4;
                    chunk[off..off + 2].copy_from_slice(&le);
                    chunk[off + 2..off + 4].copy_from_slice(&le);
                }
                if send_all_nosig(cfd, &chunk).is_err() {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            } else {
                let got = IN_RING.read(&mut chunk);
                if got > 0 {
                    if send_all_nosig(cfd, &chunk[..got]).is_err() {
                        break;
                    }
                } else {
                    thread::sleep(Duration::from_millis(5));
                }
            }
        }

        close_aaudio_stream(&mut stream);
        unsafe {
            libc::close(cfd);
        }
        log_info("CaracalAudio: audio_in.sock disconnected");
    }

    log_info("CaracalAudio: audio_in.sock thread exiting");
}

pub fn audio_start(session_dir: &str) -> i32 {
    if session_dir.is_empty() {
        return -libc::EINVAL;
    }

    let mut state = lock_unpoison(&AUDIO_LOCK);
    if AUDIO_RUNNING.load(Ordering::Acquire) {
        return -libc::EALREADY;
    }

    let out_fd = match listen_unix(session_dir, "audio_out.sock") {
        Ok(fd) => fd,
        Err(rc) => return rc,
    };
    let in_fd = match listen_unix(session_dir, "audio_in.sock") {
        Ok(fd) => fd,
        Err(rc) => {
            unsafe {
                libc::close(out_fd);
            }
            return rc;
        }
    };

    state.out_listen_fd = out_fd;
    state.in_listen_fd = in_fd;
    AUDIO_RUNNING.store(true, Ordering::Release);

    let out_join = thread::Builder::new()
        .name("caracal-audio-out".into())
        .spawn(move || audio_out_thread_fn(out_fd));
    let in_join = thread::Builder::new()
        .name("caracal-audio-in".into())
        .spawn(move || audio_in_thread_fn(in_fd));

    match (out_join, in_join) {
        (Ok(oj), Ok(ij)) => {
            state.out_thread = Some(oj);
            state.in_thread = Some(ij);
            log_info(&format!("CaracalAudio: audio started on {session_dir}"));
            0
        }
        (oj, ij) => {
            AUDIO_RUNNING.store(false, Ordering::Release);
            unsafe {
                libc::shutdown(out_fd, libc::SHUT_RDWR);
                libc::shutdown(in_fd, libc::SHUT_RDWR);
            }
            if let Ok(j) = oj {
                let _ = j.join();
            }
            if let Ok(j) = ij {
                let _ = j.join();
            }
            unsafe {
                libc::close(out_fd);
                libc::close(in_fd);
            }
            state.out_listen_fd = -1;
            state.in_listen_fd = -1;
            -libc::EAGAIN
        }
    }
}

pub fn audio_stop() {
    let (out_fd, in_fd, oj, ij) = {
        let mut state = lock_unpoison(&AUDIO_LOCK);
        if !AUDIO_RUNNING.load(Ordering::Acquire) {
            return;
        }
        AUDIO_RUNNING.store(false, Ordering::Release);
        let o = state.out_listen_fd;
        let i = state.in_listen_fd;
        if o >= 0 {
            unsafe {
                libc::shutdown(o, libc::SHUT_RDWR);
            }
        }
        if i >= 0 {
            unsafe {
                libc::shutdown(i, libc::SHUT_RDWR);
            }
        }
        let oj = state.out_thread.take();
        let ij = state.in_thread.take();
        state.out_listen_fd = -1;
        state.in_listen_fd = -1;
        (o, i, oj, ij)
    };

    if let Some(j) = oj {
        let _ = j.join();
    }
    if let Some(j) = ij {
        let _ = j.join();
    }
    if out_fd >= 0 {
        unsafe {
            libc::close(out_fd);
        }
    }
    if in_fd >= 0 {
        unsafe {
            libc::close(in_fd);
        }
    }
    log_info("CaracalAudio: audio stopped");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spsc_ring_wraparound() {
        let ring = SpscRing::new();
        let chunk = vec![0xABu8; 40_000];
        assert_eq!(ring.write(&chunk), 40_000);
        let mut out = vec![0u8; 30_000];
        assert_eq!(ring.read(&mut out), 30_000);
        assert!(out.iter().all(|&b| b == 0xAB));

        // Now wrap around the 65536-byte boundary.
        let chunk2 = vec![0xCDu8; 50_000];
        assert_eq!(ring.write(&chunk2), 50_000);
        let mut out2 = vec![0u8; 60_000];
        assert_eq!(ring.read(&mut out2), 60_000);
        assert!(out2[..10_000].iter().all(|&b| b == 0xAB));
        assert!(out2[10_000..].iter().all(|&b| b == 0xCD));
        assert_eq!(ring.read(&mut out2), 0);
    }

    #[test]
    fn sine_lut_shape() {
        assert_eq!(K_SINE_1KHZ_48[0], 0);
        assert_eq!(K_SINE_1KHZ_48[12], 16_000);
        assert_eq!(K_SINE_1KHZ_48[24], 0);
        assert_eq!(K_SINE_1KHZ_48[36], -16_000);
    }

    #[test]
    fn spsc_ring_backpressure_empty_and_reset() {
        let ring = SpscRing::new();
        let mut empty = [0u8; 64];
        assert_eq!(ring.read(&mut empty), 0);
        assert_eq!(ring.write(&[]), 0);
        assert_eq!(ring.read(&mut []), 0);

        // Fill to capacity; extra write must return 0.
        let full = vec![0x5Au8; RING_SIZE + 1024];
        assert_eq!(ring.write(&full), RING_SIZE);
        assert_eq!(ring.write(&[1, 2, 3]), 0);

        // Reset discards buffered bytes.
        ring.reset();
        assert_eq!(ring.read(&mut empty), 0);

        // Repeated small wraparounds preserve exact FIFO order.
        let mut out = [0u8; 3000];
        for i in 0u8..40 {
            let chunk = vec![i; 3000];
            assert_eq!(ring.write(&chunk), 3000);
            assert_eq!(ring.read(&mut out), 3000);
            assert!(out.iter().all(|&b| b == i));
        }
    }

    #[test]
    fn audio_in_sock_streams_synthetic_sine_pcm() {
        use std::ffi::CString;
        use std::mem::{size_of, zeroed};

        let dir = format!(
            "/tmp/caracal-audio-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(audio_start(&dir), 0);

        let sock_path = format!("{dir}/audio_in.sock");
        let cpath = CString::new(sock_path).unwrap();
        let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_CLOEXEC, 0) };
        assert!(fd >= 0);
        let mut addr: libc::sockaddr_un = unsafe { zeroed() };
        addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
        unsafe {
            ptr::copy_nonoverlapping(
                cpath.as_ptr(),
                addr.sun_path.as_mut_ptr(),
                cpath.as_bytes_with_nul().len(),
            );
            assert_eq!(
                libc::connect(
                    fd,
                    (&addr as *const libc::sockaddr_un).cast(),
                    size_of::<libc::sockaddr_un>() as libc::socklen_t
                ),
                0
            );
        }

        let mut buf = [0u8; 1920];
        let mut got = 0usize;
        while got < buf.len() {
            let n = unsafe { libc::recv(fd, buf[got..].as_mut_ptr().cast(), buf.len() - got, 0) };
            if n < 0 && last_errno() == libc::EINTR {
                continue;
            }
            assert!(n > 0);
            got += n as usize;
        }
        unsafe { libc::close(fd) };
        audio_stop();
        let _ = std::fs::remove_dir_all(&dir);

        for i in 0..480 {
            let expected = K_SINE_1KHZ_48[i % 48];
            let off = i * 4;
            let left = i16::from_le_bytes([buf[off], buf[off + 1]]);
            let right = i16::from_le_bytes([buf[off + 2], buf[off + 3]]);
            assert_eq!(left, expected);
            assert_eq!(right, expected);
        }
    }
}
