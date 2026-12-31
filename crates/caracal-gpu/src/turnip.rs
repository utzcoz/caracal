use std::env;
use std::ffi::CString;

/// Environment variable that explicitly enables the experimental Adreno Turnip/KGSL probe.
pub const TURNIP_ENV_VAR: &str = "CARACAL_EXPERIMENTAL_TURNIP";

/// Default Qualcomm KGSL character device node path.
pub const KGSL_DEVICE_PATH: &str = "/dev/kgsl-3d0";

/// Qualcomm PCI/Vulkan vendor ID used to gate automatic Turnip/KGSL probing.
pub const QUALCOMM_VENDOR_ID: u32 = 0x5143;

/// Result of the experimental opt-in Turnip/KGSL device probe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnipStatus {
    /// Opt-in environment variable is not set to `"1"`; device path was not accessed.
    Disabled,
    /// Device node exists and is readable/writable by the current process.
    Available,
    /// Device node is absent or unavailable.
    NotPresent,
    /// Device node exists, but access was denied by permissions or SELinux policy.
    PermissionDenied,
}

impl TurnipStatus {
    /// Compact status value emitted in `turnip=<status>` capability strings.
    pub fn as_caps_value(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::Available => "available",
            Self::NotPresent => "absent",
            Self::PermissionDenied => "denied",
        }
    }
}

/// Returns `true` only when `val` is exactly `Some("1")`.
#[inline]
pub fn is_enabled_value(val: Option<&str>) -> bool {
    val == Some("1")
}

/// Returns `true` only when `CARACAL_EXPERIMENTAL_TURNIP=1` is set in the environment.
pub fn is_enabled() -> bool {
    is_enabled_value(env::var(TURNIP_ENV_VAR).ok().as_deref())
}

/// Maps an `access(2)` errno to a `TurnipStatus`.
#[inline]
pub fn classify_access_errno(errno: i32) -> TurnipStatus {
    match errno {
        libc::EACCES | libc::EPERM => TurnipStatus::PermissionDenied,
        _ => TurnipStatus::NotPresent,
    }
}

/// Probes `path` via `access(path, R_OK | W_OK)` without opening the device.
pub fn probe_kgsl_path(path: &str) -> TurnipStatus {
    let Ok(c_path) = CString::new(path) else {
        return TurnipStatus::NotPresent;
    };
    let rc = unsafe { libc::access(c_path.as_ptr(), libc::R_OK | libc::W_OK) };
    if rc == 0 {
        TurnipStatus::Available
    } else {
        let errno = std::io::Error::last_os_error()
            .raw_os_error()
            .unwrap_or(libc::ENOENT);
        classify_access_errno(errno)
    }
}

/// Probes `path` only if `enabled` is `true`; otherwise returns `Disabled` immediately
/// without issuing any filesystem syscall.
pub fn probe_turnip_with(enabled: bool, path: &str) -> TurnipStatus {
    if !enabled {
        return TurnipStatus::Disabled;
    }
    probe_kgsl_path(path)
}

/// Extracts the numeric Adreno GPU model from a Vulkan `deviceName` string
/// (e.g., `"Adreno (TM) 750"` -> `Some(750)`).
pub fn parse_adreno_model(device_name: &str) -> Option<u32> {
    let lower = device_name.to_ascii_lowercase();
    let idx = lower.find("adreno")?;
    let tail = &lower[idx + "adreno".len()..];
    let digits: String = tail
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse::<u32>().ok()
    }
}

/// Returns `true` for Qualcomm Adreno 6xx/7xx devices where Mesa Turnip over KGSL
/// is prioritized ahead of Venus. Adreno 8xx stays on Venus via the host driver
/// until Mesa Turnip support matures.
pub fn is_supported_turnip_adreno(vendor_id: u32, device_name: &str) -> bool {
    vendor_id == QUALCOMM_VENDOR_ID && matches!(parse_adreno_model(device_name), Some(600..=799))
}

/// Probes `path` using `env_val` override (`Some("0")` disables, `Some("1")` forces)
/// or automatic Adreno 6xx/7xx detection when `env_val` is unset.
pub fn probe_turnip_for_device_with(
    env_val: Option<&str>,
    vendor_id: u32,
    device_name: &str,
    path: &str,
) -> TurnipStatus {
    match env_val {
        Some("0") => TurnipStatus::Disabled,
        Some("1") => probe_kgsl_path(path),
        _ => {
            if is_supported_turnip_adreno(vendor_id, device_name) {
                probe_kgsl_path(path)
            } else {
                TurnipStatus::Disabled
            }
        }
    }
}

/// Runs the Turnip/KGSL probe automatically on supported Adreno 6xx/7xx devices,
/// or as overridden by `CARACAL_EXPERIMENTAL_TURNIP` (`"0"` disables, `"1"` forces).
pub fn probe_turnip_for_device(vendor_id: u32, device_name: &str) -> TurnipStatus {
    probe_turnip_for_device_with(
        env::var(TURNIP_ENV_VAR).ok().as_deref(),
        vendor_id,
        device_name,
        KGSL_DEVICE_PATH,
    )
}

