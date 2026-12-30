#![allow(clippy::missing_safety_doc)]

mod audio_aaudio;
mod bridges;
mod broker;
mod gl_presenter;
mod surface_control;
mod upscaler;

use std::ffi::{CStr, CString};
use std::mem::{size_of, zeroed};
use std::ptr;
use std::sync::Mutex;

use broker::{
    broker_get_present_mode, broker_get_window_content_size, broker_get_window_count,
    broker_get_window_stats, broker_is_ctrl_connected, broker_is_upscale_enabled,
    broker_send_activate, broker_send_clipboard, broker_send_display_metrics, broker_send_dnd_drop,
    broker_send_ime_commit, broker_send_ime_delete_surrounding, broker_send_ime_preedit,
    broker_send_input, broker_send_resize, broker_set_frame_upscaler, broker_set_upscale_enabled,
    broker_set_window_output_size, broker_set_window_surface, broker_start, broker_stop,
    ANativeWindow_fromSurface, ANativeWindow_release, BrokerCallbacks, CTRL_MAX_MIME_BYTES,
};
use caracal_proto::{CtrlDisplayMetrics, CTRL_MAX_CLIP_BYTES};

// ============================================================================
// Android logcat helper (links liblog only on target_os = "android")
// ============================================================================

#[cfg(target_os = "android")]
const ANDROID_LOG_INFO: libc::c_int = 4;
#[cfg(target_os = "android")]
const ANDROID_LOG_WARN: libc::c_int = 5;
#[cfg(target_os = "android")]
const ANDROID_LOG_ERROR: libc::c_int = 6;

#[cfg(target_os = "android")]
#[link(name = "log")]
extern "C" {
    fn __android_log_write(
        prio: libc::c_int,
        tag: *const libc::c_char,
        text: *const libc::c_char,
    ) -> libc::c_int;
}

#[cfg(target_os = "android")]
fn log_write(prio: libc::c_int, msg: &str) {
    if let Ok(c_msg) = CString::new(msg.replace('\0', " ")) {
        unsafe {
            __android_log_write(prio, c"CaracalHost".as_ptr(), c_msg.as_ptr());
        }
    }
}

#[inline]
pub(crate) fn log_info(msg: &str) {
    #[cfg(target_os = "android")]
    log_write(ANDROID_LOG_INFO, msg);
    #[cfg(not(target_os = "android"))]
    let _ = msg;
}

#[inline]
pub(crate) fn log_warn(msg: &str) {
    #[cfg(target_os = "android")]
    log_write(ANDROID_LOG_WARN, msg);
    #[cfg(not(target_os = "android"))]
    let _ = msg;
}

#[inline]
pub(crate) fn log_error(msg: &str) {
    #[cfg(target_os = "android")]
    log_write(ANDROID_LOG_ERROR, msg);
    #[cfg(not(target_os = "android"))]
    let _ = msg;
}

// ============================================================================
// Minimal JNI FFI types & vtable helpers (exact NDK 28 jni.h slot indices)
// ============================================================================

pub type JBoolean = u8;
pub type JInt = i32;
pub type JLong = i64;
pub type JSize = JInt;
pub type JObject = *mut libc::c_void;
pub type JClass = JObject;
pub type JString = JObject;
pub type JObjectArray = JObject;
pub type JByteArray = JObject;
pub type JIntArray = JObject;
pub type JMethodId = *mut libc::c_void;

const JNI_FALSE: JBoolean = 0;
const JNI_TRUE: JBoolean = 1;
const JNI_VERSION_1_6: JInt = 0x0001_0006;
const JNI_OK: JInt = 0;
const JNI_EDETACHED: JInt = -2;

#[repr(C)]
#[derive(Copy, Clone)]
pub union JValue {
    pub z: JBoolean,
    pub i: JInt,
    pub j: JLong,
    pub l: JObject,
}

const _: () = assert!(size_of::<JValue>() == 8);

/// C `JNIEnv` is a pointer to a pointer to the `JNINativeInterface` table.
pub type JNIEnv = *const *const libc::c_void;
/// C `JavaVM` is a pointer to a pointer to the `JNIInvokeInterface` table.
pub type JavaVM = *const *const libc::c_void;

// Exact indices verified against NDK 28.2.13676358 sysroot/usr/include/jni.h.
const JNI_ENV_EXCEPTION_CLEAR: usize = 17;
const JNI_ENV_NEW_GLOBAL_REF: usize = 21;
const JNI_ENV_DELETE_GLOBAL_REF: usize = 22;
const JNI_ENV_DELETE_LOCAL_REF: usize = 23;
const JNI_ENV_GET_OBJECT_CLASS: usize = 31;
const JNI_ENV_GET_METHOD_ID: usize = 33;
const JNI_ENV_CALL_OBJECT_METHOD_A: usize = 36;
const JNI_ENV_CALL_BOOLEAN_METHOD_A: usize = 39;
const JNI_ENV_CALL_VOID_METHOD_A: usize = 63;
const JNI_ENV_NEW_STRING_UTF: usize = 167;
const JNI_ENV_GET_STRING_UTF_CHARS: usize = 169;
const JNI_ENV_RELEASE_STRING_UTF_CHARS: usize = 170;
const JNI_ENV_GET_ARRAY_LENGTH: usize = 171;
const JNI_ENV_NEW_OBJECT_ARRAY: usize = 172;
const JNI_ENV_GET_OBJECT_ARRAY_ELEMENT: usize = 173;
const JNI_ENV_SET_OBJECT_ARRAY_ELEMENT: usize = 174;
const JNI_ENV_FIND_CLASS: usize = 6;
const JNI_ENV_NEW_BYTE_ARRAY: usize = 176;
const JNI_ENV_NEW_INT_ARRAY: usize = 179;
const JNI_ENV_GET_BYTE_ARRAY_REGION: usize = 200;
const JNI_ENV_SET_BYTE_ARRAY_REGION: usize = 208;
const JNI_ENV_SET_INT_ARRAY_REGION: usize = 211;
const JNI_ENV_GET_JAVA_VM: usize = 219;
const JNI_ENV_EXCEPTION_CHECK: usize = 228;
const JNI_ENV_NEW_DIRECT_BYTE_BUFFER: usize = 229;

const JAVA_VM_ATTACH_CURRENT_THREAD: usize = 4;
const JAVA_VM_DETACH_CURRENT_THREAD: usize = 5;
const JAVA_VM_GET_ENV: usize = 6;

#[inline]
unsafe fn jni_fn<F: Copy>(env: *mut JNIEnv, idx: usize) -> F {
    let table = *env;
    let slot = table.add(idx);
    ptr::read_unaligned(slot.cast::<F>())
}

#[inline]
unsafe fn vm_fn<F: Copy>(vm: *mut JavaVM, idx: usize) -> F {
    let table = *vm;
    let slot = table.add(idx);
    ptr::read_unaligned(slot.cast::<F>())
}

#[inline]
unsafe fn jni_exception_clear(env: *mut JNIEnv) {
    let f: unsafe extern "C" fn(*mut JNIEnv) = jni_fn(env, JNI_ENV_EXCEPTION_CLEAR);
    f(env);
}

#[inline]
unsafe fn jni_exception_check(env: *mut JNIEnv) -> bool {
    let f: unsafe extern "C" fn(*mut JNIEnv) -> JBoolean = jni_fn(env, JNI_ENV_EXCEPTION_CHECK);
    f(env) != JNI_FALSE
}

#[inline]
unsafe fn jni_new_global_ref(env: *mut JNIEnv, obj: JObject) -> JObject {
    let f: unsafe extern "C" fn(*mut JNIEnv, JObject) -> JObject =
        jni_fn(env, JNI_ENV_NEW_GLOBAL_REF);
    f(env, obj)
}

#[inline]
unsafe fn jni_delete_global_ref(env: *mut JNIEnv, obj: JObject) {
    let f: unsafe extern "C" fn(*mut JNIEnv, JObject) = jni_fn(env, JNI_ENV_DELETE_GLOBAL_REF);
    f(env, obj);
}

#[inline]
unsafe fn jni_delete_local_ref(env: *mut JNIEnv, obj: JObject) {
    let f: unsafe extern "C" fn(*mut JNIEnv, JObject) = jni_fn(env, JNI_ENV_DELETE_LOCAL_REF);
    f(env, obj);
}

#[inline]
unsafe fn jni_get_object_class(env: *mut JNIEnv, obj: JObject) -> JClass {
    let f: unsafe extern "C" fn(*mut JNIEnv, JObject) -> JClass =
        jni_fn(env, JNI_ENV_GET_OBJECT_CLASS);
    f(env, obj)
}

#[inline]
unsafe fn jni_get_method_id(
    env: *mut JNIEnv,
    cls: JClass,
    name: *const libc::c_char,
    sig: *const libc::c_char,
) -> JMethodId {
    let f: unsafe extern "C" fn(
        *mut JNIEnv,
        JClass,
        *const libc::c_char,
        *const libc::c_char,
    ) -> JMethodId = jni_fn(env, JNI_ENV_GET_METHOD_ID);
    f(env, cls, name, sig)
}

#[inline]
unsafe fn jni_call_object_method_a(
    env: *mut JNIEnv,
    obj: JObject,
    mid: JMethodId,
    args: *const JValue,
) -> JObject {
    let f: unsafe extern "C" fn(*mut JNIEnv, JObject, JMethodId, *const JValue) -> JObject =
        jni_fn(env, JNI_ENV_CALL_OBJECT_METHOD_A);
    f(env, obj, mid, args)
}

#[inline]
unsafe fn jni_call_boolean_method_a(
    env: *mut JNIEnv,
    obj: JObject,
    mid: JMethodId,
    args: *const JValue,
) -> JBoolean {
    let f: unsafe extern "C" fn(*mut JNIEnv, JObject, JMethodId, *const JValue) -> JBoolean =
        jni_fn(env, JNI_ENV_CALL_BOOLEAN_METHOD_A);
    f(env, obj, mid, args)
}

