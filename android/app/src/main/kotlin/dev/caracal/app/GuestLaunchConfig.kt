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
        "claude-desktop",
        "cursor",
    )

private val HOLD_FOOT_CLI_EXECUTABLES = setOf("claude", "gemini", "codex", "grok", "opencode")

private val JETBRAINS_EXECUTABLES =
    setOf(
        "idea",
        "pycharm",
        "webstorm",
        "goland",
        "clion",
        "rustrover",
        "rider",
        "phpstorm",
        "datagrip",
        "rubymine",
        "jetbrains-toolbox",
    )

private val JETBRAINS_EXTRA_PACKAGES =
    listOf(
        "libx11-6",
        "libxext6",
        "libxcursor1",
        "libxrandr2",
        "libasound2t64",
        "libnss3",
        "libgbm1",
        "libgtk-3-0t64",
        "libatk-bridge2.0-0t64",
        "libcups2t64",
        "libxcomposite1",
        "libxdamage1",
        "libxkbcommon0",
        "libfuse2t64",
        "fonts-noto-cjk",
    )

private val CHROMIUM_QUIRK_PROFILES = setOf("chromium-ozone", "electron-ozone")

// LinuxQQ preloads major.node inside Chromium's zygote so renderers expose
// process._linkedBinding("major"); passing --no-zygote leaves the login window blank.
private val ZYGOTE_REQUIRED_EXECUTABLES = setOf("qq")

// Electron 40 / LinuxQQ deadlocks intermittently before xdg_surface creation when combining
// --ozone-platform=wayland with --disable-gpu; fall back to XWayland (--ozone-platform=x11)
// on software-GPU sessions whenever Xwayland is installed.
private val SOFTWARE_WAYLAND_X11_FALLBACK_EXECUTABLES = setOf("qq")

private val OZONE_PLATFORM_FLAG_REGEX = Regex("""--ozone-platform=(wayland|auto)(?=\s|$)""")

private val WINE_EXECUTABLES = setOf("wine", "winecfg")

internal const val QTWEBENGINE_CHROMIUM_FLAGS_DEFAULT = "--no-sandbox --no-zygote --disable-gpu-sandbox"
internal const val QTWEBENGINE_SOFTWARE_GPU_FLAGS = "--disable-gpu --disable-gpu-compositing"

private val EXACT_LAUNCH_REWRITES =
    mapOf(
        "mpv" to "mpv --player-operation-mode=pseudo-gui",
        "mc" to "mc --nosubshell",
        "foot -e mc" to "foot -e mc --nosubshell",
        "xxdiff" to "xxdiff /etc/os-release /etc/hostname",
        "screen" to
            "mkdir -p \"\$HOME/.screen\" && chmod 700 \"\$HOME/.screen\" && " +
                "printf 'startup_message off\\nhardstatus alwayslastline \"%%H | %%n %%t | %%c\"\\n' " +
                "> \"\$HOME/.screen/.caracal-screenrc\" && " +
                "export SCREENDIR=\"\$HOME/.screen\"; " +
                "exec screen -c \"\$HOME/.screen/.caracal-screenrc\" -T xterm-256color",
        "foot -e screen" to
            "mkdir -p \"\$HOME/.screen\" && chmod 700 \"\$HOME/.screen\" && " +
                "printf 'startup_message off\\nhardstatus alwayslastline \"%%H | %%n %%t | %%c\"\\n' " +
                "> \"\$HOME/.screen/.caracal-screenrc\" && " +
                "export SCREENDIR=\"\$HOME/.screen\"; " +
                "exec foot -e screen -c \"\$HOME/.screen/.caracal-screenrc\" -T xterm-256color",
    )

private fun execBasename(exec: String): String = exec.trim().substringBefore(' ').substringAfterLast('/')

private fun usesSoftwareX11Fallback(
    exec: String,
    hasHardwareVulkanIcd: Boolean,
    hasXwayland: Boolean,
): Boolean =
    !hasHardwareVulkanIcd && hasXwayland && execBasename(exec) in SOFTWARE_WAYLAND_X11_FALLBACK_EXECUTABLES

internal fun resolveEffectiveLaunchExec(
    exec: String,
    quirkProfile: String = "",
    hasHardwareVulkanIcd: Boolean = true,
    extraArgs: List<String> = emptyList(),
    hasXwayland: Boolean = true,
): String {
    val trimmed = exec.trim()
    val quotedArgs = extraArgs.joinToString(" ") { AppStoreManager.shellQuote(it) }
    val exactRewrite =
        if (trimmed == "xxdiff" && extraArgs.isNotEmpty()) null else EXACT_LAUNCH_REWRITES[trimmed]
    return if (exactRewrite != null) {
        if (quotedArgs.isEmpty()) exactRewrite else "$exactRewrite $quotedArgs"
    } else {
        val execWithArgs = if (quotedArgs.isEmpty()) trimmed else "$trimmed $quotedArgs"
        buildEffectiveExecForApp(trimmed, execWithArgs, quirkProfile, hasHardwareVulkanIcd, hasXwayland)
    }
}

