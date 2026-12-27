#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum DisplayMode {
    Wayland,
    Xwayland,
}

impl DisplayMode {
    pub fn as_str(self) -> &'static str {
        match self {
            DisplayMode::Wayland => "wayland",
            DisplayMode::Xwayland => "xwayland",
        }
    }
}

#[derive(Copy, Clone, Debug)]
pub struct AppQuirkProfile {
    pub name: &'static str,
    pub display_mode: DisplayMode,
    pub scale_hint: f32,
    pub env_vars: &'static [(&'static str, &'static str)],
    pub gpu_ozone_flags: &'static [&'static str],
}

pub const QUIRK_PROFILES: &[AppQuirkProfile] = &[
    AppQuirkProfile {
        name: "chromium",
        display_mode: DisplayMode::Wayland,
        scale_hint: 1.0,
        env_vars: &[
            ("OZONE_PLATFORM", "wayland"),
            ("CHROME_DESKTOP", "chromium.desktop"),
            ("GDK_BACKEND", "wayland"),
        ],
        gpu_ozone_flags: &[
            "--ozone-platform=wayland",
            "--enable-features=UseOzonePlatform",
            "--enable-webgl",
            "--ignore-gpu-blocklist",
            "--no-sandbox",
            "--no-zygote",
            "--disable-gpu-sandbox",
        ],
    },
    AppQuirkProfile {
        name: "vscode",
        display_mode: DisplayMode::Wayland,
        scale_hint: 1.0,
        env_vars: &[
            ("ELECTRON_OZONE_PLATFORM_HINT", "wayland"),
            ("GDK_BACKEND", "wayland"),
            ("NO_AT_BRIDGE", "1"),
        ],
        gpu_ozone_flags: &[
            "--ozone-platform=wayland",
            "--enable-features=UseOzonePlatform,WaylandWindowDecorations",
            "--no-sandbox",
            "--no-zygote",
            "--disable-gpu-sandbox",
        ],
    },
    AppQuirkProfile {
        name: "libreoffice",
        display_mode: DisplayMode::Wayland,
        scale_hint: 1.0,
        env_vars: &[
            ("SAL_USE_VCLPLUGIN", "gtk3"),
            ("GDK_BACKEND", "wayland"),
            ("OOO_FORCE_DESKTOP", "gnome"),
        ],
        gpu_ozone_flags: &["--norestore"],
    },
    AppQuirkProfile {
        name: "jetbrains",
        display_mode: DisplayMode::Xwayland,
        scale_hint: 1.0,
        env_vars: &[
            ("GDK_BACKEND", "x11"),
            ("_JAVA_AWT_WM_NONREPARENTING", "1"),
            ("AWT_TOOLKIT", "XToolkit"),
            ("CARACAL_XWAYLAND", "1"),
        ],
        gpu_ozone_flags: &["-Dawt.toolkit.name=XToolkit", "-Dsun.java2d.opengl=false"],
    },
    AppQuirkProfile {
        name: "blender",
        display_mode: DisplayMode::Wayland,
        scale_hint: 1.0,
        env_vars: &[
            ("GALLIUM_DRIVER", "zink"),
            ("MESA_GL_VERSION_OVERRIDE", "4.6"),
            (
                "VK_ICD_FILENAMES",
                "/usr/share/vulkan/icd.d/virtio_icd.json",
            ),
        ],
        gpu_ozone_flags: &["--gpu-backend", "opengl"],
    },
];

pub fn find_profile(app: &str) -> Option<&'static AppQuirkProfile> {
    let lower = app.to_ascii_lowercase();
    let canonical = match lower.as_str() {
        "chrome"
        | "google-chrome"
        | "google-chrome-stable"
        | "google-chrome-beta"
        | "google-chrome-unstable"
        | "chromium-browser" => "chromium",
        _ => lower.as_str(),
    };
    QUIRK_PROFILES
        .iter()
        .find(|p| p.name.eq_ignore_ascii_case(canonical))
}

pub fn print_all_quirks() {
    for p in QUIRK_PROFILES {
        println!(
            "app={} display={} scale={:.1}",
            p.name,
            p.display_mode.as_str(),
            p.scale_hint
        );
        if !p.env_vars.is_empty() {
            let envs: Vec<String> = p.env_vars.iter().map(|(k, v)| format!("{k}={v}")).collect();
            println!("  env: {}", envs.join(" "));
        }
        if !p.gpu_ozone_flags.is_empty() {
            println!("  flags: {}", p.gpu_ozone_flags.join(" "));
        }
    }
}

pub fn print_quirk_env(app: &str) -> bool {
    let Some(p) = find_profile(app) else {
        return false;
    };
    for (k, v) in p.env_vars {
        println!("{k}={v}");
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_expected_profiles_present() {
        for name in ["chromium", "vscode", "libreoffice", "jetbrains", "blender"] {
            assert!(find_profile(name).is_some(), "missing profile {name}");
        }
        assert!(find_profile("unknown-app").is_none());
        assert_eq!(
            find_profile("JetBrains").unwrap().display_mode,
            DisplayMode::Xwayland
        );
        assert_eq!(
            find_profile("CHROMIUM").unwrap().display_mode,
            DisplayMode::Wayland
        );
        for alias in [
            "google-chrome",
            "google-chrome-stable",
            "chrome",
            "chromium-browser",
        ] {
            let p = find_profile(alias).expect("chrome alias must resolve");
            assert_eq!(p.name, "chromium");
            assert_eq!(p.display_mode, DisplayMode::Wayland);
            assert!(p.gpu_ozone_flags.contains(&"--no-sandbox"));
            assert!(p.gpu_ozone_flags.contains(&"--no-zygote"));
            assert!(p.gpu_ozone_flags.contains(&"--disable-gpu-sandbox"));
        }
        assert_eq!(DisplayMode::Wayland.as_str(), "wayland");
        assert_eq!(DisplayMode::Xwayland.as_str(), "xwayland");
        for profile in QUIRK_PROFILES {
            assert!(
                !profile.env_vars.is_empty(),
                "empty env for {}",
                profile.name
            );
            assert!(
                !profile.gpu_ozone_flags.is_empty(),
                "empty flags for {}",
                profile.name
            );
            assert!(print_quirk_env(profile.name));
        }
        assert!(!print_quirk_env("no-such-app"));
    }
}