#[inline]
unsafe fn jni_new_direct_byte_buffer(
    env: *mut JNIEnv,
    address: *mut libc::c_void,
    capacity: JLong,
) -> JObject {
    let f: unsafe extern "C" fn(*mut JNIEnv, *mut libc::c_void, JLong) -> JObject =
        jni_fn(env, JNI_ENV_NEW_DIRECT_BYTE_BUFFER);
    f(env, address, capacity)
}

#[inline]
unsafe fn jni_call_void_method_a(
    env: *mut JNIEnv,
    obj: JObject,
    mid: JMethodId,
    args: *const JValue,
) {
    let f: unsafe extern "C" fn(*mut JNIEnv, JObject, JMethodId, *const JValue) =
        jni_fn(env, JNI_ENV_CALL_VOID_METHOD_A);
    f(env, obj, mid, args);
}

#[inline]
unsafe fn jni_new_string_utf(env: *mut JNIEnv, utf: *const libc::c_char) -> JString {
    let f: unsafe extern "C" fn(*mut JNIEnv, *const libc::c_char) -> JString =
        jni_fn(env, JNI_ENV_NEW_STRING_UTF);
    f(env, utf)
}

#[inline]
unsafe fn jni_get_string_utf_chars(
    env: *mut JNIEnv,
    s: JString,
    is_copy: *mut JBoolean,
) -> *const libc::c_char {
    let f: unsafe extern "C" fn(*mut JNIEnv, JString, *mut JBoolean) -> *const libc::c_char =
        jni_fn(env, JNI_ENV_GET_STRING_UTF_CHARS);
    f(env, s, is_copy)
}

#[inline]
unsafe fn jni_release_string_utf_chars(env: *mut JNIEnv, s: JString, chars: *const libc::c_char) {
    let f: unsafe extern "C" fn(*mut JNIEnv, JString, *const libc::c_char) =
        jni_fn(env, JNI_ENV_RELEASE_STRING_UTF_CHARS);
    f(env, s, chars);
}

#[inline]
unsafe fn jni_get_array_length(env: *mut JNIEnv, arr: JObjectArray) -> JSize {
    let f: unsafe extern "C" fn(*mut JNIEnv, JObjectArray) -> JSize =
        jni_fn(env, JNI_ENV_GET_ARRAY_LENGTH);
    f(env, arr)
}

#[inline]
unsafe fn jni_find_class(env: *mut JNIEnv, name: *const libc::c_char) -> JClass {
    let f: unsafe extern "C" fn(*mut JNIEnv, *const libc::c_char) -> JClass =
        jni_fn(env, JNI_ENV_FIND_CLASS);
    f(env, name)
}

#[inline]
unsafe fn jni_new_object_array(
    env: *mut JNIEnv,
    len: JSize,
    cls: JClass,
    init: JObject,
) -> JObjectArray {
    let f: unsafe extern "C" fn(*mut JNIEnv, JSize, JClass, JObject) -> JObjectArray =
        jni_fn(env, JNI_ENV_NEW_OBJECT_ARRAY);
    f(env, len, cls, init)
}

#[inline]
unsafe fn jni_set_object_array_element(
    env: *mut JNIEnv,
    arr: JObjectArray,
    index: JSize,
    val: JObject,
) {
    let f: unsafe extern "C" fn(*mut JNIEnv, JObjectArray, JSize, JObject) =
        jni_fn(env, JNI_ENV_SET_OBJECT_ARRAY_ELEMENT);
    f(env, arr, index, val);
}

#[inline]
unsafe fn jni_get_object_array_element(
    env: *mut JNIEnv,
    arr: JObjectArray,
    index: JSize,
) -> JObject {
    let f: unsafe extern "C" fn(*mut JNIEnv, JObjectArray, JSize) -> JObject =
        jni_fn(env, JNI_ENV_GET_OBJECT_ARRAY_ELEMENT);
    f(env, arr, index)
}

#[inline]
unsafe fn jni_new_byte_array(env: *mut JNIEnv, len: JSize) -> JByteArray {
    let f: unsafe extern "C" fn(*mut JNIEnv, JSize) -> JByteArray =
        jni_fn(env, JNI_ENV_NEW_BYTE_ARRAY);
    f(env, len)
}

#[inline]
unsafe fn jni_get_byte_array_region(
    env: *mut JNIEnv,
    arr: JByteArray,
    start: JSize,
    len: JSize,
    buf: *mut i8,
) {
    let f: unsafe extern "C" fn(*mut JNIEnv, JByteArray, JSize, JSize, *mut i8) =
        jni_fn(env, JNI_ENV_GET_BYTE_ARRAY_REGION);
    f(env, arr, start, len, buf);
}

#[inline]
unsafe fn jni_set_byte_array_region(
    env: *mut JNIEnv,
    arr: JByteArray,
    start: JSize,
    len: JSize,
    buf: *const i8,
) {
    let f: unsafe extern "C" fn(*mut JNIEnv, JByteArray, JSize, JSize, *const i8) =
        jni_fn(env, JNI_ENV_SET_BYTE_ARRAY_REGION);
    f(env, arr, start, len, buf);
}

#[inline]
unsafe fn jni_new_int_array(env: *mut JNIEnv, len: JSize) -> JIntArray {
    let f: unsafe extern "C" fn(*mut JNIEnv, JSize) -> JIntArray =
        jni_fn(env, JNI_ENV_NEW_INT_ARRAY);
    f(env, len)
}

#[inline]
unsafe fn jni_set_int_array_region(
    env: *mut JNIEnv,
    arr: JIntArray,
    start: JSize,
    len: JSize,
    buf: *const JInt,
) {
    let f: unsafe extern "C" fn(*mut JNIEnv, JIntArray, JSize, JSize, *const JInt) =
        jni_fn(env, JNI_ENV_SET_INT_ARRAY_REGION);
    f(env, arr, start, len, buf);
}

#[inline]
unsafe fn jni_get_java_vm(env: *mut JNIEnv, vm_out: *mut *mut JavaVM) -> JInt {
    let f: unsafe extern "C" fn(*mut JNIEnv, *mut *mut JavaVM) -> JInt =
        jni_fn(env, JNI_ENV_GET_JAVA_VM);
    f(env, vm_out)
}

#[inline]
unsafe fn vm_get_env(vm: *mut JavaVM, env_out: *mut *mut libc::c_void, ver: JInt) -> JInt {
    let f: unsafe extern "C" fn(*mut JavaVM, *mut *mut libc::c_void, JInt) -> JInt =
        vm_fn(vm, JAVA_VM_GET_ENV);
    f(vm, env_out, ver)
}

#[inline]
unsafe fn vm_attach_current_thread(
    vm: *mut JavaVM,
    env_out: *mut *mut JNIEnv,
    args: *mut libc::c_void,
) -> JInt {
    let f: unsafe extern "C" fn(*mut JavaVM, *mut *mut JNIEnv, *mut libc::c_void) -> JInt =
        vm_fn(vm, JAVA_VM_ATTACH_CURRENT_THREAD);
    f(vm, env_out, args)
}

#[inline]
unsafe fn vm_detach_current_thread(vm: *mut JavaVM) -> JInt {
    let f: unsafe extern "C" fn(*mut JavaVM) -> JInt = vm_fn(vm, JAVA_VM_DETACH_CURRENT_THREAD);
    f(vm)
}

extern "C" {
    static environ: *const *const libc::c_char;
}

#[inline]
fn last_errno() -> i32 {
    std::io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::EIO)
}

fn lock_unpoison<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ============================================================================
// GuestPtyNative JNI functions (4)
// Matches GuestPtyNative.kt & caracal_host_jni.c verbatim.
// ============================================================================

unsafe fn read_jstring_cstring(env: *mut JNIEnv, s: JString) -> Option<CString> {
    if s.is_null() {
        return None;
    }
    let utf = jni_get_string_utf_chars(env, s, ptr::null_mut());
    if utf.is_null() {
        return None;
    }
    let cstr = CStr::from_ptr(utf).to_owned();
    jni_release_string_utf_chars(env, s, utf);
    Some(cstr)
}