private fun buildEffectiveExecForApp(
    trimmed: String,
    execWithArgs: String,
    quirkProfile: String,
    hasHardwareVulkanIcd: Boolean,
    hasXwayland: Boolean,
): String {
    val basename = execBasename(trimmed)
    return when {
        basename in CHROMIUM_FAMILY_EXECUTABLES || quirkProfile in CHROMIUM_QUIRK_PROFILES ->
            buildChromiumLaunchExec(
                execWithArgs,
                hasHardwareVulkanIcd,
                omitNoZygote = basename in ZYGOTE_REQUIRED_EXECUTABLES,
                preferX11 = usesSoftwareX11Fallback(trimmed, hasHardwareVulkanIcd, hasXwayland),
            )
        needsFootHold(trimmed) -> "foot --hold -e " + execWithArgs.removePrefix("foot -e ")
        basename in WINE_EXECUTABLES -> buildWineLaunchExec(execWithArgs)
        basename == "yakuake" -> buildYakuakeLaunchExec(execWithArgs)
        basename == "goldendict" ->
            "export GOLDENDICT_FORCE_WAYLAND=1 " +
                "QTWEBENGINE_CHROMIUM_FLAGS=\"$QTWEBENGINE_CHROMIUM_FLAGS_DEFAULT " +
                "--disable-gpu --disable-gpu-compositing\"; exec $execWithArgs"
        basename == "jetbrains-toolbox" && !hasHardwareVulkanIcd && "--graphics-api" !in execWithArgs ->
            "$execWithArgs --graphics-api Software"
        basename == "libreoffice" && "--nologo" !in trimmed -> "$execWithArgs --nologo"
        else -> execWithArgs
    }
}

private fun needsFootHold(trimmed: String): Boolean {
    if (!trimmed.startsWith("foot -e ")) return false
    val rest = trimmed.removePrefix("foot -e ").trim()
    val cmdBin = execBasename(rest)
    return trimmed.contains(" --version") ||
        trimmed.contains(" -version") ||
        trimmed.endsWith(" version") ||
        trimmed.contains(" version ") ||
        trimmed.contains(" --help") ||
        trimmed.endsWith(" -V") ||
        trimmed.contains(" -V ") ||
        trimmed.endsWith(" -v") ||
        trimmed.contains(" -v ") ||
        cmdBin in HOLD_FOOT_CLI_EXECUTABLES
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
    preferX11: Boolean = false,
): String {
    val base =
        if (preferX11) {
            OZONE_PLATFORM_FLAG_REGEX.replace(trimmed, "--ozone-platform=x11")
        } else {
            trimmed
        }
    val extras = buildList {
        if ("--ozone-platform" !in base) {
            add(if (preferX11) "--ozone-platform=x11" else "--ozone-platform=wayland")
        }
        if ("--no-sandbox" !in base) add("--no-sandbox")
        if (!omitNoZygote && "--no-zygote" !in base) add("--no-zygote")
        if ("--disable-gpu-sandbox" !in base) add("--disable-gpu-sandbox")
        if ("--password-store" !in base) add("--password-store=basic")
        if (!hasHardwareVulkanIcd && "--disable-gpu" !in base) {
            add("--disable-gpu")
            add("--disable-gpu-compositing")
        }
    }
    return if (extras.isEmpty()) base else "$base ${extras.joinToString(" ")}"
}

