package dev.caracal.app

import java.io.ByteArrayInputStream
import java.io.IOException
import java.nio.file.Files
import java.security.MessageDigest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class AppStoreManagerTest {
    private val sampleStatus =
        """
        Package: foot
        Status: install ok installed
        Architecture: arm64

        Package: foot-terminfo
        Status: install ok installed
        Architecture: all

        Package: wine
        Status: install ok installed
        Architecture: amd64

        Package: gimp
        Status: deinstall ok config-files
        Architecture: arm64

        Package: code
        Status: install ok installed
        Architecture: arm64
        """
            .trimIndent()

    @Test
    fun parsesOnlyInstalledPackagesMatchingHostArchitecture() {
        val arm64Installed = AppStoreManager.parseDpkgStatus(sampleStatus, HostArchitecture.ARM64)
        assertEquals(setOf("foot", "foot-terminfo", "code"), arm64Installed)

        val x64Installed = AppStoreManager.parseDpkgStatus(sampleStatus, HostArchitecture.X86_64)
        assertEquals(setOf("foot-terminfo", "wine"), x64Installed)
    }

    @Test
    fun checksAppInstallationStatusPerArchitecture() {
        val foot =
            CatalogManager.CatalogApp(
                id = "foot",
                name = "Foot",
                summary = "Terminal",
                packageName = "foot",
                version = "",
                exec = "foot",
                packages = listOf("foot", "foot-terminfo"),
                architectures = setOf(HostArchitecture.ARM64, HostArchitecture.X86_64),
            )
        val wine =
            CatalogManager.CatalogApp(
                id = "wine",
                name = "Wine",
                summary = "Windows layer",
                packageName = "wine",
                version = "",
                exec = "winecfg",
                packages = listOf("wine"),
                architectures = setOf(HostArchitecture.X86_64),
            )

        val arm64Pkgs = AppStoreManager.parseDpkgStatus(sampleStatus, HostArchitecture.ARM64)
        assertTrue(AppStoreManager.isInstalled(foot, arm64Pkgs, HostArchitecture.ARM64))
        assertFalse(AppStoreManager.isInstalled(wine, arm64Pkgs, HostArchitecture.ARM64))

        val x64Pkgs = AppStoreManager.parseDpkgStatus(sampleStatus, HostArchitecture.X86_64)
        assertFalse(AppStoreManager.isInstalled(foot, x64Pkgs, HostArchitecture.X86_64))
        assertTrue(AppStoreManager.isInstalled(wine, x64Pkgs, HostArchitecture.X86_64))
    }

    @Test
    fun buildsCompositorCommandWithOptionalAudioBridge() {
        val withoutAudio =
            buildCompositorLaunchCommand("/run/session/compositor.pid", "/usr/local/bin/comp", false)
        assertFalse(withoutAudio.contains("pulseaudio"))
        assertFalse(withoutAudio.contains("caracal-audio-fwd"))
        assertTrue(withoutAudio.endsWith("exec /usr/local/bin/comp"))

        val withAudio =
            buildCompositorLaunchCommand("/run/session/compositor.pid", "/usr/local/bin/comp", true)
        assertTrue(withAudio.contains("pulseaudio --exit-idle-time=-1"))
        assertTrue(withAudio.contains("/etc/pulse/caracal.pa"))
        assertTrue(withAudio.contains("CARACAL_PULSE_DIR=/run/user/1000/pulse"))
        assertTrue(withAudio.contains("/usr/local/bin/caracal-audio-fwd"))
        assertTrue(withAudio.endsWith("exec /usr/local/bin/comp"))
    }

    @Test
    fun syntheticProcSpecsIncludeInotifyMaxWatches() {
        val specs = syntheticProcFileSpecs("6.6.0", 4, 1700000000L)
        val inotify = specs.first { it.second == "/proc/sys/fs/inotify/max_user_watches" }
        assertEquals("proc-inotify-max-watches", inotify.first)
        assertEquals("65536\n", inotify.third())
    }

    @Test
    fun debUrlResolverHandlesFragmentsJsonAndQqSigning() {
        assertEquals(
            "https://example.com/pcConfig.json" to "Linux.x64DownloadUrl.deb",
            DebUrlResolver.splitUrlFragment("https://example.com/pcConfig.json#Linux.x64DownloadUrl.deb"),
        )
        assertEquals(
            "https://example.com/app.deb" to null,
            DebUrlResolver.splitUrlFragment("https://example.com/app.deb"),
        )

        val larkJson = """{"code":0,"data":{"download_link":"https://sf-tb.larksuite.com/Lark.deb"}}"""
        assertEquals(
            "https://sf-tb.larksuite.com/Lark.deb",
            DebUrlResolver.extractDownloadUrlFromJson(larkJson, null),
        )

        val qqJson = """{"Linux":{"x64DownloadUrl":{"deb":"https://qqdl.gtimg.cn/qqfile/QQ_amd64.deb"}}}"""
        assertEquals(
            "https://qqdl.gtimg.cn/qqfile/QQ_amd64.deb",
            DebUrlResolver.extractDownloadUrlFromJson(qqJson, "Linux.x64DownloadUrl.deb"),
        )

        val badScheme = """{"data":{"download_link":"file:///etc/passwd"}}"""
        assertEquals(null, DebUrlResolver.extractDownloadUrlFromJson(badScheme, null))
        val httpScheme = """{"data":{"download_link":"http://example.com/app.deb"}}"""
        assertEquals(null, DebUrlResolver.extractDownloadUrlFromJson(httpScheme, null))
        assertEquals(null, DebUrlResolver.extractDownloadUrlFromJson("not json", null))

        assertEquals(
            "qq-web.cdn-go.cn",
            DebUrlResolver.extractVendorHost(
                "https://qq-web.cdn-go.cn/im.qq.com_new/latest/rainbow/pcConfig.json" +
                    "#Linux.x64DownloadUrl.deb",
            ),
        )

        assertTrue(DebUrlResolver.needsQqUrlSign("https://qqdl.gtimg.cn/qqfile/QQ_amd64.deb"))
        assertFalse(DebUrlResolver.needsQqUrlSign("https://qqdl.gtimg.cn/qqfile/QQ_amd64.deb?sign=abc&t=1"))
        assertFalse(DebUrlResolver.needsQqUrlSign("https://dldir1v6.qq.com/weixin/WeChatLinux_x86_64.deb"))

        val validMagic = "!<arch>\n".toByteArray(Charsets.US_ASCII)
        assertTrue(DebUrlResolver.isDebArchiveHeader(validMagic, validMagic.size))
        assertFalse(DebUrlResolver.isDebArchiveHeader("{\"data\":".toByteArray(Charsets.US_ASCII), 8))
        assertFalse(DebUrlResolver.isDebArchiveHeader(validMagic, 4))
    }

    @Test
    fun debUrlResolverEnforcesBoundedSizeAndSha256() {
        val dir = Files.createTempDirectory("caracal-deb-hash-").toFile()
        try {
            val payload = "!<arch>\ndemo-deb-payload".toByteArray(Charsets.US_ASCII)
            val expected =
                MessageDigest.getInstance("SHA-256").digest(payload).joinToString("") { "%02x".format(it) }
            val okTarget = dir.resolve("ok.deb")
            val actual =
                DebUrlResolver.copyBoundedAndHash(
                    ByteArrayInputStream(payload),
                    okTarget,
                    maxBytes = 1024L,
                    expectedSha256 = expected,
                )
            assertEquals(expected, actual)
            assertTrue(okTarget.isFile)

            val badHashTarget = dir.resolve("bad-hash.deb")
            val wrongHash = "0".repeat(64)
            var hashFailed = false
            try {
                DebUrlResolver.copyBoundedAndHash(
                    ByteArrayInputStream(payload),
                    badHashTarget,
                    maxBytes = 1024L,
                    expectedSha256 = wrongHash,
                )
            } catch (_: SecurityException) {
                hashFailed = true
            }
            assertTrue(hashFailed)
            assertFalse(badHashTarget.exists())

            val bigTarget = dir.resolve("big.deb")
            var sizeFailed = false
            try {
                DebUrlResolver.copyBoundedAndHash(
                    ByteArrayInputStream(payload),
                    bigTarget,
                    maxBytes = 8L,
                )
            } catch (_: IOException) {
                sizeFailed = true
            }
            assertTrue(sizeFailed)
            assertFalse(bigTarget.exists())
        } finally {
            dir.deleteRecursively()
        }
    }
}