unsafe fn read_jstring_array(env: *mut JNIEnv, arr: JObjectArray) -> Option<Vec<CString>> {
    if arr.is_null() {
        return None;
    }
    let len = jni_get_array_length(env, arr);
    if len <= 0 {
        return None;
    }
    let mut out = Vec::with_capacity(len as usize);
    for i in 0..len {
        let elem = jni_get_object_array_element(env, arr, i);
        if elem.is_null() {
            return None;
        }
        let cstr = read_jstring_cstring(env, elem);
        jni_delete_local_ref(env, elem);
        out.push(cstr?);
    }
    Some(out)
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_GuestPtyNative_nativeSpawnPty(
    env: *mut JNIEnv,
    _clazz: JClass,
    argv_arr: JObjectArray,
    env_arr: JObjectArray,
    cwd_str: JString,
    cols: JInt,
    rows: JInt,
) -> JIntArray {
    let Some(argv_cstrs) = read_jstring_array(env, argv_arr) else {
        return ptr::null_mut();
    };
    if argv_cstrs.is_empty() {
        return ptr::null_mut();
    }

    let mut argv_ptrs: Vec<*const libc::c_char> = argv_cstrs.iter().map(|s| s.as_ptr()).collect();
    argv_ptrs.push(ptr::null());

    let env_cstrs: Option<Vec<CString>> = if !env_arr.is_null() {
        let len = jni_get_array_length(env, env_arr);
        if len > 0 {
            let mut v = Vec::with_capacity(len as usize);
            for i in 0..len {
                let elem = jni_get_object_array_element(env, env_arr, i);
                if elem.is_null() {
                    continue;
                }
                if let Some(cstr) = read_jstring_cstring(env, elem) {
                    v.push(cstr);
                }
                jni_delete_local_ref(env, elem);
            }
            Some(v)
        } else {
            None
        }
    } else {
        None
    };

    let env_ptrs_storage: Option<Vec<*const libc::c_char>> = env_cstrs.as_ref().map(|v| {
        let mut p: Vec<*const libc::c_char> = v.iter().map(|s| s.as_ptr()).collect();
        p.push(ptr::null());
        p
    });

    let cwd_cstr = read_jstring_cstring(env, cwd_str);

    let master_fd = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY);
    if master_fd < 0 || libc::grantpt(master_fd) != 0 || libc::unlockpt(master_fd) != 0 {
        if master_fd >= 0 {
            libc::close(master_fd);
        }
        return ptr::null_mut();
    }

    let mut slave_name = [0u8; 128];
    if libc::ptsname_r(master_fd, slave_name.as_mut_ptr().cast(), slave_name.len()) != 0 {
        libc::close(master_fd);
        return ptr::null_mut();
    }

    if cols > 0 && rows > 0 {
        let mut ws: libc::winsize = zeroed();
        ws.ws_col = cols as u16;
        ws.ws_row = rows as u16;
        let _ = libc::ioctl(master_fd, libc::TIOCSWINSZ, &ws);
    }

    let envp: *const *const libc::c_char = match &env_ptrs_storage {
        Some(v) => v.as_ptr(),
        None => environ,
    };
    let cwd_ptr: *const libc::c_char = cwd_cstr.as_ref().map_or(ptr::null(), |s| s.as_ptr());

    let pid = libc::fork();
    if pid < 0 {
        libc::close(master_fd);
        return ptr::null_mut();
    }

    if pid == 0 {
        // Child process: async-signal-safe calls only.
        libc::close(master_fd);
        if libc::setsid() < 0 {
            libc::_exit(126);
        }
        let slave_fd = libc::open(slave_name.as_ptr().cast(), libc::O_RDWR);
        if slave_fd < 0 {
            libc::_exit(126);
        }
        let _ = libc::ioctl(slave_fd, libc::TIOCSCTTY, 0 as libc::c_int);
        if libc::dup2(slave_fd, libc::STDIN_FILENO) < 0
            || libc::dup2(slave_fd, libc::STDOUT_FILENO) < 0
            || libc::dup2(slave_fd, libc::STDERR_FILENO) < 0
        {
            libc::_exit(126);
        }
        if slave_fd > libc::STDERR_FILENO {
            libc::close(slave_fd);
        }
        if !cwd_ptr.is_null() && *cwd_ptr != 0 {
            let _ = libc::chdir(cwd_ptr);
        }
        libc::execve(argv_ptrs[0], argv_ptrs.as_ptr(), envp);
        libc::_exit(127);
    }

    let fcntl_flags = libc::fcntl(master_fd, libc::F_GETFD);
    if fcntl_flags >= 0 {
        let _ = libc::fcntl(master_fd, libc::F_SETFD, fcntl_flags | libc::FD_CLOEXEC);
    }

    let out = jni_new_int_array(env, 2);
    if out.is_null() {
        libc::close(master_fd);
        libc::kill(pid, libc::SIGKILL);
        libc::waitpid(pid, ptr::null_mut(), 0);
        return ptr::null_mut();
    }
    let pair = [master_fd as JInt, pid as JInt];
    jni_set_int_array_region(env, out, 0, 2, pair.as_ptr());
    out
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_GuestPtyNative_nativeSetWindowSize(
    _env: *mut JNIEnv,
    _clazz: JClass,
    master_fd: JInt,
    cols: JInt,
    rows: JInt,
) -> JInt {
    if master_fd < 0 || cols <= 0 || rows <= 0 {
        return -libc::EINVAL;
    }
    let mut ws: libc::winsize = zeroed();
    ws.ws_col = cols as u16;
    ws.ws_row = rows as u16;
    if libc::ioctl(master_fd, libc::TIOCSWINSZ, &ws) == 0 {
        0
    } else {
        -last_errno()
    }
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_GuestPtyNative_nativeWaitExit(
    _env: *mut JNIEnv,
    _clazz: JClass,
    pid: JInt,
) -> JInt {
    if pid <= 0 {
        return -libc::EINVAL;
    }
    let mut status: libc::c_int = 0;
    let r = loop {
        let res = libc::waitpid(pid as libc::pid_t, &mut status, 0);
        if res < 0 && last_errno() == libc::EINTR {
            continue;
        }
        break res;
    };
    if r < 0 {
        return -last_errno();
    }
    if libc::WIFEXITED(status) {
        return libc::WEXITSTATUS(status);
    }
    if libc::WIFSIGNALED(status) {
        return 128 + libc::WTERMSIG(status);
    }
    -1
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_GuestPtyNative_nativeCloseFd(
    _env: *mut JNIEnv,
    _clazz: JClass,
    fd: JInt,
) {
    if fd >= 0 {
        libc::close(fd);
    }
}

// ============================================================================
// CaracalHostNative JNI callback trampoline & entry points (13)
// ============================================================================

struct CallbackState {
    vm: *mut JavaVM,
    cb_obj: JObject,
    on_created_mid: JMethodId,
    on_destroyed_mid: JMethodId,
    on_clipboard_mid: JMethodId,
    on_cursor_shape_mid: JMethodId,
    on_pointer_lock_mid: JMethodId,
    on_window_icon_mid: JMethodId,
    on_drag_out_mid: JMethodId,
}

unsafe impl Send for CallbackState {}

impl CallbackState {
    const fn empty() -> Self {
        Self {
            vm: ptr::null_mut(),
            cb_obj: ptr::null_mut(),
            on_created_mid: ptr::null_mut(),
            on_destroyed_mid: ptr::null_mut(),
            on_clipboard_mid: ptr::null_mut(),
            on_cursor_shape_mid: ptr::null_mut(),
            on_pointer_lock_mid: ptr::null_mut(),
            on_window_icon_mid: ptr::null_mut(),
            on_drag_out_mid: ptr::null_mut(),
        }
    }
}

static CB_STATE: Mutex<CallbackState> = Mutex::new(CallbackState::empty());

fn sanitize_title_ascii(in_ptr: *const u8, out: &mut [u8; 129]) {
    if in_ptr.is_null() {
        out[0] = 0;
        return;
    }
    let mut i = 0usize;
    unsafe {
        while i < 128 {
            let b = *in_ptr.add(i);
            if b == 0 {
                break;
            }
            out[i] = if (0x20..0x7f).contains(&b) { b } else { b'?' };
            i += 1;
        }
    }
    out[i] = 0;
}

struct AttachedEnv {
    vm: *mut JavaVM,
    env: *mut JNIEnv,
    attached: bool,
}

impl AttachedEnv {
    unsafe fn acquire(vm: *mut JavaVM) -> Option<Self> {
        if vm.is_null() {
            return None;
        }
        let mut raw_env: *mut libc::c_void = ptr::null_mut();
        let res = vm_get_env(vm, &mut raw_env, JNI_VERSION_1_6);
        if res == JNI_EDETACHED {
            let mut env: *mut JNIEnv = ptr::null_mut();
            if vm_attach_current_thread(vm, &mut env, ptr::null_mut()) != JNI_OK || env.is_null() {
                return None;
            }
            Some(Self {
                vm,
                env,
                attached: true,
            })
        } else if res == JNI_OK && !raw_env.is_null() {
            Some(Self {
                vm,
                env: raw_env.cast::<JNIEnv>(),
                attached: false,
            })
        } else {
            None
        }
    }
}

impl Drop for AttachedEnv {
    fn drop(&mut self) {
        if self.attached {
            unsafe {
                let _ = vm_detach_current_thread(self.vm);
            }
        }
    }
}

unsafe extern "C" fn on_window_created_trampoline(
    token: u64,
    width: u32,
    height: u32,
    title: *const u8,
    _user_data: *mut libc::c_void,
) {
    let (vm, cb, mid) = {
        let st = lock_unpoison(&CB_STATE);
        (st.vm, st.cb_obj, st.on_created_mid)
    };
    if vm.is_null() || cb.is_null() || mid.is_null() {
        return;
    }

    let Some(guard) = AttachedEnv::acquire(vm) else {
        return;
    };
    let env = guard.env;

    let mut safe_title = [0u8; 129];
    sanitize_title_ascii(title, &mut safe_title);
    let jtitle = jni_new_string_utf(env, safe_title.as_ptr().cast());
    if !jtitle.is_null() {
        let args = [
            JValue { j: token as JLong },
            JValue { i: width as JInt },
            JValue { i: height as JInt },
            JValue { l: jtitle },
        ];
        jni_call_void_method_a(env, cb, mid, args.as_ptr());
        jni_delete_local_ref(env, jtitle);
    }
    if jni_exception_check(env) {
        jni_exception_clear(env);
        log_warn("CaracalJNI: onWindowCreated threw an exception");
    }
}

unsafe extern "C" fn on_window_destroyed_trampoline(token: u64, _user_data: *mut libc::c_void) {
    let (vm, cb, mid) = {
        let st = lock_unpoison(&CB_STATE);
        (st.vm, st.cb_obj, st.on_destroyed_mid)
    };
    if vm.is_null() || cb.is_null() || mid.is_null() {
        return;
    }

    let Some(guard) = AttachedEnv::acquire(vm) else {
        return;
    };
    let env = guard.env;

    let args = [JValue { j: token as JLong }];
    jni_call_void_method_a(env, cb, mid, args.as_ptr());
    if jni_exception_check(env) {
        jni_exception_clear(env);
        log_warn("CaracalJNI: onWindowDestroyed threw an exception");
    }
}

fn sanitize_mime_cstring(bytes: &[u8]) -> Option<CString> {
    let mut sanitized = Vec::with_capacity(bytes.len());
    for &b in bytes {
        sanitized.push(if (0x20..0x7f).contains(&b) { b } else { b'?' });
    }
    CString::new(sanitized).ok()
}

unsafe extern "C" fn on_clipboard_changed_trampoline(
    mime_ptr: *const u8,
    mime_len: usize,
    data_ptr: *const u8,
    data_len: usize,
    _user_data: *mut libc::c_void,
) {
    let (vm, cb, mid) = {
        let st = lock_unpoison(&CB_STATE);
        (st.vm, st.cb_obj, st.on_clipboard_mid)
    };
    if vm.is_null() || cb.is_null() || mid.is_null() {
        return;
    }

    let Some(guard) = AttachedEnv::acquire(vm) else {
        return;
    };
    let env = guard.env;

    let mime_slice = if mime_len > 0 && !mime_ptr.is_null() {
        core::slice::from_raw_parts(mime_ptr, mime_len)
    } else {
        &[]
    };
    let Some(mime_cstr) = sanitize_mime_cstring(mime_slice) else {
        return;
    };

    let Ok(data_len_j) = JSize::try_from(data_len) else {
        return;
    };

    let jmime = jni_new_string_utf(env, mime_cstr.as_ptr());
    if jmime.is_null() {
        if jni_exception_check(env) {
            jni_exception_clear(env);
        }
        return;
    }
    let jdata = jni_new_byte_array(env, data_len_j);
    if jdata.is_null() {
        jni_delete_local_ref(env, jmime);
        if jni_exception_check(env) {
            jni_exception_clear(env);
        }
        return;
    }
    if data_len_j > 0 && !data_ptr.is_null() {
        jni_set_byte_array_region(env, jdata, 0, data_len_j, data_ptr.cast::<i8>());
    }

    let args = [JValue { l: jmime }, JValue { l: jdata }];
    jni_call_void_method_a(env, cb, mid, args.as_ptr());
    jni_delete_local_ref(env, jdata);
    jni_delete_local_ref(env, jmime);
    if jni_exception_check(env) {
        jni_exception_clear(env);
        log_warn("CaracalJNI: onClipboardChanged threw an exception");
    }
}

unsafe extern "C" fn on_cursor_shape_changed_trampoline(
    token: u64,
    shape: u32,
    _user_data: *mut libc::c_void,
) {
    let (vm, cb, mid) = {
        let st = lock_unpoison(&CB_STATE);
        (st.vm, st.cb_obj, st.on_cursor_shape_mid)
    };
    if vm.is_null() || cb.is_null() || mid.is_null() {
        return;
    }
    let Some(guard) = AttachedEnv::acquire(vm) else {
        return;
    };
    let env = guard.env;
    let args = [JValue { j: token as JLong }, JValue { i: shape as JInt }];
    jni_call_void_method_a(env, cb, mid, args.as_ptr());
    if jni_exception_check(env) {
        jni_exception_clear(env);
        log_warn("CaracalJNI: onCursorShapeChanged threw an exception");
    }
}

unsafe extern "C" fn on_pointer_lock_changed_trampoline(
    token: u64,
    mode: u32,
    _user_data: *mut libc::c_void,
) {
    let (vm, cb, mid) = {
        let st = lock_unpoison(&CB_STATE);
        (st.vm, st.cb_obj, st.on_pointer_lock_mid)
    };
    if vm.is_null() || cb.is_null() || mid.is_null() {
        return;
    }
    let Some(guard) = AttachedEnv::acquire(vm) else {
        return;
    };
    let env = guard.env;
    let args = [JValue { j: token as JLong }, JValue { i: mode as JInt }];
    jni_call_void_method_a(env, cb, mid, args.as_ptr());
    if jni_exception_check(env) {
        jni_exception_clear(env);
        log_warn("CaracalJNI: onPointerLockChanged threw an exception");
    }
}

unsafe extern "C" fn on_window_icon_changed_trampoline(
    token: u64,
    width: u32,
    height: u32,
    rgba_ptr: *const u8,
    rgba_len: usize,
    name_ptr: *const u8,
    name_len: usize,
    _user_data: *mut libc::c_void,
) {
    let (vm, cb, mid) = {
        let st = lock_unpoison(&CB_STATE);
        (st.vm, st.cb_obj, st.on_window_icon_mid)
    };
    if vm.is_null() || cb.is_null() || mid.is_null() {
        return;
    }
    let Some(guard) = AttachedEnv::acquire(vm) else {
        return;
    };
    let env = guard.env;
    let jrgba = if rgba_len > 0 && !rgba_ptr.is_null() {
        if let Ok(len_j) = JSize::try_from(rgba_len) {
            let arr = jni_new_byte_array(env, len_j);
            if !arr.is_null() {
                jni_set_byte_array_region(env, arr, 0, len_j, rgba_ptr.cast::<i8>());
            }
            arr
        } else {
            ptr::null_mut()
        }
    } else {
        ptr::null_mut()
    };
    let jname = if name_len > 0 && !name_ptr.is_null() {
        let slice = core::slice::from_raw_parts(name_ptr, name_len);
        if let Some(cstr) = sanitize_mime_cstring(slice) {
            jni_new_string_utf(env, cstr.as_ptr())
        } else {
            ptr::null_mut()
        }
    } else {
        ptr::null_mut()
    };
    let args = [
        JValue { j: token as JLong },
        JValue { i: width as JInt },
        JValue { i: height as JInt },
        JValue { l: jrgba },
        JValue { l: jname },
    ];
    jni_call_void_method_a(env, cb, mid, args.as_ptr());
    if !jrgba.is_null() {
        jni_delete_local_ref(env, jrgba);
    }
    if !jname.is_null() {
        jni_delete_local_ref(env, jname);
    }
    if jni_exception_check(env) {
        jni_exception_clear(env);
        log_warn("CaracalJNI: onWindowIconChanged threw an exception");
    }
}

unsafe extern "C" fn on_drag_out_requested_trampoline(
    token: u64,
    mime_ptr: *const u8,
    mime_len: usize,
    data_ptr: *const u8,
    data_len: usize,
    _user_data: *mut libc::c_void,
) {
    let (vm, cb, mid) = {
        let st = lock_unpoison(&CB_STATE);
        (st.vm, st.cb_obj, st.on_drag_out_mid)
    };
    if vm.is_null() || cb.is_null() || mid.is_null() {
        return;
    }
    let Some(guard) = AttachedEnv::acquire(vm) else {
        return;
    };
    let env = guard.env;
    let mime_slice = if mime_len > 0 && !mime_ptr.is_null() {
        core::slice::from_raw_parts(mime_ptr, mime_len)
    } else {
        &[]
    };
    let Some(mime_cstr) = sanitize_mime_cstring(mime_slice) else {
        return;
    };
    let Ok(data_len_j) = JSize::try_from(data_len) else {
        return;
    };
    let jmime = jni_new_string_utf(env, mime_cstr.as_ptr());
    if jmime.is_null() {
        if jni_exception_check(env) {
            jni_exception_clear(env);
        }
        return;
    }
    let jdata = jni_new_byte_array(env, data_len_j);
    if jdata.is_null() {
        jni_delete_local_ref(env, jmime);
        if jni_exception_check(env) {
            jni_exception_clear(env);
        }
        return;
    }
    if data_len_j > 0 && !data_ptr.is_null() {
        jni_set_byte_array_region(env, jdata, 0, data_len_j, data_ptr.cast::<i8>());
    }
    let args = [
        JValue { j: token as JLong },
        JValue { l: jmime },
        JValue { l: jdata },
    ];
    jni_call_void_method_a(env, cb, mid, args.as_ptr());
    jni_delete_local_ref(env, jdata);
    jni_delete_local_ref(env, jmime);
    if jni_exception_check(env) {
        jni_exception_clear(env);
        log_warn("CaracalJNI: onDragOutRequested threw an exception");
    }
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_CaracalHostNative_nativeStartBroker(
    env: *mut JNIEnv,
    _clazz: JClass,
    session_dir_str: JString,
    callback: JObject,
) -> JInt {
    if session_dir_str.is_null() {
        return -libc::EINVAL;
    }
    let Some(session_dir_cstr) = read_jstring_cstring(env, session_dir_str) else {
        return -libc::ENOMEM;
    };
    let Ok(session_dir) = session_dir_cstr.to_str() else {
        return -libc::EINVAL;
    };

    let mut vm: *mut JavaVM = ptr::null_mut();
    if jni_get_java_vm(env, &mut vm) != JNI_OK {
        return -libc::EIO;
    }

    let mut new_cb: JObject = ptr::null_mut();
    let mut new_created_mid: JMethodId = ptr::null_mut();
    let mut new_destroyed_mid: JMethodId = ptr::null_mut();
    let mut new_clipboard_mid: JMethodId = ptr::null_mut();

    let mut new_cursor_shape_mid: JMethodId = ptr::null_mut();
    let mut new_pointer_lock_mid: JMethodId = ptr::null_mut();
    let mut new_window_icon_mid: JMethodId = ptr::null_mut();
    let mut new_drag_out_mid: JMethodId = ptr::null_mut();
    if !callback.is_null() {
        let cb_cls = jni_get_object_class(env, callback);
        if cb_cls.is_null() {
            return -libc::EINVAL;
        }
        new_created_mid = jni_get_method_id(
            env,
            cb_cls,
            c"onWindowCreated".as_ptr(),
            c"(JIILjava/lang/String;)V".as_ptr(),
        );
        if new_created_mid.is_null() {
            jni_exception_clear(env);
            jni_delete_local_ref(env, cb_cls);
            return -libc::ENOENT;
        }
        new_destroyed_mid =
            jni_get_method_id(env, cb_cls, c"onWindowDestroyed".as_ptr(), c"(J)V".as_ptr());
        if new_destroyed_mid.is_null() {
            jni_exception_clear(env);
            jni_delete_local_ref(env, cb_cls);
            return -libc::ENOENT;
        }
        new_clipboard_mid = jni_get_method_id(
            env,
            cb_cls,
            c"onClipboardChanged".as_ptr(),
            c"(Ljava/lang/String;[B)V".as_ptr(),
        );
        if new_clipboard_mid.is_null() {
            jni_exception_clear(env);
            log_warn("CaracalJNI: WindowCallback.onClipboardChanged not found; disabling clipboard callbacks");
        }
        new_cursor_shape_mid = jni_get_method_id(
            env,
            cb_cls,
            c"onCursorShapeChanged".as_ptr(),
            c"(JI)V".as_ptr(),
        );
        if new_cursor_shape_mid.is_null() {
            jni_exception_clear(env);
        }
        new_pointer_lock_mid = jni_get_method_id(
            env,
            cb_cls,
            c"onPointerLockChanged".as_ptr(),
            c"(JI)V".as_ptr(),
        );
        if new_pointer_lock_mid.is_null() {
            jni_exception_clear(env);
        }
        new_window_icon_mid = jni_get_method_id(
            env,
            cb_cls,
            c"onWindowIconChanged".as_ptr(),
            c"(JII[BLjava/lang/String;)V".as_ptr(),
        );
        if new_window_icon_mid.is_null() {
            jni_exception_clear(env);
        }
        new_drag_out_mid = jni_get_method_id(
            env,
            cb_cls,
            c"onDragOutRequested".as_ptr(),
            c"(JLjava/lang/String;[B)V".as_ptr(),
        );
        if new_drag_out_mid.is_null() {
            jni_exception_clear(env);
        }
        jni_delete_local_ref(env, cb_cls);

        new_cb = jni_new_global_ref(env, callback);
        if new_cb.is_null() {
            return -libc::ENOMEM;
        }
    }

    let (
        prev_cb,
        prev_created_mid,
        prev_destroyed_mid,
        prev_clipboard_mid,
        prev_cursor_shape_mid,
        prev_pointer_lock_mid,
        prev_window_icon_mid,
        prev_drag_out_mid,
    ) = {
        let mut st = lock_unpoison(&CB_STATE);
        let prev = (
            st.cb_obj,
            st.on_created_mid,
            st.on_destroyed_mid,
            st.on_clipboard_mid,
            st.on_cursor_shape_mid,
            st.on_pointer_lock_mid,
            st.on_window_icon_mid,
            st.on_drag_out_mid,
        );
        st.vm = vm;
        st.cb_obj = new_cb;
        st.on_created_mid = new_created_mid;
        st.on_destroyed_mid = new_destroyed_mid;
        st.on_clipboard_mid = new_clipboard_mid;
        st.on_cursor_shape_mid = new_cursor_shape_mid;
        st.on_pointer_lock_mid = new_pointer_lock_mid;
        st.on_window_icon_mid = new_window_icon_mid;
        st.on_drag_out_mid = new_drag_out_mid;
        prev
    };

    let cbs = BrokerCallbacks {
        on_window_created: Some(on_window_created_trampoline),
        on_window_destroyed: Some(on_window_destroyed_trampoline),
        on_clipboard_changed: Some(on_clipboard_changed_trampoline),
        on_cursor_shape_changed: Some(on_cursor_shape_changed_trampoline),
        on_pointer_lock_changed: Some(on_pointer_lock_changed_trampoline),
        on_window_icon_changed: Some(on_window_icon_changed_trampoline),
        on_drag_out_requested: Some(on_drag_out_requested_trampoline),
        user_data: ptr::null_mut(),
    };

    let rc = broker_start(session_dir, cbs);
    if rc != 0 {
        {
            let mut st = lock_unpoison(&CB_STATE);
            st.cb_obj = prev_cb;
            st.on_created_mid = prev_created_mid;
            st.on_destroyed_mid = prev_destroyed_mid;
            st.on_clipboard_mid = prev_clipboard_mid;
            st.on_cursor_shape_mid = prev_cursor_shape_mid;
            st.on_pointer_lock_mid = prev_pointer_lock_mid;
            st.on_window_icon_mid = prev_window_icon_mid;
            st.on_drag_out_mid = prev_drag_out_mid;
        }
        if !new_cb.is_null() {
            jni_delete_global_ref(env, new_cb);
        }
        return rc;
    }

    if !prev_cb.is_null() {
        jni_delete_global_ref(env, prev_cb);
    }

    let audio_rc = audio_aaudio::audio_start(session_dir);
    if audio_rc != 0 {
        log_warn(&format!(
            "CaracalJNI: audio_start failed rc={audio_rc} (continuing without audio)"
        ));
    }

    0
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_CaracalHostNative_nativeStopBroker(
    env: *mut JNIEnv,
    _clazz: JClass,
) {
    // Safe shutdown order: stop audio and join all broker threads before deleting global ref.
    audio_aaudio::audio_stop();
    broker_stop();

    let cb = {
        let mut st = lock_unpoison(&CB_STATE);
        let obj = st.cb_obj;
        st.cb_obj = ptr::null_mut();
        st.on_created_mid = ptr::null_mut();
        st.on_destroyed_mid = ptr::null_mut();
        st.on_clipboard_mid = ptr::null_mut();
        st.on_cursor_shape_mid = ptr::null_mut();
        st.on_pointer_lock_mid = ptr::null_mut();
        st.on_window_icon_mid = ptr::null_mut();
        st.on_drag_out_mid = ptr::null_mut();
        obj
    };
    if !cb.is_null() {
        jni_delete_global_ref(env, cb);
    }
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_CaracalHostNative_nativeSetWindowSurface(
    env: *mut JNIEnv,
    _clazz: JClass,
    token: JLong,
    surface: JObject,
) -> JInt {
    let win = if !surface.is_null() {
        let w = ANativeWindow_fromSurface(env, surface);
        if w.is_null() {
            log_error("CaracalJNI: ANativeWindow_fromSurface returned NULL");
            return -libc::EINVAL;
        }
        w
    } else {
        ptr::null_mut()
    };

    let rc = broker_set_window_surface(token as u64, win);
    if !win.is_null() {
        ANativeWindow_release(win);
    }
    rc
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_CaracalHostNative_nativeSendResize(
    _env: *mut JNIEnv,
    _clazz: JClass,
    token: JLong,
    width: JInt,
    height: JInt,
    scale_fixed16: JInt,
) -> JInt {
    if width < 0 || height < 0 {
        return -libc::EINVAL;
    }
    broker_send_resize(
        token as u64,
        width as u32,
        height as u32,
        scale_fixed16 as u32,
    )
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_CaracalHostNative_nativeSendActivate(
    _env: *mut JNIEnv,
    _clazz: JClass,
    token: JLong,
) -> JInt {
    broker_send_activate(token as u64)
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_CaracalHostNative_nativeSendInput(
    _env: *mut JNIEnv,
    _clazz: JClass,
    input_type: JInt,
    code: JInt,
    value_x: JInt,
    value_y: JInt,
    flags: JInt,
    aux0: JInt,
    aux1: JInt,
) -> JInt {
    broker_send_input(
        input_type as u16,
        code as u32,
        value_x,
        value_y,
        flags as u32,
        aux0 as u32,
        aux1 as u32,
    )
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_CaracalHostNative_nativeGetFrameCount(
    _env: *mut JNIEnv,
    _clazz: JClass,
    token: JLong,
) -> JLong {
    broker_get_window_stats(token as u64).map_or(0, |(frames, _)| frames as JLong)
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_CaracalHostNative_nativeGetLastPixelRgba(
    _env: *mut JNIEnv,
    _clazz: JClass,
    token: JLong,
) -> JInt {
    broker_get_window_stats(token as u64).map_or(0, |(_, px)| px as JInt)
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_CaracalHostNative_nativeGetWindowCount(
    _env: *mut JNIEnv,
    _clazz: JClass,
) -> JInt {
    broker_get_window_count()
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_CaracalHostNative_nativeIsCtrlConnected(
    _env: *mut JNIEnv,
    _clazz: JClass,
) -> JBoolean {
    if broker_is_ctrl_connected() {
        JNI_TRUE
    } else {
        JNI_FALSE
    }
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_CaracalHostNative_nativeSendDisplayMetrics(
    _env: *mut JNIEnv,
    _clazz: JClass,
    width: JInt,
    height: JInt,
    dpi: JInt,
    scale_fixed16: JInt,
    refresh_mhz: JInt,
    display_id: JInt,
) -> JInt {
    if width < 0 || height < 0 {
        return -libc::EINVAL;
    }
    let metrics = CtrlDisplayMetrics {
        width: width as u32,
        height: height as u32,
        dpi: dpi as u32,
        scale_fixed16: scale_fixed16 as u32,
        refresh_mhz: refresh_mhz as u32,
        display_id: display_id as u32,
    };
    broker_send_display_metrics(&metrics)
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_CaracalHostNative_nativeSendClipboard(
    env: *mut JNIEnv,
    _clazz: JClass,
    mime_str: JString,
    data_arr: JByteArray,
) -> JInt {
    if mime_str.is_null() || data_arr.is_null() {
        return -libc::EINVAL;
    }
    let Some(mime_cstr) = read_jstring_cstring(env, mime_str) else {
        return -libc::ENOMEM;
    };
    let mime_bytes = mime_cstr.as_bytes();
    if mime_bytes.len() > CTRL_MAX_MIME_BYTES {
        return -libc::EMSGSIZE;
    }

    let data_len = jni_get_array_length(env, data_arr);
    if data_len < 0 {
        return -libc::EINVAL;
    }
    if (data_len as u32) > CTRL_MAX_CLIP_BYTES {
        return -libc::EMSGSIZE;
    }

    let mut data = vec![0u8; data_len as usize];
    if data_len > 0 {
        jni_get_byte_array_region(env, data_arr, 0, data_len, data.as_mut_ptr().cast::<i8>());
        if jni_exception_check(env) {
            jni_exception_clear(env);
            return -libc::EIO;
        }
    }
    broker_send_clipboard(mime_bytes, &data)
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_CaracalHostNative_nativeSendImeCommit(
    env: *mut JNIEnv,
    _clazz: JClass,
    text_str: JString,
) -> JInt {
    if text_str.is_null() {
        return -libc::EINVAL;
    }
    let Some(text_cstr) = read_jstring_cstring(env, text_str) else {
        return -libc::ENOMEM;
    };
    let text_bytes = text_cstr.as_bytes();
    if text_bytes.len() > CTRL_MAX_CLIP_BYTES as usize {
        return -libc::EMSGSIZE;
    }
    broker_send_ime_commit(text_bytes)
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_CaracalHostNative_nativeSendImePreedit(
    env: *mut JNIEnv,
    _clazz: JClass,
    text_str: JString,
    cursor_begin: JInt,
    cursor_end: JInt,
) -> JInt {
    if text_str.is_null() {
        return -libc::EINVAL;
    }
    let Some(text_cstr) = read_jstring_cstring(env, text_str) else {
        return -libc::ENOMEM;
    };
    let text_bytes = text_cstr.as_bytes();
    if text_bytes.len() > CTRL_MAX_CLIP_BYTES as usize {
        return -libc::EMSGSIZE;
    }
    broker_send_ime_preedit(text_bytes, cursor_begin, cursor_end)
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_CaracalHostNative_nativeSendImeDeleteSurrounding(
    _env: *mut JNIEnv,
    _clazz: JClass,
    before_bytes: JInt,
    after_bytes: JInt,
) -> JInt {
    if before_bytes < 0 || after_bytes < 0 {
        return -libc::EINVAL;
    }
    broker_send_ime_delete_surrounding(before_bytes as u32, after_bytes as u32)
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_CaracalHostNative_nativeSendDndDrop(
    env: *mut JNIEnv,
    _clazz: JClass,
    token: JLong,
    x: JInt,
    y: JInt,
    mime_str: JString,
    data_arr: JByteArray,
) -> JInt {
    if token == 0 || mime_str.is_null() {
        return -libc::EINVAL;
    }
    let Some(mime_cstr) = read_jstring_cstring(env, mime_str) else {
        return -libc::ENOMEM;
    };
    let mime_bytes = mime_cstr.as_bytes();
    if mime_bytes.len() > CTRL_MAX_MIME_BYTES {
        return -libc::EMSGSIZE;
    }
    let mut data = Vec::new();
    if !data_arr.is_null() {
        let len = jni_get_array_length(env, data_arr);
        if len < 0 || len as u32 > CTRL_MAX_CLIP_BYTES {
            return -libc::EMSGSIZE;
        }
        data.resize(len as usize, 0u8);
        if len > 0 {
            jni_get_byte_array_region(env, data_arr, 0, len, data.as_mut_ptr().cast::<i8>());
            if jni_exception_check(env) {
                jni_exception_clear(env);
                return -libc::EIO;
            }
        }
    }
    broker_send_dnd_drop(token as u64, x, y, mime_bytes, &data)
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_CaracalHostNative_nativeGetPresentMode(
    _env: *mut JNIEnv,
    _clazz: JClass,
    token: JLong,
) -> JInt {
    broker_get_present_mode(token as u64)
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_CaracalHostNative_nativeSetUpscaleEnabled(
    _env: *mut JNIEnv,
    _clazz: JClass,
    enabled: JBoolean,
) {
    broker_set_upscale_enabled(enabled != JNI_FALSE);
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_CaracalHostNative_nativeIsUpscaleEnabled(
    _env: *mut JNIEnv,
    _clazz: JClass,
) -> JBoolean {
    if broker_is_upscale_enabled() {
        JNI_TRUE
    } else {
        JNI_FALSE
    }
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_CaracalHostNative_nativeSetWindowOutputSize(
    _env: *mut JNIEnv,
    _clazz: JClass,
    token: JLong,
    width: JInt,
    height: JInt,
) {
    if width >= 0 && height >= 0 {
        broker_set_window_output_size(token as u64, width as u32, height as u32);
    }
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_CaracalHostNative_nativeGetWindowContentSize(
    _env: *mut JNIEnv,
    _clazz: JClass,
    token: JLong,
) -> JLong {
    let (w, h) = broker_get_window_content_size(token as u64);
    (((w as u64) << 32) | (h as u64)) as JLong
}

struct UpscalerJniState {
    vm: *mut JavaVM,
    obj: JObject,
    method_upscale: JMethodId,
}

unsafe impl Send for UpscalerJniState {}

impl UpscalerJniState {
    const fn empty() -> Self {
        Self {
            vm: ptr::null_mut(),
            obj: ptr::null_mut(),
            method_upscale: ptr::null_mut(),
        }
    }
}

static UPSCALER_STATE: Mutex<UpscalerJniState> = Mutex::new(UpscalerJniState::empty());

unsafe extern "C" fn jni_frame_upscale(
    src_ptr: *const u8,
    src_w: u32,
    src_h: u32,
    src_stride: usize,
    dst_ptr: *mut u8,
    dst_w: u32,
    dst_h: u32,
    dst_stride: usize,
) -> bool {
    if src_ptr.is_null()
        || dst_ptr.is_null()
        || src_w == 0
        || src_h == 0
        || dst_w == 0
        || dst_h == 0
    {
        return false;
    }
    let (vm, obj, mid) = {
        let st = lock_unpoison(&UPSCALER_STATE);
        (st.vm, st.obj, st.method_upscale)
    };
    if vm.is_null() || obj.is_null() || mid.is_null() {
        return false;
    }
    let Some(src_len) = src_stride.checked_mul(src_h as usize) else {
        return false;
    };
    let Some(dst_len) = dst_stride.checked_mul(dst_h as usize) else {
        return false;
    };
    let (Ok(src_len_j), Ok(dst_len_j)) = (JLong::try_from(src_len), JLong::try_from(dst_len))
    else {
        return false;
    };

    let Some(guard) = AttachedEnv::acquire(vm) else {
        return false;
    };
    let env = guard.env;

    let src_buf = jni_new_direct_byte_buffer(env, src_ptr as *mut libc::c_void, src_len_j);
    if src_buf.is_null() {
        if jni_exception_check(env) {
            jni_exception_clear(env);
        }
        return false;
    }
    let dst_buf = jni_new_direct_byte_buffer(env, dst_ptr.cast::<libc::c_void>(), dst_len_j);
    if dst_buf.is_null() {
        jni_delete_local_ref(env, src_buf);
        if jni_exception_check(env) {
            jni_exception_clear(env);
        }
        return false;
    }

    let args = [
        JValue { l: src_buf },
        JValue { i: src_w as JInt },
        JValue { i: src_h as JInt },
        JValue {
            i: src_stride as JInt,
        },
        JValue { l: dst_buf },
        JValue { i: dst_w as JInt },
        JValue { i: dst_h as JInt },
        JValue {
            i: dst_stride as JInt,
        },
    ];
    let ok = jni_call_boolean_method_a(env, obj, mid, args.as_ptr());
    jni_delete_local_ref(env, dst_buf);
    jni_delete_local_ref(env, src_buf);
    if jni_exception_check(env) {
        jni_exception_clear(env);
        log_warn("CaracalJNI: FrameUpscaler.upscaleRgba threw an exception");
        return false;
    }
    ok != JNI_FALSE
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_CaracalHostNative_nativeSetFrameUpscaler(
    env: *mut JNIEnv,
    _clazz: JClass,
    upscaler: JObject,
) {
    let mut vm: *mut JavaVM = ptr::null_mut();
    if jni_get_java_vm(env, &mut vm) != JNI_OK {
        vm = ptr::null_mut();
    }

    let (new_obj, new_mid) = if upscaler.is_null() {
        (ptr::null_mut(), ptr::null_mut())
    } else {
        let cls = jni_get_object_class(env, upscaler);
        if cls.is_null() {
            return;
        }
        let mid = jni_get_method_id(
            env,
            cls,
            c"upscaleRgba".as_ptr(),
            c"(Ljava/nio/ByteBuffer;IIILjava/nio/ByteBuffer;III)Z".as_ptr(),
        );
        jni_delete_local_ref(env, cls);
        if mid.is_null() {
            jni_exception_clear(env);
            log_warn("CaracalJNI: FrameUpscaler.upscaleRgba method not found");
            return;
        }
        let gobj = jni_new_global_ref(env, upscaler);
        if gobj.is_null() {
            return;
        }
        (gobj, mid)
    };

    broker_set_frame_upscaler(if !new_obj.is_null() && !vm.is_null() {
        Some(jni_frame_upscale)
    } else {
        None
    });

    let prev_obj = {
        let mut st = lock_unpoison(&UPSCALER_STATE);
        let prev = st.obj;
        st.vm = vm;
        st.obj = new_obj;
        st.method_upscale = new_mid;
        prev
    };
    if !prev_obj.is_null() {
        jni_delete_global_ref(env, prev_obj);
    }
}

// ============================================================================
// CaracalBridgesNative JNI callback trampoline & entry points (6)
// ============================================================================

struct BridgeCallbackState {
    vm: *mut JavaVM,
    cb_obj: JObject,
    on_camera_open_mid: JMethodId,
    on_camera_close_mid: JMethodId,
    on_usb_list_devices_mid: JMethodId,
    on_usb_request_mid: JMethodId,
    on_portal_request_mid: JMethodId,
    on_elevate_authorize_mid: JMethodId,
}

unsafe impl Send for BridgeCallbackState {}

impl BridgeCallbackState {
    const fn empty() -> Self {
        Self {
            vm: ptr::null_mut(),
            cb_obj: ptr::null_mut(),
            on_camera_open_mid: ptr::null_mut(),
            on_camera_close_mid: ptr::null_mut(),
            on_usb_list_devices_mid: ptr::null_mut(),
            on_usb_request_mid: ptr::null_mut(),
            on_portal_request_mid: ptr::null_mut(),
            on_elevate_authorize_mid: ptr::null_mut(),
        }
    }
}

static BRIDGE_CB_STATE: Mutex<BridgeCallbackState> = Mutex::new(BridgeCallbackState::empty());

fn on_camera_open_trampoline(width: u32, height: u32, format: u32, _user_data: *mut libc::c_void) {
    let (vm, cb, mid) = {
        let st = lock_unpoison(&BRIDGE_CB_STATE);
        (st.vm, st.cb_obj, st.on_camera_open_mid)
    };
    if vm.is_null() || cb.is_null() || mid.is_null() {
        return;
    }

    unsafe {
        let Some(guard) = AttachedEnv::acquire(vm) else {
            return;
        };
        let env = guard.env;
        let args = [
            JValue { i: width as JInt },
            JValue { i: height as JInt },
            JValue { i: format as JInt },
        ];
        jni_call_void_method_a(env, cb, mid, args.as_ptr());
        if jni_exception_check(env) {
            jni_exception_clear(env);
            log_warn("CaracalJNI: onCameraOpen threw an exception");
        }
    }
}

fn on_camera_close_trampoline(_user_data: *mut libc::c_void) {
    let (vm, cb, mid) = {
        let st = lock_unpoison(&BRIDGE_CB_STATE);
        (st.vm, st.cb_obj, st.on_camera_close_mid)
    };
    if vm.is_null() || cb.is_null() || mid.is_null() {
        return;
    }

    unsafe {
        let Some(guard) = AttachedEnv::acquire(vm) else {
            return;
        };
        let env = guard.env;
        jni_call_void_method_a(env, cb, mid, ptr::null());
        if jni_exception_check(env) {
            jni_exception_clear(env);
            log_warn("CaracalJNI: onCameraClose threw an exception");
        }
    }
}

fn on_usb_list_devices_trampoline(_user_data: *mut libc::c_void) -> Vec<u8> {
    let (vm, cb, mid) = {
        let st = lock_unpoison(&BRIDGE_CB_STATE);
        (st.vm, st.cb_obj, st.on_usb_list_devices_mid)
    };
    if vm.is_null() || cb.is_null() || mid.is_null() {
        return b"[]".to_vec();
    }

    unsafe {
        let Some(guard) = AttachedEnv::acquire(vm) else {
            return b"[]".to_vec();
        };
        let env = guard.env;
        let jstr = jni_call_object_method_a(env, cb, mid, ptr::null());
        if jni_exception_check(env) {
            jni_exception_clear(env);
            log_warn("CaracalJNI: onUsbListDevices threw an exception");
            return b"[]".to_vec();
        }
        if jstr.is_null() {
            return b"[]".to_vec();
        }
        let out =
            read_jstring_cstring(env, jstr).map_or_else(|| b"[]".to_vec(), CString::into_bytes);
        jni_delete_local_ref(env, jstr);
        out
    }
}

fn on_usb_request_trampoline(
    op: u16,
    dev_id: u32,
    arg0: u32,
    data_ptr: *const u8,
    data_len: usize,
    _user_data: *mut libc::c_void,
) -> Option<(u16, Vec<u8>)> {
    let (vm, cb, mid) = {
        let st = lock_unpoison(&BRIDGE_CB_STATE);
        (st.vm, st.cb_obj, st.on_usb_request_mid)
    };
    if vm.is_null() || cb.is_null() || mid.is_null() {
        return None;
    }

    unsafe {
        let guard = AttachedEnv::acquire(vm)?;
        let env = guard.env;
        let data_len_j = JSize::try_from(data_len).ok()?;
        let jpayload = jni_new_byte_array(env, data_len_j);
        if jpayload.is_null() {
            if jni_exception_check(env) {
                jni_exception_clear(env);
            }
            return None;
        }
        if data_len_j > 0 && !data_ptr.is_null() {
            jni_set_byte_array_region(env, jpayload, 0, data_len_j, data_ptr.cast::<i8>());
            if jni_exception_check(env) {
                jni_exception_clear(env);
                jni_delete_local_ref(env, jpayload);
                return None;
            }
        }
        let args = [
            JValue { i: op as JInt },
            JValue { i: dev_id as JInt },
            JValue { i: arg0 as JInt },
            JValue { l: jpayload },
        ];
        let jresp = jni_call_object_method_a(env, cb, mid, args.as_ptr());
        jni_delete_local_ref(env, jpayload);
        if jni_exception_check(env) {
            jni_exception_clear(env);
            log_warn("CaracalJNI: onUsbRequest threw an exception");
            return None;
        }
        if jresp.is_null() {
            return None;
        }
        let resp_len = jni_get_array_length(env, jresp);
        if resp_len < 0 || (resp_len as u32) > caracal_proto::USB_BLK_MAX_IO_BYTES {
            jni_delete_local_ref(env, jresp);
            return None;
        }
        let mut out = vec![0u8; resp_len as usize];
        if resp_len > 0 {
            jni_get_byte_array_region(env, jresp, 0, resp_len, out.as_mut_ptr().cast::<i8>());
            if jni_exception_check(env) {
                jni_exception_clear(env);
                jni_delete_local_ref(env, jresp);
                return None;
            }
        }
        jni_delete_local_ref(env, jresp);
        let status = if out.starts_with(b"err:") { 1 } else { 0 };
        Some((status, out))
    }
}

fn on_portal_request_trampoline(
    op: u16,
    data_ptr: *const u8,
    data_len: usize,
    _user_data: *mut libc::c_void,
) -> Option<Vec<u8>> {
    let (vm, cb, mid) = {
        let st = lock_unpoison(&BRIDGE_CB_STATE);
        (st.vm, st.cb_obj, st.on_portal_request_mid)
    };
    if vm.is_null() || cb.is_null() || mid.is_null() {
        return Some(Vec::new());
    }

    unsafe {
        let guard = AttachedEnv::acquire(vm)?;
        let env = guard.env;

        let data_len_j = JSize::try_from(data_len).ok()?;
        let jpayload = jni_new_byte_array(env, data_len_j);
        if jpayload.is_null() {
            if jni_exception_check(env) {
                jni_exception_clear(env);
            }
            return None;
        }
        if data_len_j > 0 && !data_ptr.is_null() {
            jni_set_byte_array_region(env, jpayload, 0, data_len_j, data_ptr.cast::<i8>());
            if jni_exception_check(env) {
                jni_exception_clear(env);
                jni_delete_local_ref(env, jpayload);
                return None;
            }
        }

        let args = [JValue { i: op as JInt }, JValue { l: jpayload }];
        let jresp = jni_call_object_method_a(env, cb, mid, args.as_ptr());
        jni_delete_local_ref(env, jpayload);
        if jni_exception_check(env) {
            jni_exception_clear(env);
            log_warn("CaracalJNI: onPortalRequest threw an exception");
            return None;
        }
        if jresp.is_null() {
            return Some(Vec::new());
        }

        let resp_len = jni_get_array_length(env, jresp);
        if resp_len < 0 || (resp_len as u32) > CTRL_MAX_CLIP_BYTES {
            jni_delete_local_ref(env, jresp);
            return None;
        }
        let mut out = vec![0u8; resp_len as usize];
        if resp_len > 0 {
            jni_get_byte_array_region(env, jresp, 0, resp_len, out.as_mut_ptr().cast::<i8>());
            if jni_exception_check(env) {
                jni_exception_clear(env);
                jni_delete_local_ref(env, jresp);
                return None;
            }
        }
        jni_delete_local_ref(env, jresp);
        Some(out)
    }
}

unsafe fn make_jstring_array(env: *mut JNIEnv, items: &[String]) -> JObjectArray {
    let str_cls = jni_find_class(env, c"java/lang/String".as_ptr());
    if str_cls.is_null() {
        if jni_exception_check(env) {
            jni_exception_clear(env);
        }
        return ptr::null_mut();
    }
    let arr = jni_new_object_array(env, items.len() as JSize, str_cls, ptr::null_mut());
    jni_delete_local_ref(env, str_cls);
    if arr.is_null() {
        if jni_exception_check(env) {
            jni_exception_clear(env);
        }
        return ptr::null_mut();
    }
    for (i, item) in items.iter().enumerate() {
        let Ok(cstr) = CString::new(item.as_str()) else {
            continue;
        };
        let js = jni_new_string_utf(env, cstr.as_ptr());
        if !js.is_null() {
            jni_set_object_array_element(env, arr, i as JSize, js);
            jni_delete_local_ref(env, js);
        }
    }
    arr
}

fn on_elevate_authorize_trampoline(
    flags: u16,
    cwd: &str,
    argv: &[String],
    env_list: &[String],
    _user_data: *mut libc::c_void,
) -> bridges::ElevateAuthResult {
    let (vm, cb, mid) = {
        let st = lock_unpoison(&BRIDGE_CB_STATE);
        (st.vm, st.cb_obj, st.on_elevate_authorize_mid)
    };
    if vm.is_null() || cb.is_null() || mid.is_null() {
        return bridges::ElevateAuthResult::Denied {
            status: caracal_proto::ELEVATE_STATUS_DISABLED,
            message: "sudo: elevation broker unavailable".to_owned(),
        };
    }

    unsafe {
        let Some(guard) = AttachedEnv::acquire(vm) else {
            return bridges::ElevateAuthResult::Denied {
                status: caracal_proto::ELEVATE_STATUS_DISABLED,
                message: "sudo: host attach failed".to_owned(),
            };
        };
        let jni_env = guard.env;
        let Ok(cwd_c) = CString::new(cwd) else {
            return bridges::ElevateAuthResult::Denied {
                status: caracal_proto::ELEVATE_STATUS_INVALID,
                message: "sudo: invalid cwd".to_owned(),
            };
        };
        let jcwd = jni_new_string_utf(jni_env, cwd_c.as_ptr());
        let jargv = make_jstring_array(jni_env, argv);
        let jenv = make_jstring_array(jni_env, env_list);
        if jcwd.is_null() || jargv.is_null() || jenv.is_null() {
            if !jcwd.is_null() {
                jni_delete_local_ref(jni_env, jcwd);
            }
            if !jargv.is_null() {
                jni_delete_local_ref(jni_env, jargv);
            }
            if !jenv.is_null() {
                jni_delete_local_ref(jni_env, jenv);
            }
            return bridges::ElevateAuthResult::Denied {
                status: caracal_proto::ELEVATE_STATUS_DISABLED,
                message: "sudo: out of memory".to_owned(),
            };
        }
        let args = [
            JValue {
                i: JInt::from(flags),
            },
            JValue { l: jcwd },
            JValue { l: jargv },
            JValue { l: jenv },
        ];
        let jresp = jni_call_object_method_a(jni_env, cb, mid, args.as_ptr());
        jni_delete_local_ref(jni_env, jcwd);
        jni_delete_local_ref(jni_env, jargv);
        jni_delete_local_ref(jni_env, jenv);
        if jni_exception_check(jni_env) {
            jni_exception_clear(jni_env);
            log_warn("CaracalJNI: onElevateAuthorize threw an exception");
            return bridges::ElevateAuthResult::Denied {
                status: caracal_proto::ELEVATE_STATUS_DENIED,
                message: "sudo: authorization error".to_owned(),
            };
        }
        let Some(parts) = read_jstring_array(jni_env, jresp) else {
            if !jresp.is_null() {
                jni_delete_local_ref(jni_env, jresp);
            }
            return bridges::ElevateAuthResult::Denied {
                status: caracal_proto::ELEVATE_STATUS_DISABLED,
                message: "sudo: elevation denied".to_owned(),
            };
        };
        jni_delete_local_ref(jni_env, jresp);
        let tag = parts.first().and_then(|s| s.to_str().ok()).unwrap_or("");
        if tag == "ALLOW" {
            let argc = parts
                .get(1)
                .and_then(|s| s.to_str().ok())
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or(0);
            if argc == 0 || 2 + argc > parts.len() {
                return bridges::ElevateAuthResult::Denied {
                    status: caracal_proto::ELEVATE_STATUS_INVALID,
                    message: "sudo: malformed allow response".to_owned(),
                };
            }
            let out_argv = parts[2..2 + argc].to_vec();
            let out_env = parts[2 + argc..].to_vec();
            bridges::ElevateAuthResult::Allow {
                argv: out_argv,
                env: out_env,
            }
        } else {
            let status = parts
                .get(1)
                .and_then(|s| s.to_str().ok())
                .and_then(|s| s.parse::<u16>().ok())
                .unwrap_or(caracal_proto::ELEVATE_STATUS_DENIED);
            let message = parts
                .get(2)
                .and_then(|s| s.to_str().ok())
                .unwrap_or("sudo: denied")
                .to_owned();
            bridges::ElevateAuthResult::Denied { status, message }
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_CaracalBridgesNative_nativeStartBridges(
    env: *mut JNIEnv,
    _clazz: JClass,
    caps_dir_str: JString,
    callback: JObject,
) -> JInt {
    if caps_dir_str.is_null() {
        return -libc::EINVAL;
    }
    let Some(caps_dir_cstr) = read_jstring_cstring(env, caps_dir_str) else {
        return -libc::ENOMEM;
    };
    let Ok(caps_dir) = caps_dir_cstr.to_str() else {
        return -libc::EINVAL;
    };

    let mut vm: *mut JavaVM = ptr::null_mut();
    if jni_get_java_vm(env, &mut vm) != JNI_OK {
        return -libc::EIO;
    }

    let mut new_cb: JObject = ptr::null_mut();
    let mut new_open_mid: JMethodId = ptr::null_mut();
    let mut new_close_mid: JMethodId = ptr::null_mut();
    let mut new_usb_mid: JMethodId = ptr::null_mut();
    let mut new_usb_req_mid: JMethodId = ptr::null_mut();
    let mut new_portal_mid: JMethodId = ptr::null_mut();
    let mut new_elevate_mid: JMethodId = ptr::null_mut();

    if !callback.is_null() {
        let cb_cls = jni_get_object_class(env, callback);
        if cb_cls.is_null() {
            return -libc::EINVAL;
        }

        new_open_mid = jni_get_method_id(env, cb_cls, c"onCameraOpen".as_ptr(), c"(III)V".as_ptr());
        if new_open_mid.is_null() {
            jni_exception_clear(env);
            jni_delete_local_ref(env, cb_cls);
            return -libc::ENOENT;
        }
        new_close_mid = jni_get_method_id(env, cb_cls, c"onCameraClose".as_ptr(), c"()V".as_ptr());
        if new_close_mid.is_null() {
            jni_exception_clear(env);
            jni_delete_local_ref(env, cb_cls);
            return -libc::ENOENT;
        }
        new_usb_mid = jni_get_method_id(
            env,
            cb_cls,
            c"onUsbListDevices".as_ptr(),
            c"()Ljava/lang/String;".as_ptr(),
        );
        if new_usb_mid.is_null() {
            jni_exception_clear(env);
            jni_delete_local_ref(env, cb_cls);
            return -libc::ENOENT;
        }
        new_usb_req_mid =
            jni_get_method_id(env, cb_cls, c"onUsbRequest".as_ptr(), c"(III[B)[B".as_ptr());
        if new_usb_req_mid.is_null() {
            jni_exception_clear(env);
        }
        new_portal_mid = jni_get_method_id(
            env,
            cb_cls,
            c"onPortalRequest".as_ptr(),
            c"(I[B)[B".as_ptr(),
        );
        if new_portal_mid.is_null() {
            jni_exception_clear(env);
            jni_delete_local_ref(env, cb_cls);
            return -libc::ENOENT;
        }
        new_elevate_mid = jni_get_method_id(
            env,
            cb_cls,
            c"onElevateAuthorize".as_ptr(),
            c"(ILjava/lang/String;[Ljava/lang/String;[Ljava/lang/String;)[Ljava/lang/String;"
                .as_ptr(),
        );
        if new_elevate_mid.is_null() {
            jni_exception_clear(env);
        }
        jni_delete_local_ref(env, cb_cls);

        new_cb = jni_new_global_ref(env, callback);
        if new_cb.is_null() {
            return -libc::ENOMEM;
        }
    }

    let (
        prev_vm,
        prev_cb,
        prev_open,
        prev_close,
        prev_usb,
        prev_usb_req,
        prev_portal,
        prev_elevate,
    ) = {
        let mut st = lock_unpoison(&BRIDGE_CB_STATE);
        let prev = (
            st.vm,
            st.cb_obj,
            st.on_camera_open_mid,
            st.on_camera_close_mid,
            st.on_usb_list_devices_mid,
            st.on_usb_request_mid,
            st.on_portal_request_mid,
            st.on_elevate_authorize_mid,
        );
        st.vm = vm;
        st.cb_obj = new_cb;
        st.on_camera_open_mid = new_open_mid;
        st.on_camera_close_mid = new_close_mid;
        st.on_usb_list_devices_mid = new_usb_mid;
        st.on_usb_request_mid = new_usb_req_mid;
        st.on_portal_request_mid = new_portal_mid;
        st.on_elevate_authorize_mid = new_elevate_mid;
        prev
    };

    let cbs = bridges::BridgeCallbacks {
        on_camera_open: Some(on_camera_open_trampoline),
        on_camera_close: Some(on_camera_close_trampoline),
        on_usb_list_devices: Some(on_usb_list_devices_trampoline),
        on_usb_request: (!new_usb_req_mid.is_null()).then_some(on_usb_request_trampoline),
        on_portal_request: Some(on_portal_request_trampoline),
        on_elevate_authorize: (!new_elevate_mid.is_null())
            .then_some(on_elevate_authorize_trampoline),
        user_data: ptr::null_mut(),
    };

    let rc = bridges::bridges_start(caps_dir, cbs);
    if rc != 0 {
        {
            let mut st = lock_unpoison(&BRIDGE_CB_STATE);
            st.vm = prev_vm;
            st.cb_obj = prev_cb;
            st.on_camera_open_mid = prev_open;
            st.on_camera_close_mid = prev_close;
            st.on_usb_list_devices_mid = prev_usb;
            st.on_usb_request_mid = prev_usb_req;
            st.on_portal_request_mid = prev_portal;
            st.on_elevate_authorize_mid = prev_elevate;
        }
        if !new_cb.is_null() {
            jni_delete_global_ref(env, new_cb);
        }
        return rc;
    }

    if !prev_cb.is_null() {
        jni_delete_global_ref(env, prev_cb);
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_CaracalBridgesNative_nativeStopBridges(
    env: *mut JNIEnv,
    _clazz: JClass,
) {
    // Join all accept and client threads before clearing and deleting the callback global ref.
    bridges::bridges_stop();

    let cb = {
        let mut st = lock_unpoison(&BRIDGE_CB_STATE);
        let obj = st.cb_obj;
        st.cb_obj = ptr::null_mut();
        st.on_camera_open_mid = ptr::null_mut();
        st.on_camera_close_mid = ptr::null_mut();
        st.on_usb_list_devices_mid = ptr::null_mut();
        st.on_usb_request_mid = ptr::null_mut();
        st.on_portal_request_mid = ptr::null_mut();
        st.on_elevate_authorize_mid = ptr::null_mut();
        obj
    };
    if !cb.is_null() {
        jni_delete_global_ref(env, cb);
    }
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_CaracalBridgesNative_nativePushCameraFrame(
    env: *mut JNIEnv,
    _clazz: JClass,
    frame_arr: JByteArray,
) -> JInt {
    if frame_arr.is_null() {
        return -libc::EINVAL;
    }
    let len = jni_get_array_length(env, frame_arr);
    if len <= 0 {
        return -libc::EINVAL;
    }
    if (len as usize) > bridges::MAX_CAMERA_FRAME_BYTES {
        return -libc::EMSGSIZE;
    }
    let mut frame = vec![0u8; len as usize];
    jni_get_byte_array_region(env, frame_arr, 0, len, frame.as_mut_ptr().cast::<i8>());
    if jni_exception_check(env) {
        jni_exception_clear(env);
        return -libc::EIO;
    }
    bridges::push_camera_frame(&frame)
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_CaracalBridgesNative_nativeGetCameraSessionCount(
    _env: *mut JNIEnv,
    _clazz: JClass,
) -> JInt {
    bridges::camera_session_count()
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_CaracalBridgesNative_nativeGetActiveCameraClients(
    _env: *mut JNIEnv,
    _clazz: JClass,
) -> JInt {
    bridges::active_camera_clients()
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_protocol_CaracalBridgesNative_nativeSendLateBind(
    env: *mut JNIEnv,
    _clazz: JClass,
    sock_path_str: JString,
    add: JBoolean,
    host_path_str: JString,
    guest_path_str: JString,
    read_only: JBoolean,
) -> JInt {
    if sock_path_str.is_null() || host_path_str.is_null() || guest_path_str.is_null() {
        return -libc::EINVAL;
    }
    let (Some(sock_cstr), Some(host_cstr), Some(guest_cstr)) = (
        read_jstring_cstring(env, sock_path_str),
        read_jstring_cstring(env, host_path_str),
        read_jstring_cstring(env, guest_path_str),
    ) else {
        return -libc::ENOMEM;
    };
    let (Ok(sock_path), Ok(host_path), Ok(guest_path)) =
        (sock_cstr.to_str(), host_cstr.to_str(), guest_cstr.to_str())
    else {
        return -libc::EINVAL;
    };
    bridges::send_late_bind(
        sock_path,
        add != JNI_FALSE,
        host_path,
        guest_path,
        read_only != JNI_FALSE,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_title_sanitization() {
        let mut out = [0u8; 129];
        sanitize_title_ascii(c"Hello\x01\xffWorld".as_ptr().cast(), &mut out);
        assert_eq!(&out[..13], b"Hello??World\0");

        let long = [b'A'; 200];
        sanitize_title_ascii(long.as_ptr(), &mut out);
        assert!(out[..128].iter().all(|&b| b == b'A'));
        assert_eq!(out[128], 0);
    }
}