internal fun resolveQuirkLaunchEnv(
    quirkProfile: String,
    rootfsDir: File,
    turnipEnabled: Boolean = false,
    exec: String = "",
    venusSocketPresent: Boolean = false,
): Map<String, String> = buildMap {
    val hasHardwareVulkanIcd = MesaPackManager.hasHardwareVulkanIcd(rootfsDir, turnipEnabled)
    val xwaylandPresent = File(rootfsDir, "usr/bin/Xwayland").isFile
    val useSoftwareX11 = usesSoftwareX11Fallback(exec, hasHardwareVulkanIcd, xwaylandPresent)
    putAll(MesaPackManager.resolveMesaGpuEnv(rootfsDir, turnipEnabled, venusSocketPresent))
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
            if (useSoftwareX11) {
                put("OZONE_PLATFORM", "x11")
                put("ELECTRON_OZONE_PLATFORM_HINT", "x11")
                put("GDK_BACKEND", "x11")
                put("GTK_IM_MODULE", "xim")
                put("XDG_SESSION_TYPE", "x11")
                put("DISPLAY", ":1")
                put("NO_AT_BRIDGE", "1")
            } else {
                put("OZONE_PLATFORM", "wayland")
                put("ELECTRON_OZONE_PLATFORM_HINT", "wayland")
                put("NO_AT_BRIDGE", "1")
            }
        }
        "gtk-xwayland" -> {
            put("GDK_BACKEND", "wayland,x11")
            put("DISPLAY", ":1")
        }
        "x11-xwayland" -> {
            put("GDK_BACKEND", "x11")
            put("GTK_IM_MODULE", "xim")
            put("DISPLAY", ":1")
            put("XDG_SESSION_TYPE", "x11")
            put("_JAVA_AWT_WM_NONREPARENTING", "1")
        }
    }
    JetBrainsLaunchHelper.applyEnv(exec, this)
    if (xwaylandPresent && "DISPLAY" !in this) {
        put("DISPLAY", ":1")
    }
    if (!hasHardwareVulkanIcd) {
        put("LIBGL_ALWAYS_SOFTWARE", "1")
    }
}

private object JetBrainsLaunchHelper {
    private const val JCEF_SANDBOX_FLAG = "-Dide.browser.jcef.sandbox.enable=false"
    private const val SWING_SOFTWARE_X11_FLAGS =
        "-Dawt.toolkit.name=XToolkit -Dsun.java2d.vulkan=false " +
            "-Dsun.java2d.xrender=false -Dsun.java2d.pmoffscreen=false"

    fun applyEnv(exec: String, env: MutableMap<String, String>) {
        val base = execBasename(exec)
        if (base in JETBRAINS_EXECUTABLES) {
            env["NO_AT_BRIDGE"] = "1"
            env["QT_X11_NO_MITSHM"] = "1"
            env["JETBRAINS_CLIENT_DISABLE_SANDBOX"] = "1"
            env["_JAVA_OPTIONS"] =
                if (base == "jetbrains-toolbox") {
                    JCEF_SANDBOX_FLAG
                } else {
                    "$JCEF_SANDBOX_FLAG $SWING_SOFTWARE_X11_FLAGS"
                }
        }
    }
}

private val APP_EXTRA_PACKAGES =
    mapOf(
        "alacritty" to
            listOf(
                "libegl1",
                "libgl1",
                "libgles2",
                "libgl1-mesa-dri",
                "libwayland-cursor0",
            ),
        "kitty" to
            listOf(
                "libwayland-cursor0",
                "libwayland-egl1",
                "libegl1",
                "libgl1",
                "libgles2",
                "libgl1-mesa-dri",
            ),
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
                "xwayland",
            ),
        "claude-desktop" to
            listOf(
                "libasound2t64",
                "libgbm1",
                "libcups2t64",
                "libxkbcommon0",
                "libxcomposite1",
                "libxdamage1",
                "libxrandr2",
                "fonts-noto-cjk",
                "xwayland",
            ),
        "cursor" to
            listOf(
                "libasound2t64",
                "libgbm1",
                "libcups2t64",
                "libxkbcommon0",
                "libxcomposite1",
                "libxdamage1",
                "libxrandr2",
                "fonts-noto-cjk",
                "xwayland",
            ),
    )

internal fun resolveExtraRuntimePackages(spec: CatalogManager.ResolvedAppSpec): List<String> {
    val extras = LinkedHashSet<String>()
    val existing = spec.packages.toSet()
    val profile = spec.app.quirkProfile
    if (spec.archiveUrl != null) {
        extras.addAll(JETBRAINS_EXTRA_PACKAGES)
    }
    if (spec.npmPackage != null) {
        extras.addAll(listOf("nodejs", "npm", "ca-certificates"))
    }
    if (spec.exec == "foot" || spec.exec.startsWith("foot ")) {
        extras.addAll(listOf("foot", "foot-terminfo"))
    }
    if (profile == "qt-wayland") {
        extras.addAll(listOf("qt6-wayland", "qtwayland5"))
    }
    if (profile in setOf("gtk-xwayland", "x11-xwayland", "gl-wayland")) {
        extras.add("xwayland")
    }
    addAppSpecificExtras(existing, extras)
    return extras.filter { it !in existing }
}

private fun addAppSpecificExtras(existing: Set<String>, extras: MutableSet<String>) {
    for ((pkg, extraList) in APP_EXTRA_PACKAGES) {
        if (pkg in existing) extras.addAll(extraList)
    }
}
