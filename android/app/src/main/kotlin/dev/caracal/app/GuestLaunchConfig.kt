package dev.caracal.app

import java.io.File

internal fun resolveEffectiveLaunchExec(exec: String): String {
    val trimmed = exec.trim()
    return when {
        trimmed == "mpv" -> "mpv --player-operation-mode=pseudo-gui"
        trimmed == "chromium" || trimmed.startsWith("chromium ") -> {
            val extras = buildList {
                if ("--no-zygote" !in trimmed) add("--no-zygote")
                if ("--disable-gpu-sandbox" !in trimmed) add("--disable-gpu-sandbox")
            }
            if (extras.isEmpty()) trimmed else "$trimmed ${extras.joinToString(" ")}"
        }
        trimmed.startsWith("foot -e ") && (trimmed.contains(" --version") || trimmed.contains(" --help")) ->
            "foot --hold -e " + trimmed.removePrefix("foot -e ")
        else -> trimmed
    }
}

internal fun resolveQuirkLaunchEnv(quirkProfile: String, rootfsDir: File): Map<String, String> = buildMap {
    when (quirkProfile) {
        "qt-wayland" -> put("QT_QPA_PLATFORM", "wayland;xcb")
        "gecko-wayland" -> {
            put("MOZ_ENABLE_WAYLAND", "1")
            put("MOZ_DISABLE_CONTENT_SANDBOX", "1")
            put("MOZ_DISABLE_RDD_SANDBOX", "1")
            put("MOZ_DISABLE_GMP_SANDBOX", "1")
        }
        "chromium-ozone",
        "electron-ozone" -> {
            put("OZONE_PLATFORM", "wayland")
            put("ELECTRON_OZONE_PLATFORM_HINT", "wayland")
            put("NO_AT_BRIDGE", "1")
        }
        "gtk-xwayland" -> {
            put("GDK_BACKEND", "wayland,x11")
            put("DISPLAY", ":1")
        }
        "x11-xwayland" -> {
            put("GDK_BACKEND", "x11")
            put("DISPLAY", ":1")
        }
    }
    if (File(rootfsDir, "usr/bin/Xwayland").isFile && "DISPLAY" !in this) {
        put("DISPLAY", ":1")
    }
    if (!File(rootfsDir, "usr/share/vulkan/icd.d/virtio_icd.json").isFile) {
        put("LIBGL_ALWAYS_SOFTWARE", "1")
    }
}

internal fun resolveExtraRuntimePackages(spec: CatalogManager.ResolvedAppSpec): List<String> {
    val extras = LinkedHashSet<String>()
    val existing = spec.packages.toSet()
    if (spec.exec == "foot" || spec.exec.startsWith("foot ")) {
        if ("foot" !in existing) extras.add("foot")
        if ("foot-terminfo" !in existing) extras.add("foot-terminfo")
    }
    if (spec.app.quirkProfile == "qt-wayland") {
        if ("qt6-wayland" !in existing) extras.add("qt6-wayland")
        if ("qtwayland5" !in existing) extras.add("qtwayland5")
    }
    if (spec.app.quirkProfile in setOf("gtk-xwayland", "x11-xwayland", "gl-wayland")) {
        if ("xwayland" !in existing) extras.add("xwayland")
    }
    return extras.toList()
}
