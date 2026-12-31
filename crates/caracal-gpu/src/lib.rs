#![allow(clippy::missing_safety_doc)]

pub mod server;
pub mod turnip;
pub mod venus_vtest;
pub mod vk_exec;
pub mod vulkan_probe;

use std::ffi::{CStr, CString};
use std::ptr;
use std::sync::Mutex;

use server::GpuServer;

// ============================================================================
// Android logcat helper (links liblog only on target_os = "android")
// ============================================================================

#[cfg(target_os = "android")]
const ANDROID_LOG_INFO: libc::c_int = 4;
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
            __android_log_write(prio, c"CaracalGpu".as_ptr(), c_msg.as_ptr());
        }
    }
}

#[inline]
fn log_info(msg: &str) {
    #[cfg(target_os = "android")]
    log_write(ANDROID_LOG_INFO, msg);
    #[cfg(not(target_os = "android"))]
    let _ = msg;
}

#[inline]
fn log_error(msg: &str) {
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
pub type JObject = *mut libc::c_void;
pub type JClass = JObject;
pub type JString = JObject;

/// C `JNIEnv` is a pointer to a pointer to the `JNINativeInterface` table.
pub type JNIEnv = *const *const libc::c_void;

// Exact indices verified against NDK 28.2.13676358 sysroot/usr/include/jni.h.
const JNI_ENV_NEW_STRING_UTF: usize = 167;
const JNI_ENV_GET_STRING_UTF_CHARS: usize = 169;
const JNI_ENV_RELEASE_STRING_UTF_CHARS: usize = 170;

#[inline]
unsafe fn jni_fn<F: Copy>(env: *mut JNIEnv, idx: usize) -> F {
    let table = *env;
    let slot = table.add(idx);
    ptr::read_unaligned(slot.cast::<F>())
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

unsafe fn read_jstring(env: *mut JNIEnv, s: JString) -> Option<String> {
    if env.is_null() || s.is_null() {
        return None;
    }
    let utf = jni_get_string_utf_chars(env, s, ptr::null_mut());
    if utf.is_null() {
        return None;
    }
    let owned = CStr::from_ptr(utf).to_string_lossy().into_owned();
    jni_release_string_utf_chars(env, s, utf);
    Some(owned)
}

// ============================================================================
// Global server state
// ============================================================================

struct GpuGlobalState {
    server: Option<GpuServer>,
    last_summary: String,
}

static GPU_STATE: Mutex<GpuGlobalState> = Mutex::new(GpuGlobalState {
    server: None,
    last_summary: String::new(),
});

fn lock_state() -> std::sync::MutexGuard<'static, GpuGlobalState> {
    GPU_STATE.lock().unwrap_or_else(|e| e.into_inner())
}

// ============================================================================
// CaracalGpuNative JNI exports
// ============================================================================

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_gpu_CaracalGpuNative_nativeStartGpuServer(
    env: *mut JNIEnv,
    _clazz: JClass,
    caps_dir_str: JString,
) -> JInt {
    let Some(caps_dir) = read_jstring(env, caps_dir_str) else {
        return -libc::EINVAL;
    };

    let mut state = lock_state();
    if state.server.is_some() {
        return -libc::EALREADY;
    }

    match GpuServer::start(&caps_dir, cfg!(target_os = "android")) {
        Ok(srv) => {
            let summary = srv.summary().to_string();
            log_info(&format!(
                "GPU host started at {caps_dir}/gpu.sock ({summary})"
            ));
            state.last_summary = summary;
            state.server = Some(srv);
            0
        }
        Err(rc) => {
            log_error(&format!("Failed to start GPU host at {caps_dir}: rc={rc}"));
            rc
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_gpu_CaracalGpuNative_nativeStopGpuServer(
    _env: *mut JNIEnv,
    _clazz: JClass,
) {
    let server = {
        let mut state = lock_state();
        state.server.take()
    };
    if let Some(mut srv) = server {
        srv.stop();
        log_info("GPU host stopped");
    }
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_gpu_CaracalGpuNative_nativeGetGpuSummary(
    env: *mut JNIEnv,
    _clazz: JClass,
) -> JString {
    if env.is_null() {
        return ptr::null_mut();
    }
    let summary = {
        let state = lock_state();
        if let Some(ref srv) = state.server {
            srv.summary().to_string()
        } else if !state.last_summary.is_empty() {
            state.last_summary.clone()
        } else {
            String::from("stopped")
        }
    };
    let c_summary =
        CString::new(summary.replace('\0', " ")).unwrap_or_else(|_| CString::from(c"error"));
    jni_new_string_utf(env, c_summary.as_ptr())
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_gpu_CaracalGpuNative_nativeGetActiveClients(
    _env: *mut JNIEnv,
    _clazz: JClass,
) -> JInt {
    let state = lock_state();
    state.server.as_ref().map_or(0, GpuServer::active_clients)
}

#[no_mangle]
pub unsafe extern "C" fn Java_dev_caracal_gpu_CaracalGpuNative_nativeGetRequestCount(
    _env: *mut JNIEnv,
    _clazz: JClass,
) -> JLong {
    let state = lock_state();
    state
        .server
        .as_ref()
        .map_or(0, |s| s.request_count().min(i64::MAX as u64) as JLong)
}
