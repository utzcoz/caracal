use core::ffi::{c_char, c_void, CStr};
use core::mem::zeroed;
use core::ptr;

const VK_SUCCESS: i32 = 0;
const VK_STRUCTURE_TYPE_APPLICATION_INFO: u32 = 0;
const VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO: u32 = 1;
const VK_API_VERSION_1_0: u32 = 1 << 22;
const VK_MAX_PHYSICAL_DEVICE_NAME_SIZE: usize = 256;
const VK_PROPS_TAIL_SIZE: usize = 1024;
const MAX_ENUM_DEVICES: usize = 16;

const VK_DEVICE_TYPE_INTEGRATED_GPU: u32 = 1;
const VK_DEVICE_TYPE_DISCRETE_GPU: u32 = 2;
const VK_DEVICE_TYPE_VIRTUAL_GPU: u32 = 3;
const VK_DEVICE_TYPE_CPU: u32 = 4;

type VkInstance = *mut c_void;
type VkPhysicalDevice = *mut c_void;

#[repr(C)]
struct VkApplicationInfo {
    s_type: u32,
    p_next: *const c_void,
    p_application_name: *const c_char,
    application_version: u32,
    p_engine_name: *const c_char,
    engine_version: u32,
    api_version: u32,
}

#[repr(C)]
struct VkInstanceCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    p_application_info: *const VkApplicationInfo,
    enabled_layer_count: u32,
    pp_enabled_layer_names: *const *const c_char,
    enabled_extension_count: u32,
    pp_enabled_extension_names: *const *const c_char,
}

#[repr(C)]
struct VkPhysicalDevicePropertiesBuf {
    api_version: u32,
    driver_version: u32,
    vendor_id: u32,
    device_id: u32,
    device_type: u32,
    device_name: [u8; VK_MAX_PHYSICAL_DEVICE_NAME_SIZE],
    // Generous tail buffer covering pipelineCacheUUID, VkPhysicalDeviceLimits,
    // VkPhysicalDeviceSparseProperties, and any vendor extensions without overflow.
    tail: [u8; VK_PROPS_TAIL_SIZE],
}

type PfnVkCreateInstance =
    unsafe extern "C" fn(*const VkInstanceCreateInfo, *const c_void, *mut VkInstance) -> i32;
type PfnVkEnumeratePhysicalDevices =
    unsafe extern "C" fn(VkInstance, *mut u32, *mut VkPhysicalDevice) -> i32;
type PfnVkGetPhysicalDeviceProperties =
    unsafe extern "C" fn(VkPhysicalDevice, *mut VkPhysicalDevicePropertiesBuf);
type PfnVkDestroyInstance = unsafe extern "C" fn(VkInstance, *const c_void);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VulkanInfo {
    pub vulkan: bool,
    pub api_version: u32,
    pub vendor_id: u32,
    pub device_id: u32,
    pub device_type: u32,
    pub device_name: String,
    pub ahb_supported: bool,
}

impl VulkanInfo {
    pub fn software_fallback() -> Self {
        Self {
            vulkan: false,
            api_version: 0,
            vendor_id: 0,
            device_id: 0,
            device_type: 0,
            device_name: String::from("software"),
            ahb_supported: cfg!(target_os = "android"),
        }
    }

    pub fn api_version_string(&self) -> String {
        if self.api_version == 0 {
            return String::from("0.0.0");
        }
        let major = (self.api_version >> 22) & 0x7f;
        let minor = (self.api_version >> 12) & 0x3ff;
        let patch = self.api_version & 0xfff;
        format!("{major}.{minor}.{patch}")
    }

    pub fn caps_string(&self, ahb_enabled: bool) -> String {
        self.caps_string_with_exec(ahb_enabled, false)
    }

    pub fn caps_string_with_exec(&self, ahb_enabled: bool, vk_3d_ready: bool) -> String {
        self.caps_string_with_features(ahb_enabled, vk_3d_ready, false)
    }

    pub fn caps_string_with_features(
        &self,
        ahb_enabled: bool,
        vk_3d_ready: bool,
        venus_vtest_ready: bool,
    ) -> String {
        let safe_name = sanitize_caps_value(&self.device_name);
        let ahb = ahb_enabled && self.ahb_supported;
        let turnip = crate::turnip::probe_turnip_for_device(self.vendor_id, &self.device_name)
            .as_caps_value();
        let exec = if vk_3d_ready {
            "vk_3d+ahb_sync"
        } else {
            "ahb_sync"
        };
        let venus = if venus_vtest_ready {
            "ready"
        } else {
            "unavailable"
        };
        format!(
            "vulkan={};device={};ahb={};api={};vendor=0x{:04x};devid=0x{:04x};turnip={};execbuffer={exec};venus_vtest={venus}",
            self.vulkan,
            safe_name,
            ahb,
            self.api_version_string(),
            self.vendor_id,
            self.device_id,
            turnip
        )
    }

    pub fn summary_string(&self, ahb_enabled: bool) -> String {
        self.caps_string(ahb_enabled)
    }
}

fn sanitize_caps_value(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c == ';' || c == '\n' || c == '\r' || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    if cleaned.is_empty() {
        String::from("unknown")
    } else {
        cleaned
    }
}

fn device_type_rank(device_type: u32) -> u8 {
    match device_type {
        VK_DEVICE_TYPE_DISCRETE_GPU => 4,
        VK_DEVICE_TYPE_INTEGRATED_GPU => 3,
        VK_DEVICE_TYPE_VIRTUAL_GPU => 2,
        VK_DEVICE_TYPE_CPU => 1,
        _ => 0,
    }
}

struct DlLib(*mut c_void);

