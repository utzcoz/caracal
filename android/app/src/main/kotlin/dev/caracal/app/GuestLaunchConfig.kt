package dev.caracal.app

import java.io.File

private val CHROMIUM_FAMILY_EXECUTABLES =
    setOf(
        "chromium",
        "chromium-browser",
        "google-chrome",
        "google-chrome-stable",
        "google-chrome-beta",
        "google-chrome-unstable",
        "chrome",
        "code",
        "code-insiders",
        "bytedance-lark-stable",
        "bytedance-lark",
        "qq",
    )

private val CHROMIUM_QUIRK_PROFILES = setOf("chromium-ozone", "electron-ozone")

// LinuxQQ preloads major.node inside Chromium's zygote so renderers expose
// process._linkedBinding("major"); passing --no-zygote leaves the login window blank.
private val ZYGOTE_REQUIRED_EXECUTABLES = setOf("qq")

// LinuxQQ's out-of-process software GPU process intermittently deadlocks startup
// before mapping the first window under tracebox; --in-process-gpu avoids the race.
private val IN_PROCESS_GPU_EXECUTABLES = setOf("qq")

private val WINE_EXECUTABLES = setOf("wine", "winecfg")

internal const val QTWEBENGINE_CHROMIUM_FLAGS_DEFAULT = "--no-sandbox --no-zygote --disable-gpu-sandbox"
internal const val QTWEBENGINE_SOFTWARE_GPU_FLAGS = "--disable-gpu --disable-gpu-compositing"

private val EXACT_LAUNCH_REWRITES =
    mapOf(
        "mpv" to "mpv --player-operation-mode=pseudo-gui",
        "mc" to "mc --nosubshell",
        "foot -e mc" to "foot -e mc --nosubshell",
    )

internal fun resolveEffectiveLaunchExec(
    exec: String,
    quirkProfile: String = "",
    hasHardwareVulkanIcd: Boolean = true,
    extraArgs: List<String> = emptyList(),
): String {
    val trimmed = exec.trim()
    val quotedArgs = extraArgs.joinToString(" ") { AppStoreManager.shellQuote(it) }
    val exactRewrite = EXACT_LAUNCH_REWRITES[trimmed]
    return if (exactRewrite != null) {
        if (quotedArgs.isEmpty()) exactRewrite else "$exactRewrite $quotedArgs"
    } else {
        val execWithArgs = if (quotedArgs.isEmpty()) trimmed else "$trimmed $quotedArgs"
        buildEffectiveExecForApp(trimmed, execWithArgs, quirkProfile, hasHardwareVulkanIcd)
    }
}

private fun buildEffectiveExecForApp(
    trimmed: String,
    execWithArgs: String,
    quirkProfile: String,
    hasHardwareVulkanIcd: Boolean,
): String {
    val basename = trimmed.substringBefore(' ').substringAfterLast('/')
    return when {
        basename in CHROMIUM_FAMILY_EXECUTABLES || quirkProfile in CHROMIUM_QUIRK_PROFILES ->
            buildChromiumLaunchExec(
                execWithArgs,
                hasHardwareVulkanIcd,
                omitNoZygote = basename in ZYGOTE_REQUIRED_EXECUTABLES,
                inProcessGpu = basename in IN_PROCESS_GPU_EXECUTABLES,
            )
        trimmed.startsWith("foot -e ") && (trimmed.contains(" --version") || trimmed.contains(" --help")) ->
            "foot --hold -e " + execWithArgs.removePrefix("foot -e ")
        basename in WINE_EXECUTABLES -> buildWineLaunchExec(execWithArgs)
        basename == "yakuake" -> buildYakuakeLaunchExec(execWithArgs)
        basename == "goldendict" ->
            "export GOLDENDICT_FORCE_WAYLAND=1 " +
                "QTWEBENGINE_CHROMIUM_FLAGS=\"$QTWEBENGINE_CHROMIUM_FLAGS_DEFAULT " +
                "--disable-gpu --disable-gpu-compositing\"; exec $execWithArgs"
        basename == "libreoffice" && "--nologo" !in trimmed -> "$execWithArgs --nologo"
        else -> execWithArgs
    }
}

private fun buildWineLaunchExec(execWithArgs: String): String =
    "export WINEDLLOVERRIDES=\"\${WINEDLLOVERRIDES:-mscoree,mshtml=}\"; " +
        "WP=\"\${WINEPREFIX:-\$HOME/.wine}\"; " +
        "if [ ! -f \"\$WP/system.reg\" ] || " +
        "[ ! -f \"\$WP/drive_c/windows/system32/kernel32.dll\" ]; then " +
        "rm -rf \"\$WP\"; DISPLAY= wineboot --init && " +
        "(wineserver -w 2>/dev/null || /usr/lib/wine/wineserver64 -w 2>/dev/null || true); " +
        "fi; exec $execWithArgs"

