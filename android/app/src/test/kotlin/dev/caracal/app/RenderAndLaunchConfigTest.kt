package dev.caracal.app

import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class RenderAndLaunchConfigTest {
    @Test
    fun renderVerifierRejectsBlankSolidTransparentAndLowContrastFrames() {
        val w = 320
        val h = 200
        val black = IntArray(w * h) { 0xFF000000.toInt() }
        assertFalse(RenderSurfaceVerifier.analyzePixels(black, w, h).isValidRender())

        val white = IntArray(w * h) { 0xFFFFFFFF.toInt() }
        assertFalse(RenderSurfaceVerifier.analyzePixels(white, w, h).isValidRender())

        val transparent = IntArray(w * h) { 0x00112233 }
        assertFalse(RenderSurfaceVerifier.analyzePixels(transparent, w, h).isValidRender())

        val solidColor = IntArray(w * h) { 0xFF1E2636.toInt() }
        assertFalse(RenderSurfaceVerifier.analyzePixels(solidColor, w, h).isValidRender())

        val lowContrast =
            IntArray(w * h) { idx ->
                when (idx % 3) {
                    0 -> 0xFF202020.toInt()
                    1 -> 0xFF252525.toInt()
                    else -> 0xFF292929.toInt()
                }
            }
        assertFalse(RenderSurfaceVerifier.analyzePixels(lowContrast, w, h).isValidRender())
    }

    @Test
    fun renderVerifierAcceptsMinimalTopLeftTerminalPromptAndGuiLayout() {
        val termW = 1280
        val termH = 800
        val termPixels = IntArray(termW * termH) { 0xFF121212.toInt() }
        for (y in 8 until 24) {
            for (x in 8 until 188) {
                termPixels[y * termW + x] = if ((x + y) % 8 == 0) 0xFF909090.toInt() else 0xFFE6E6E6.toInt()
            }
        }
        val termMetrics = RenderSurfaceVerifier.analyzePixels(termPixels, termW, termH)
        assertTrue("Expected terminal prompt frame valid, got $termMetrics", termMetrics.isValidRender())
        assertTrue(termMetrics.uniqueColors >= RenderMetrics.MIN_UNIQUE_COLORS)
        assertTrue(termMetrics.maxChannelSpread >= RenderMetrics.MIN_CHANNEL_SPREAD)
        assertTrue(termMetrics.nonBackgroundSamples >= RenderMetrics.MIN_NON_BG_SAMPLES)

        val guiPixels =
            IntArray(640 * 480) { idx ->
                val y = idx / 640
                val x = idx % 640
                when {
                    y < 48 -> 0xFF2B3A55.toInt()
                    x < 160 -> 0xFF1E2636.toInt()
                    else -> 0xFFF4F6FA.toInt()
                }
            }
        assertTrue(RenderSurfaceVerifier.analyzePixels(guiPixels, 640, 480).isValidRender())
    }

    @Test
    fun resolveEffectiveLaunchExecRewritesMpvAndFootVersionHelp() {
        assertEquals("mpv --player-operation-mode=pseudo-gui", resolveEffectiveLaunchExec("mpv"))
        assertEquals("mpv --player-operation-mode=pseudo-gui", resolveEffectiveLaunchExec("  mpv  "))
        assertEquals("foot --hold -e git --version", resolveEffectiveLaunchExec("foot -e git --version"))
        assertEquals(
            "foot --hold -e ffmpeg -version",
            resolveEffectiveLaunchExec("foot -e ffmpeg -version"),
        )
        assertEquals("foot --hold -e go version", resolveEffectiveLaunchExec("foot -e go version"))
        assertEquals("foot --hold -e tool --help", resolveEffectiveLaunchExec("foot -e tool --help"))
        assertEquals("foot -e vim", resolveEffectiveLaunchExec("foot -e vim"))
        assertEquals("libreoffice --nologo", resolveEffectiveLaunchExec("libreoffice"))
        assertEquals("libreoffice --nologo", resolveEffectiveLaunchExec("libreoffice --nologo"))
        assertEquals(
            "export GOLDENDICT_FORCE_WAYLAND=1 " +
                "QTWEBENGINE_CHROMIUM_FLAGS=\"$QTWEBENGINE_CHROMIUM_FLAGS_DEFAULT " +
                "--disable-gpu --disable-gpu-compositing\"; exec goldendict",
            resolveEffectiveLaunchExec("goldendict"),
        )
        assertEquals("kate", resolveEffectiveLaunchExec("kate"))
        assertEquals("mc --nosubshell", resolveEffectiveLaunchExec("mc"))
        assertEquals("foot -e mc --nosubshell", resolveEffectiveLaunchExec("foot -e mc"))
        val expectedChromium =
            "chromium --ozone-platform=wayland --no-sandbox --no-zygote " +
                "--disable-gpu-sandbox --password-store=basic"
        assertEquals(expectedChromium, resolveEffectiveLaunchExec("chromium"))
        assertEquals(expectedChromium, resolveEffectiveLaunchExec("chromium --ozone-platform=wayland"))
        assertEquals(
            expectedChromium,
            resolveEffectiveLaunchExec(
                "chromium --ozone-platform=wayland --no-sandbox --no-zygote --disable-gpu-sandbox",
            ),
        )
        assertEquals(
            "chromium --ozone-platform=wayland --no-sandbox --no-zygote --disable-gpu-sandbox " +
                "--password-store=gnome-libsecret",
            resolveEffectiveLaunchExec(
                "chromium --ozone-platform=wayland --no-sandbox --no-zygote --disable-gpu-sandbox " +
                    "--password-store=gnome-libsecret",
            ),
        )
    }

    @Test
    fun resolveNewCatalogAppLaunchRewritesAndExtraPackages() {
        assertEquals(
            "mkdir -p \"\$HOME/.screen\" && chmod 700 \"\$HOME/.screen\" && " +
                "printf 'startup_message off\\nhardstatus alwayslastline \"%%H | %%n %%t | %%c\"\\n' " +
                "> \"\$HOME/.screen/.caracal-screenrc\" && " +
                "export SCREENDIR=\"\$HOME/.screen\"; " +
                "exec screen -c \"\$HOME/.screen/.caracal-screenrc\" -T xterm-256color",
            resolveEffectiveLaunchExec("screen"),
        )
        assertEquals(
            "mkdir -p \"\$HOME/.screen\" && chmod 700 \"\$HOME/.screen\" && " +
                "printf 'startup_message off\\nhardstatus alwayslastline \"%%H | %%n %%t | %%c\"\\n' " +
                "> \"\$HOME/.screen/.caracal-screenrc\" && " +
                "export SCREENDIR=\"\$HOME/.screen\"; " +
                "exec foot -e screen -c \"\$HOME/.screen/.caracal-screenrc\" -T xterm-256color",
            resolveEffectiveLaunchExec("foot -e screen"),
        )
        assertEquals("xxdiff /etc/os-release /etc/hostname", resolveEffectiveLaunchExec("xxdiff"))
        assertEquals("xxdiff 'a' 'b'", resolveEffectiveLaunchExec("xxdiff", extraArgs = listOf("a", "b")))
        val alacrittySpec =
            CatalogManager.ResolvedAppSpec(
                app =
                    CatalogManager.CatalogApp("alacritty", "Alacritty", "", "alacritty", "1.0", "alacritty"),
                hostArch = HostArchitecture.X86_64,
                packages = listOf("alacritty"),
                exec = "alacritty",
                debUrl = null,
            )
        assertTrue(
            resolveExtraRuntimePackages(alacrittySpec)
                .containsAll(
                    listOf("libegl1", "libgl1", "libgles2", "libgl1-mesa-dri", "libwayland-cursor0"),
                ),
        )
        val kittySpec =
            CatalogManager.ResolvedAppSpec(
                app = CatalogManager.CatalogApp("kitty", "Kitty", "", "kitty", "1.0", "kitty"),
                hostArch = HostArchitecture.X86_64,
                packages = listOf("kitty"),
                exec = "kitty",
                debUrl = null,
            )
        assertTrue(
            resolveExtraRuntimePackages(kittySpec)
                .containsAll(listOf("libwayland-cursor0", "libwayland-egl1", "libegl1", "libgl1")),
        )
    }

    @Test
    fun resolveEffectiveLaunchExecHandlesChromeElectronAndProfileAliases() {
        val flags =
            "--ozone-platform=wayland --no-sandbox --no-zygote --disable-gpu-sandbox --password-store=basic"
        assertEquals("chromium-browser $flags", resolveEffectiveLaunchExec("chromium-browser"))
        assertEquals("google-chrome $flags", resolveEffectiveLaunchExec("google-chrome"))
        assertEquals("google-chrome-stable $flags", resolveEffectiveLaunchExec("google-chrome-stable"))
        assertEquals(
            "/usr/bin/google-chrome-stable $flags",
            resolveEffectiveLaunchExec("/usr/bin/google-chrome-stable"),
        )
        assertEquals("google-chrome-beta $flags", resolveEffectiveLaunchExec("google-chrome-beta"))
        assertEquals("chrome $flags", resolveEffectiveLaunchExec("chrome"))
        assertEquals("code $flags", resolveEffectiveLaunchExec("code"))
        assertEquals("code $flags", resolveEffectiveLaunchExec("code", quirkProfile = "electron-ozone"))
        assertEquals(
            "bytedance-lark-stable $flags",
            resolveEffectiveLaunchExec("bytedance-lark-stable", quirkProfile = "electron-ozone"),
        )
        assertEquals(
            "qq --ozone-platform=wayland --no-sandbox --disable-gpu-sandbox --password-store=basic",
            resolveEffectiveLaunchExec("qq", quirkProfile = "electron-ozone"),
        )
        assertEquals(
            "qq --ozone-platform=x11 --no-sandbox --disable-gpu-sandbox --password-store=basic " +
                "--disable-gpu --disable-gpu-compositing",
            resolveEffectiveLaunchExec(
                "qq --ozone-platform=wayland --no-sandbox",
                quirkProfile = "electron-ozone",
                hasHardwareVulkanIcd = false,
                hasXwayland = true,
            ),
        )
        assertEquals(
            "qq --ozone-platform=wayland --no-sandbox --disable-gpu-sandbox --password-store=basic " +
                "--disable-gpu --disable-gpu-compositing",
            resolveEffectiveLaunchExec(
                "qq --ozone-platform=wayland --no-sandbox",
                quirkProfile = "electron-ozone",
                hasHardwareVulkanIcd = false,
                hasXwayland = false,
            ),
        )
        assertEquals(
            "my-browser $flags",
            resolveEffectiveLaunchExec("my-browser", quirkProfile = "chromium-ozone"),
        )
    }

    @Test
    fun resolveEffectiveLaunchExecInitializesAndRecoversWinePrefix() {
        for (cmd in listOf("winecfg", "wine notepad")) {
            val wrapped = resolveEffectiveLaunchExec(cmd)
            assertTrue(wrapped.contains("WINEDLLOVERRIDES=\"\${WINEDLLOVERRIDES:-mscoree,mshtml=}\""))
            assertTrue(wrapped.contains("WP=\"\${WINEPREFIX:-\$HOME/.wine}\""))
            assertTrue(wrapped.contains("[ ! -f \"\$WP/system.reg\" ]"))
            assertTrue(wrapped.contains("[ ! -f \"\$WP/drive_c/windows/system32/kernel32.dll\" ]"))
            assertTrue(wrapped.contains("DISPLAY= wineboot --init"))
            assertTrue(wrapped.endsWith("exec $cmd"))
        }
    }

    @Test
    fun resolveEffectiveLaunchExecConfiguresYakuakeDefaults() {
        val wrapped = resolveEffectiveLaunchExec("yakuake")
        assertTrue(wrapped.contains("yakuakerc"))
        assertTrue(wrapped.contains("[Behavior]"))
        assertTrue(wrapped.contains("OpenAfterStart=true"))
        assertTrue(wrapped.contains("[Dialogs]"))
        assertTrue(wrapped.contains("FirstRun=false"))
        assertTrue(wrapped.endsWith("exec yakuake"))
    }

    @Test
    fun resolveQuirkLaunchEnvHandlesProfilesAndSoftwareGlFallback() {
        val rootfs = Files.createTempDirectory("caracal-launch-env-").toFile()
        try {
            val qtEnv = resolveQuirkLaunchEnv("qt-wayland", rootfs)
            assertEquals("wayland;xcb", qtEnv["QT_QPA_PLATFORM"])
            assertEquals("1", qtEnv["QTWEBENGINE_DISABLE_SANDBOX"])
            assertEquals(
                "$QTWEBENGINE_CHROMIUM_FLAGS_DEFAULT $QTWEBENGINE_SOFTWARE_GPU_FLAGS",
                qtEnv["QTWEBENGINE_CHROMIUM_FLAGS"],
            )
            assertEquals("1", qtEnv["LIBGL_ALWAYS_SOFTWARE"])

            val geckoEnv = resolveQuirkLaunchEnv("gecko-wayland", rootfs)
            assertEquals("1", geckoEnv["MOZ_ENABLE_WAYLAND"])
            assertEquals("1", geckoEnv["MOZ_DISABLE_CONTENT_SANDBOX"])
            assertEquals("1", geckoEnv["MOZ_DISABLE_RDD_SANDBOX"])
            assertEquals("1", geckoEnv["MOZ_DISABLE_GMP_SANDBOX"])

            val chromiumEnv = resolveQuirkLaunchEnv("chromium-ozone", rootfs)
            assertEquals("wayland", chromiumEnv["OZONE_PLATFORM"])
            assertEquals("wayland", chromiumEnv["ELECTRON_OZONE_PLATFORM_HINT"])
            assertEquals("1", chromiumEnv["NO_AT_BRIDGE"])

            val electronEnv = resolveQuirkLaunchEnv("electron-ozone", rootfs)
            assertEquals("wayland", electronEnv["OZONE_PLATFORM"])
            assertEquals("wayland", electronEnv["ELECTRON_OZONE_PLATFORM_HINT"])
            assertEquals("1", electronEnv["NO_AT_BRIDGE"])

            val gtkXwEnv = resolveQuirkLaunchEnv("gtk-xwayland", rootfs)
            assertEquals("wayland,x11", gtkXwEnv["GDK_BACKEND"])
            assertEquals(":1", gtkXwEnv["DISPLAY"])

            val x11Env = resolveQuirkLaunchEnv("x11-xwayland", rootfs)
            assertEquals("x11", x11Env["GDK_BACKEND"])
            assertEquals("xim", x11Env["GTK_IM_MODULE"])
            assertEquals(":1", x11Env["DISPLAY"])
            assertEquals("x11", x11Env["XDG_SESSION_TYPE"])

            assertNull(resolveQuirkLaunchEnv("gl-wayland", rootfs)["DISPLAY"])
            val xwBin = File(rootfs, "usr/bin/Xwayland")
            xwBin.parentFile?.mkdirs()
            xwBin.writeText("")
            assertEquals(":1", resolveQuirkLaunchEnv("gl-wayland", rootfs)["DISPLAY"])
            assertEquals(":1", resolveQuirkLaunchEnv("wayland-native", rootfs)["DISPLAY"])

            val icdFile = File(rootfs, "usr/share/vulkan/icd.d/virtio_icd.json")
            icdFile.parentFile?.mkdirs()
            icdFile.writeText("{}")
            assertNull(resolveQuirkLaunchEnv("wayland-native", rootfs)["LIBGL_ALWAYS_SOFTWARE"])
            assertEquals(
                QTWEBENGINE_CHROMIUM_FLAGS_DEFAULT,
                resolveQuirkLaunchEnv("qt-wayland", rootfs)["QTWEBENGINE_CHROMIUM_FLAGS"],
            )
        } finally {
            rootfs.deleteRecursively()
        }
    }

    @Test
    fun resolveQuirkLaunchEnvFallsBackQqToX11OnSoftwareGpuOnly() {
        val rootfs = Files.createTempDirectory("caracal-qq-x11-env-").toFile()
        try {
            val xwBin = File(rootfs, "usr/bin/Xwayland")
            xwBin.parentFile?.mkdirs()
            xwBin.writeText("")

            val qqSwX11Env =
                resolveQuirkLaunchEnv(
                    "electron-ozone",
                    rootfs,
                    exec = "qq --ozone-platform=wayland --no-sandbox",
                )
            assertEquals("x11", qqSwX11Env["OZONE_PLATFORM"])
            assertEquals("x11", qqSwX11Env["ELECTRON_OZONE_PLATFORM_HINT"])
            assertEquals("x11", qqSwX11Env["GDK_BACKEND"])
            assertEquals("xim", qqSwX11Env["GTK_IM_MODULE"])
            assertEquals("x11", qqSwX11Env["XDG_SESSION_TYPE"])
            assertEquals(":1", qqSwX11Env["DISPLAY"])
            assertEquals("1", qqSwX11Env["NO_AT_BRIDGE"])

            val icdFile = File(rootfs, "usr/share/vulkan/icd.d/virtio_icd.json")
            icdFile.parentFile?.mkdirs()
            icdFile.writeText("{}")
            val qqHwWlEnv =
                resolveQuirkLaunchEnv(
                    "electron-ozone",
                    rootfs,
                    exec = "qq --ozone-platform=wayland --no-sandbox",
                )
            assertEquals("wayland", qqHwWlEnv["OZONE_PLATFORM"])
            assertEquals("wayland", qqHwWlEnv["ELECTRON_OZONE_PLATFORM_HINT"])
        } finally {
            rootfs.deleteRecursively()
        }
    }

    @Test
    fun resolveExtraRuntimePackagesIncludesFootAndQtWaylandDeps() {
        val gitApp =
            CatalogManager.CatalogApp(
                id = "git",
                name = "Git",
                summary = "VCS",
                packageName = "git",
                version = "2",
                exec = "foot -e git --version",
                packages = listOf("git"),
                quirkProfile = "wayland-native",
            )
        assertEquals(
            listOf("foot", "foot-terminfo"),
            resolveExtraRuntimePackages(gitApp.resolveFor(HostArchitecture.X86_64)),
        )

        val footApp =
            CatalogManager.CatalogApp(
                id = "foot",
                name = "Foot",
                summary = "Terminal",
                packageName = "foot",
                version = "1",
                exec = "foot",
                packages = listOf("foot", "foot-terminfo"),
                quirkProfile = "wayland-native",
            )
        assertTrue(resolveExtraRuntimePackages(footApp.resolveFor(HostArchitecture.X86_64)).isEmpty())

        val kcalcApp =
            CatalogManager.CatalogApp(
                id = "kcalc",
                name = "KCalc",
                summary = "Calc",
                packageName = "kcalc",
                version = "1",
                exec = "kcalc",
                packages = listOf("kcalc"),
                quirkProfile = "qt-wayland",
            )
        assertEquals(
            listOf("qt6-wayland", "qtwayland5"),
            resolveExtraRuntimePackages(kcalcApp.resolveFor(HostArchitecture.X86_64)),
        )
    }

    @Test
    fun resolveExtraRuntimePackagesIncludesXwaylandDeps() {
        val blenderApp =
            CatalogManager.CatalogApp(
                id = "blender",
                name = "Blender",
                summary = "3D",
                packageName = "blender",
                version = "4",
                exec = "blender",
                packages = listOf("blender"),
                quirkProfile = "gl-wayland",
            )
        assertEquals(
            listOf("xwayland"),
            resolveExtraRuntimePackages(blenderApp.resolveFor(HostArchitecture.X86_64)),
        )

        val gitkApp =
            CatalogManager.CatalogApp(
                id = "gitk",
                name = "Gitk",
                summary = "Git viewer",
                packageName = "gitk",
                version = "2",
                exec = "gitk",
                packages = listOf("gitk"),
                quirkProfile = "x11-xwayland",
            )
        assertEquals(
            listOf("xwayland"),
            resolveExtraRuntimePackages(gitkApp.resolveFor(HostArchitecture.X86_64)),
        )

        val labplotApp =
            CatalogManager.CatalogApp(
                id = "labplot",
                name = "LabPlot",
                summary = "Scientific plotting",
                packageName = "labplot",
                version = "2.12",
                exec = "labplot",
                packages = listOf("labplot"),
                quirkProfile = "qt-wayland",
            )
        assertEquals(
            listOf("qt6-wayland", "qtwayland5", "cantor-backend-python3"),
            resolveExtraRuntimePackages(labplotApp.resolveFor(HostArchitecture.X86_64)),
        )
    }

    @Test
    fun resolveExtraRuntimePackagesIncludesThirdPartyDebDeps() {
        val larkApp =
            CatalogManager.CatalogApp(
                id = "lark",
                name = "Lark",
                summary = "Suite",
                packageName = "bytedance-lark-stable",
                version = "",
                exec = "bytedance-lark-stable",
                packages = listOf("bytedance-lark-stable"),
                quirkProfile = "electron-ozone",
            )
        val larkExtras = resolveExtraRuntimePackages(larkApp.resolveFor(HostArchitecture.X86_64))
        assertTrue("libgtk-3-0t64" in larkExtras)
        assertTrue("fonts-noto-cjk" in larkExtras)

        val wechatApp =
            CatalogManager.CatalogApp(
                id = "wechat",
                name = "WeChat",
                summary = "Chat",
                packageName = "wechat",
                version = "",
                exec = "wechat",
                packages = listOf("wechat"),
                quirkProfile = "qt-wayland",
            )
        val wechatExtras = resolveExtraRuntimePackages(wechatApp.resolveFor(HostArchitecture.X86_64))
        assertTrue("libwayland-client0" in wechatExtras)
        assertTrue("qt6-wayland" in wechatExtras)

        val qqApp =
            CatalogManager.CatalogApp(
                id = "qq",
                name = "QQ",
                summary = "Messenger",
                packageName = "linuxqq",
                version = "",
                exec = "qq",
                packages = listOf("linuxqq"),
                quirkProfile = "electron-ozone",
            )
        val qqExtras = resolveExtraRuntimePackages(qqApp.resolveFor(HostArchitecture.X86_64))
        assertTrue("libasound2t64" in qqExtras)
        assertTrue("fonts-noto-cjk" in qqExtras)
        assertTrue("xwayland" in qqExtras)
    }

    @Test
    fun resolveAiAndDevopsLaunchRewritesAndExtraPackages() {
        val flags =
            "--ozone-platform=wayland --no-sandbox --no-zygote --disable-gpu-sandbox --password-store=basic"
        assertEquals(
            "claude-desktop $flags",
            resolveEffectiveLaunchExec("claude-desktop", quirkProfile = "electron-ozone"),
        )
        assertEquals(
            "cursor $flags",
            resolveEffectiveLaunchExec("cursor", quirkProfile = "electron-ozone"),
        )
        assertEquals(
            "foot --hold -e kubectl version --client",
            resolveEffectiveLaunchExec("foot -e kubectl version --client"),
        )
        assertEquals("foot --hold -e ssh -V", resolveEffectiveLaunchExec("foot -e ssh -V"))
        assertEquals("foot --hold -e nginx -v", resolveEffectiveLaunchExec("foot -e nginx -v"))
        assertEquals("foot --hold -e caddy version", resolveEffectiveLaunchExec("foot -e caddy version"))
        assertEquals("foot --hold -e claude", resolveEffectiveLaunchExec("foot -e claude"))
        assertEquals("foot --hold -e gemini", resolveEffectiveLaunchExec("foot -e gemini"))
        assertEquals("foot --hold -e codex", resolveEffectiveLaunchExec("foot -e codex"))
        assertEquals("foot --hold -e grok", resolveEffectiveLaunchExec("foot -e grok"))
        assertEquals("foot --hold -e opencode", resolveEffectiveLaunchExec("foot -e opencode"))
    }

    @Test
    fun resolveAiAndNpmExtraRuntimePackages() {
        val claudeApp =
            CatalogManager.CatalogApp(
                id = "claude-desktop",
                name = "Claude Desktop",
                summary = "AI",
                packageName = "claude-desktop",
                version = "",
                exec = "claude-desktop",
                packages = listOf("claude-desktop"),
                quirkProfile = "electron-ozone",
            )
        assertTrue(
            "fonts-noto-cjk" in resolveExtraRuntimePackages(claudeApp.resolveFor(HostArchitecture.X86_64)),
        )
        assertTrue("xwayland" in resolveExtraRuntimePackages(claudeApp.resolveFor(HostArchitecture.X86_64)))

        val cursorApp =
            CatalogManager.CatalogApp(
                id = "cursor",
                name = "Cursor",
                summary = "AI IDE",
                packageName = "cursor",
                version = "",
                exec = "cursor",
                packages = listOf("cursor"),
                quirkProfile = "electron-ozone",
            )
        assertTrue(
            "libasound2t64" in resolveExtraRuntimePackages(cursorApp.resolveFor(HostArchitecture.ARM64)),
        )

        val npmApp =
            CatalogManager.CatalogApp(
                id = "opencode",
                name = "OpenCode",
                summary = "AI CLI",
                packageName = "",
                version = "",
                exec = "foot -e opencode",
                packages = emptyList(),
                quirkProfile = "wayland-native",
                npmPackage = "opencode-ai",
            )
        val npmExtras = resolveExtraRuntimePackages(npmApp.resolveFor(HostArchitecture.ARM64))
        assertTrue(npmExtras.containsAll(listOf("nodejs", "npm", "ca-certificates", "foot", "foot-terminfo")))
    }

    @Test
    fun resolveJetBrainsLaunchEnvAndExtraRuntimePackages() {
        assertEquals(
            "jetbrains-toolbox --graphics-api Software",
            resolveEffectiveLaunchExec("jetbrains-toolbox", hasHardwareVulkanIcd = false),
        )
        assertEquals(
            "jetbrains-toolbox",
            resolveEffectiveLaunchExec("jetbrains-toolbox", hasHardwareVulkanIcd = true),
        )
        val rootfs = Files.createTempDirectory("caracal-jb-env-").toFile()
        try {
            val env = resolveQuirkLaunchEnv("x11-xwayland", rootfs, exec = "idea")
            assertEquals("1", env["_JAVA_AWT_WM_NONREPARENTING"])
            assertEquals("1", env["NO_AT_BRIDGE"])
            assertEquals("1", env["QT_X11_NO_MITSHM"])
            assertEquals("1", env["JETBRAINS_CLIENT_DISABLE_SANDBOX"])
            assertEquals(
                "-Dide.browser.jcef.sandbox.enable=false " +
                    "-Dawt.toolkit.name=XToolkit -Dsun.java2d.vulkan=false " +
                    "-Dsun.java2d.xrender=false -Dsun.java2d.pmoffscreen=false",
                env["_JAVA_OPTIONS"],
            )
            val tbEnv = resolveQuirkLaunchEnv("x11-xwayland", rootfs, exec = "jetbrains-toolbox")
            assertEquals("-Dide.browser.jcef.sandbox.enable=false", tbEnv["_JAVA_OPTIONS"])
        } finally {
            rootfs.deleteRecursively()
        }

        val jbApp =
            CatalogManager.CatalogApp(
                id = "intellij-idea",
                name = "IntelliJ IDEA",
                summary = "IDE",
                packageName = "xwayland",
                version = "",
                exec = "idea",
                packages = listOf("xwayland"),
                quirkProfile = "x11-xwayland",
                archiveUrl = "https://data.services.jetbrains.com/products/releases?code=IIU#jb:IIU.linux",
            )
        val extras = resolveExtraRuntimePackages(jbApp.resolveFor(HostArchitecture.X86_64))
        assertTrue(extras.containsAll(listOf("libx11-6", "libasound2t64", "libnss3", "libfuse2t64")))
    }
}