impl DlLib {
    fn open_vulkan() -> Option<Self> {
        let candidates = [c"libvulkan.so", c"libvulkan.so.1"];
        for name in candidates {
            let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
            if !handle.is_null() {
                return Some(Self(handle));
            }
        }
        None
    }

    unsafe fn sym<T: Copy>(&self, name: &CStr) -> Option<T> {
        let ptr = libc::dlsym(self.0, name.as_ptr());
        if ptr.is_null() {
            return None;
        }
        Some(core::mem::transmute_copy(&ptr))
    }
}

impl Drop for DlLib {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                libc::dlclose(self.0);
            }
        }
    }
}

struct VkInstanceGuard {
    instance: VkInstance,
    destroy: PfnVkDestroyInstance,
}

impl Drop for VkInstanceGuard {
    fn drop(&mut self) {
        if !self.instance.is_null() {
            unsafe {
                (self.destroy)(self.instance, ptr::null());
            }
        }
    }
}

fn parse_device_name(bytes: &[u8; VK_MAX_PHYSICAL_DEVICE_NAME_SIZE]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

pub fn probe_vulkan() -> VulkanInfo {
    let Some(lib) = DlLib::open_vulkan() else {
        return VulkanInfo::software_fallback();
    };

    let (create_fn, enum_fn, props_fn, destroy_fn): (
        PfnVkCreateInstance,
        PfnVkEnumeratePhysicalDevices,
        PfnVkGetPhysicalDeviceProperties,
        PfnVkDestroyInstance,
    ) = unsafe {
        let (Some(c), Some(e), Some(p), Some(d)) = (
            lib.sym(c"vkCreateInstance"),
            lib.sym(c"vkEnumeratePhysicalDevices"),
            lib.sym(c"vkGetPhysicalDeviceProperties"),
            lib.sym(c"vkDestroyInstance"),
        ) else {
            return VulkanInfo::software_fallback();
        };
        (c, e, p, d)
    };

    let app_info = VkApplicationInfo {
        s_type: VK_STRUCTURE_TYPE_APPLICATION_INFO,
        p_next: ptr::null(),
        p_application_name: c"caracal-gpu".as_ptr(),
        application_version: 1,
        p_engine_name: c"caracal".as_ptr(),
        engine_version: 1,
        api_version: VK_API_VERSION_1_0,
    };
    let create_info = VkInstanceCreateInfo {
        s_type: VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO,
        p_next: ptr::null(),
        flags: 0,
        p_application_info: &app_info,
        enabled_layer_count: 0,
        pp_enabled_layer_names: ptr::null(),
        enabled_extension_count: 0,
        pp_enabled_extension_names: ptr::null(),
    };

    let mut instance: VkInstance = ptr::null_mut();
    let rc = unsafe { create_fn(&create_info, ptr::null(), &mut instance) };
    if rc != VK_SUCCESS || instance.is_null() {
        return VulkanInfo::software_fallback();
    }
    let guard = VkInstanceGuard {
        instance,
        destroy: destroy_fn,
    };

    let mut count: u32 = 0;
    let rc = unsafe { enum_fn(guard.instance, &mut count, ptr::null_mut()) };
    if rc != VK_SUCCESS || count == 0 {
        return VulkanInfo::software_fallback();
    }

    let capped = (count as usize).min(MAX_ENUM_DEVICES);
    let mut devices = vec![ptr::null_mut(); capped];
    let mut fetched = capped as u32;
    let rc = unsafe { enum_fn(guard.instance, &mut fetched, devices.as_mut_ptr()) };
    if rc < VK_SUCCESS || fetched == 0 {
        return VulkanInfo::software_fallback();
    }

    let mut best: Option<(u8, VulkanInfo)> = None;
    for &dev in &devices[..(fetched as usize).min(capped)] {
        if dev.is_null() {
            continue;
        }
        let mut props: VkPhysicalDevicePropertiesBuf = unsafe { zeroed() };
        unsafe { props_fn(dev, &mut props) };
        let candidate = VulkanInfo {
            vulkan: true,
            api_version: props.api_version,
            vendor_id: props.vendor_id,
            device_id: props.device_id,
            device_type: props.device_type,
            device_name: parse_device_name(&props.device_name),
            ahb_supported: cfg!(target_os = "android"),
        };
        let rank = device_type_rank(candidate.device_type);
        let replace = match &best {
            None => true,
            Some((best_rank, _)) => rank > *best_rank,
        };
        if replace {
            best = Some((rank, candidate));
        }
    }

    best.map(|(_, info)| info)
        .unwrap_or_else(VulkanInfo::software_fallback)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_never_panics_and_formats_caps() {
        let info = probe_vulkan();
        let caps = info.caps_string(false);
        assert!(caps.starts_with("vulkan="));
        assert!(caps.contains(";device="));
        assert!(caps.contains(";ahb="));
        assert!(caps.contains(";turnip="));
        assert!(caps.contains(";execbuffer=ahb_sync"));
        assert!(caps.contains(";venus_vtest=unavailable"));
        assert!(info
            .caps_string_with_exec(false, true)
            .contains(";execbuffer=vk_3d+ahb_sync"));
        let full = info.caps_string_with_features(false, true, true);
        assert!(full.contains(";execbuffer=vk_3d+ahb_sync"));
        assert!(full.contains(";venus_vtest=ready"));
    }

    #[test]
    fn fallback_caps_format() {
        let fb = VulkanInfo::software_fallback();
        assert!(!fb.vulkan);
        assert_eq!(fb.device_name, "software");
        assert!(fb
            .caps_string(true)
            .contains("vulkan=false;device=software;"));
    }

    #[test]
    fn sanitize_replaces_delimiters() {
        assert_eq!(sanitize_caps_value("GPU;Test\nName"), "GPU_Test_Name");
        assert_eq!(sanitize_caps_value(""), "unknown");
    }
}