private fun buildYakuakeLaunchExec(execWithArgs: String): String =
    "CFG=\"\${XDG_CONFIG_HOME:-\$HOME/.config}/yakuakerc\"; " +
        "if [ ! -f \"\$CFG\" ]; then " +
        "mkdir -p \"\$(dirname \"\$CFG\")\" && " +
        "printf '[Behavior]\\nOpenAfterStart=true\\n\\n[Dialogs]\\nFirstRun=false\\n' " +
        "> \"\$CFG\"; " +
        "fi; exec $execWithArgs"

private fun buildChromiumLaunchExec(
    trimmed: String,
    hasHardwareVulkanIcd: Boolean,
    omitNoZygote: Boolean = false,
    inProcessGpu: Boolean = false,
): String {
    val extras = buildList {
        if ("--ozone-platform" !in trimmed) add("--ozone-platform=wayland")
        if ("--no-sandbox" !in trimmed) add("--no-sandbox")
        if (!omitNoZygote && "--no-zygote" !in trimmed) add("--no-zygote")
        if ("--disable-gpu-sandbox" !in trimmed) add("--disable-gpu-sandbox")
        if ("--password-store" !in trimmed) add("--password-store=basic")
        if (inProcessGpu && "--in-process-gpu" !in trimmed) add("--in-process-gpu")
        if (!hasHardwareVulkanIcd && "--disable-gpu" !in trimmed) {
            add("--disable-gpu")
            add("--disable-gpu-compositing")
        }
    }
    return if (extras.isEmpty()) trimmed else "$trimmed ${extras.joinToString(" ")}"
}

internal fun resolveQuirkLaunchEnv(
    quirkProfile: String,
    rootfsDir: File,
    turnipEnabled: Boolean = false,
): Map<String, String> = buildMap {
    val hasHardwareVulkanIcd = MesaPackManager.hasHardwareVulkanIcd(rootfsDir, turnipEnabled)
    putAll(MesaPackManager.resolveMesaGpuEnv(rootfsDir, turnipEnabled))
    when (quirkProfile) {
        "qt-wayland" -> {
            put("QT_QPA_PLATFORM", "wayland;xcb")
            put("QTWEBENGINE_DISABLE_SANDBOX", "1")
            put(
                "QTWEBENGINE_CHROMIUM_FLAGS",
                if (hasHardwareVulkanIcd) {
                    QTWEBENGINE_CHROMIUM_FLAGS_DEFAULT
                } else {
                    "$QTWEBENGINE_CHROMIUM_FLAGS_DEFAULT $QTWEBENGINE_SOFTWARE_GPU_FLAGS"
                },
            )
        }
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
            put("XDG_SESSION_TYPE", "x11")
        }
    }
    if (File(rootfsDir, "usr/bin/Xwayland").isFile && "DISPLAY" !in this) {
        put("DISPLAY", ":1")
    }
    if (!hasHardwareVulkanIcd) {
        put("LIBGL_ALWAYS_SOFTWARE", "1")
    }
}

private val APP_EXTRA_PACKAGES =
    mapOf(
        "labplot" to listOf("cantor-backend-python3"),
        "plasma-systemmonitor" to listOf("qml6-module-org-kde-coreaddons"),
        "elisa" to listOf("vlc-plugin-base"),
        "bytedance-lark-stable" to
            listOf(
                "libgtk-3-0t64",
                "libatk-bridge2.0-0t64",
                "libcups2t64",
                "libgbm1",
                "libasound2t64",
                "libxkbcommon0",
                "libxcomposite1",
                "libxdamage1",
                "libxrandr2",
                "libdbus-1-3",
                "libudev1",
                "libgnutls30t64",
                "libpixman-1-0",
                "fonts-noto-cjk",
            ),
        "wechat" to
            listOf(
                "libwayland-client0",
                "libwayland-cursor0",
                "libwayland-egl1",
                "libegl1",
                "libgl1",
                "libdbus-1-3",
                "libfontconfig1",
                "libglib2.0-0t64",
                "libatomic1",
                "libudev1",
                "libxkbcommon0",
            ),
        "linuxqq" to
            listOf(
                "libasound2t64",
                "libgbm1",
                "libcups2t64",
                "libxkbcommon0",
                "libxcomposite1",
                "libxdamage1",
                "libxrandr2",
                "fonts-noto-cjk",
            ),
    )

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
    for ((pkg, extraList) in APP_EXTRA_PACKAGES) {
        if (pkg in existing) {
            for (extra in extraList) {
                if (extra !in existing) extras.add(extra)
            }
        }
    }
    return extras.toList()
}