/// Runs the experimental Turnip/KGSL probe if and only if `CARACAL_EXPERIMENTAL_TURNIP=1`.
///
/// OFF by default: never calls `access()` or `open()` on `/dev/kgsl-3d0` unless opted in.
pub fn probe_turnip() -> TurnipStatus {
    probe_turnip_with(is_enabled(), KGSL_DEVICE_PATH)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_caps_value_matches_contract() {
        assert_eq!(TurnipStatus::Disabled.as_caps_value(), "disabled");
        assert_eq!(TurnipStatus::Available.as_caps_value(), "available");
        assert_eq!(TurnipStatus::NotPresent.as_caps_value(), "absent");
        assert_eq!(TurnipStatus::PermissionDenied.as_caps_value(), "denied");
    }

    #[test]
    fn default_off_never_probes() {
        assert!(!is_enabled_value(None));
        assert!(!is_enabled_value(Some("")));
        assert!(!is_enabled_value(Some("0")));
        assert!(!is_enabled_value(Some("true")));
        assert!(!is_enabled_value(Some("yes")));
        assert!(!is_enabled_value(Some(" 1")));
        assert!(is_enabled_value(Some("1")));

        // Even for a path that exists, disabled mode must short-circuit to Disabled.
        assert_eq!(
            probe_turnip_with(false, "/dev/null"),
            TurnipStatus::Disabled
        );
        assert_eq!(
            probe_turnip_with(false, KGSL_DEVICE_PATH),
            TurnipStatus::Disabled
        );
        if !is_enabled() {
            assert_eq!(probe_turnip(), TurnipStatus::Disabled);
        }
    }

    #[test]
    fn opt_in_with_nonexistent_path_returns_not_present() {
        assert_eq!(
            probe_turnip_with(true, "/dev/caracal-nonexistent-kgsl-3d0"),
            TurnipStatus::NotPresent
        );
    }

    #[test]
    fn opt_in_never_panics_on_edge_paths() {
        for path in ["", "/bad\0path", KGSL_DEVICE_PATH, "/dev/null"] {
            let status = probe_turnip_with(true, path);
            assert!(matches!(
                status,
                TurnipStatus::Available | TurnipStatus::NotPresent | TurnipStatus::PermissionDenied
            ));
        }
        assert_eq!(
            classify_access_errno(libc::EACCES),
            TurnipStatus::PermissionDenied
        );
        assert_eq!(
            classify_access_errno(libc::EPERM),
            TurnipStatus::PermissionDenied
        );
        assert_eq!(
            classify_access_errno(libc::ENOENT),
            TurnipStatus::NotPresent
        );
        assert_eq!(
            classify_access_errno(libc::ENODEV),
            TurnipStatus::NotPresent
        );
    }

    #[test]
    fn parse_adreno_model_and_support_gate() {
        assert_eq!(parse_adreno_model("Adreno (TM) 750"), Some(750));
        assert_eq!(parse_adreno_model("Adreno 650"), Some(650));
        assert_eq!(parse_adreno_model("Qualcomm Adreno(TM) 735"), Some(735));
        assert_eq!(parse_adreno_model("Adreno (TM) 830"), Some(830));
        assert_eq!(parse_adreno_model("Mali-G715 MC7"), None);

        for name in [
            "Adreno (TM) 619",
            "Adreno 650",
            "Adreno (TM) 740",
            "Adreno (TM) 750",
        ] {
            assert!(is_supported_turnip_adreno(QUALCOMM_VENDOR_ID, name));
        }
        assert!(!is_supported_turnip_adreno(
            QUALCOMM_VENDOR_ID,
            "Adreno 540"
        ));
        assert!(!is_supported_turnip_adreno(
            QUALCOMM_VENDOR_ID,
            "Adreno (TM) 830"
        ));
        assert!(!is_supported_turnip_adreno(
            QUALCOMM_VENDOR_ID,
            "Adreno unknown"
        ));
        assert!(!is_supported_turnip_adreno(0x13b5, "Adreno 750"));
    }

    #[test]
    fn probe_turnip_for_device_respects_auto_and_overrides() {
        // Auto mode skips non-Qualcomm / Mali GPUs without touching the path.
        assert_eq!(
            probe_turnip_for_device_with(None, 0x13b5, "Mali-G715 MC7", "/dev/null"),
            TurnipStatus::Disabled
        );
        // Auto mode probes supported Adreno 6xx/7xx GPUs.
        assert_eq!(
            probe_turnip_for_device_with(None, QUALCOMM_VENDOR_ID, "Adreno (TM) 750", "/dev/null"),
            TurnipStatus::Available
        );
        assert_eq!(
            probe_turnip_for_device_with(
                None,
                QUALCOMM_VENDOR_ID,
                "Adreno (TM) 750",
                "/dev/caracal-nonexistent-kgsl-3d0"
            ),
            TurnipStatus::NotPresent
        );
        // Explicit "0" disables even on supported Adreno 750.
        assert_eq!(
            probe_turnip_for_device_with(
                Some("0"),
                QUALCOMM_VENDOR_ID,
                "Adreno (TM) 750",
                "/dev/null"
            ),
            TurnipStatus::Disabled
        );
        // Explicit "1" forces probe even on non-Adreno GPUs.
        assert_eq!(
            probe_turnip_for_device_with(Some("1"), 0x13b5, "Mali-G715 MC7", "/dev/null"),
            TurnipStatus::Available
        );
    }
}
