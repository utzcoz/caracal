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

    @Test
    fun debUrlResolverParsesAptPackagesIndexAndComparesDebianVersions() {
        val cursorIndex =
            """
            Package: cursor-sandbox-apparmor
            Version: 0.6.2
            Filename: pool/stable/c/cu/cursor-sandbox-apparmor_0.6.2_all.deb
            SHA256: 730425c5881a0220ccbb89f1b7d726c7ff8ebf3b2df4e8c30059836cb52f726b

            Package: cursor-nightly
            Version: 9.9.9
            Filename: pool/stable/c/cu/cursor-nightly_9.9.9_amd64.deb
            SHA256: 0138ad007aa25d7a9dade3253bc85082becba8f107648062f2eb7b2ce9fe237c

            Package: cursor
            Version: 3.9.0-1
            Filename: pool/stable/c/cu/cursor_3.9.0_amd64.deb
            SHA256: aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa

            Package: cursor
            Version: 3.37.9-1798656652
            Filename: pool/stable/c/cu/cursor_3.37.9_amd64.deb
            SHA256: E10463F346FA8145C68027CDB0C4033FECF523646C8984A617984E9EF7F69599
            """
                .trimIndent()
        val indexUrl = "https://downloads.cursor.com/aptrepo/dists/stable/main/binary-amd64/Packages"
        val resolved = AptPackagesResolver.extractDownload(cursorIndex, indexUrl, "cursor")
        assertEquals(
            "https://downloads.cursor.com/aptrepo/pool/stable/c/cu/cursor_3.37.9_amd64.deb",
            resolved?.downloadUrl,
        )
        assertEquals("e10463f346fa8145c68027cdb0c4033fecf523646c8984a617984e9ef7f69599", resolved?.sha256)
        assertEquals(null, AptPackagesResolver.extractDownload(cursorIndex, indexUrl, "missing"))

        assertTrue(DebianVersionComparator.compare("20.12914.0", "1.17180.0") > 0)
        assertTrue(DebianVersionComparator.compare("3.37.9-2", "3.9.0-1") > 0)
        assertTrue(DebianVersionComparator.compare("1.0~rc1", "1.0") < 0)
        assertTrue(DebianVersionComparator.compare("1:0.1", "9.9.9") > 0)
        assertEquals(0, DebianVersionComparator.compare("2.0-1", "2.0-1"))
    }

    @Test
    fun detectsAndMatchesInstalledNpmPackages() {
        assertEquals(
            "@anthropic-ai/claude-code",
            AppStoreManager.normalizeNpmPackageName("@anthropic-ai/claude-code"),
        )
        assertEquals(
            "@anthropic-ai/claude-code",
            AppStoreManager.normalizeNpmPackageName("@anthropic-ai/claude-code@2.1.358"),
        )
        assertEquals("opencode-ai", AppStoreManager.normalizeNpmPackageName("opencode-ai@1.19.6"))
        assertEquals("opencode-ai", AppStoreManager.normalizeNpmPackageName("opencode-ai"))

        val rootfs = Files.createTempDirectory("caracal-npm-detect-").toFile()
        try {
            val claudeDir = rootfs.resolve("usr/local/lib/node_modules/@anthropic-ai/claude-code")
            claudeDir.mkdirs()
            claudeDir.resolve("package.json").writeText("{}")
            val opencodeDir = rootfs.resolve("usr/local/lib/node_modules/opencode-ai")
            opencodeDir.mkdirs()
            opencodeDir.resolve("package.json").writeText("{}")
            val emptyDir = rootfs.resolve("usr/local/lib/node_modules/incomplete-pkg")
            emptyDir.mkdirs()

            val detected = AppStoreManager.detectInstalledPackages(rootfs, HostArchitecture.ARM64)
            assertEquals(setOf("npm:@anthropic-ai/claude-code", "npm:opencode-ai"), detected)

            val claudeApp =
                CatalogManager.CatalogApp(
                    id = "claude-code",
                    name = "Claude Code",
                    summary = "AI CLI",
                    packageName = "nodejs",
                    version = "",
                    exec = "foot -e claude",
                    packages = listOf("nodejs", "npm", "ca-certificates"),
                    npmPackage = "@anthropic-ai/claude-code",
                )
            val geminiApp =
                CatalogManager.CatalogApp(
                    id = "gemini-cli",
                    name = "Gemini CLI",
                    summary = "AI CLI",
                    packageName = "nodejs",
                    version = "",
                    exec = "foot -e gemini",
                    packages = listOf("nodejs", "npm", "ca-certificates"),
                    npmPackage = "@google/gemini-cli",
                )
            assertTrue(AppStoreManager.isInstalled(claudeApp, detected, HostArchitecture.ARM64))
            assertFalse(AppStoreManager.isInstalled(geminiApp, detected, HostArchitecture.ARM64))
        } finally {
            rootfs.deleteRecursively()
        }
    }

    @Test
    fun archiveResolverParsesJetBrainsReleasesAndDetectsInstalledArchives() {
        val json =
            """
            {
              "IIU": [
                {
                  "version": "2026.3.2",
                  "downloads": {
                    "linux": {
                      "link": "https://download.jetbrains.com/idea/idea-2026.3.2.tar.gz",
                      "checksumLink": "https://download.jetbrains.com/idea/idea-2026.3.2.tar.gz.sha256"
                    },
                    "linuxARM64": {
                      "link": "https://download.jetbrains.com/idea/idea-2026.3.2-aarch64.tar.gz",
                      "checksumLink": "https://download.jetbrains.com/idea/idea-2026.3.2-aarch64.tar.gz.sha256"
                    }
                  }
                }
              ]
            }
            """
                .trimIndent()
        val x64 = ArchiveUrlResolver.extractJetBrainsDownload(json, "IIU.linux")
        assertEquals("https://download.jetbrains.com/idea/idea-2026.3.2.tar.gz", x64?.downloadUrl)
        assertEquals(
            "https://download.jetbrains.com/idea/idea-2026.3.2.tar.gz.sha256",
            x64?.checksumUrl,
        )
        val arm = ArchiveUrlResolver.extractJetBrainsDownload(json, "IIU.linuxARM64")
        assertEquals("https://download.jetbrains.com/idea/idea-2026.3.2-aarch64.tar.gz", arm?.downloadUrl)
        assertEquals(null, ArchiveUrlResolver.extractJetBrainsDownload(json, "IIU.invalid"))

        val sha = "A".repeat(64)
        assertEquals(sha.lowercase(), ArchiveUrlResolver.parseSha256Text("$sha  idea-2026.3.2.tar.gz\n"))
        assertEquals(null, ArchiveUrlResolver.parseSha256Text("not-a-hash"))
    }

    @Test
    fun detectsAndMatchesInstalledArchiveApps() {
        val rootfs = Files.createTempDirectory("caracal-archive-detect-").toFile()
        try {
            val ideaDir = rootfs.resolve("opt/caracal/intellij-idea")
            ideaDir.mkdirs()
            ideaDir.resolve(".caracal-installed").writeText("")
            val partialDir = rootfs.resolve("opt/caracal/pycharm.tmp")
            partialDir.mkdirs()

            val detected = AppStoreManager.detectInstalledPackages(rootfs, HostArchitecture.X86_64)
            assertEquals(setOf("archive:intellij-idea"), detected)

            val ideaApp =
                CatalogManager.CatalogApp(
                    id = "intellij-idea",
                    name = "IntelliJ IDEA",
                    summary = "IDE",
                    packageName = "xwayland",
                    version = "",
                    exec = "idea",
                    packages = listOf("xwayland"),
                    quirkProfile = "x11-xwayland",
                    archiveUrl =
                        "https://data.services.jetbrains.com/products/releases?code=IIU#jb:IIU.linux",
                )
            val pycharmApp = ideaApp.copy(id = "pycharm", name = "PyCharm", exec = "pycharm")
            assertTrue(AppStoreManager.isInstalled(ideaApp, detected, HostArchitecture.X86_64))
            assertFalse(AppStoreManager.isInstalled(pycharmApp, detected, HostArchitecture.X86_64))
        } finally {
            rootfs.deleteRecursively()
        }
    }

    @Test
    fun prunesStaleSysvIpcFilesAndKeepsUnrelatedFiles() {
        val rootfs = Files.createTempDirectory("caracal-sysv-prune-").toFile()
        try {
            val shm = rootfs.resolve("dev/shm").apply { mkdirs() }
            val staleFiles =
                listOf(
                    shm.resolve("caracal_semkey_cd3c1ee0"),
                    shm.resolve("caracal_semid_026ab000"),
                    shm.resolve("caracal_shmkey_12345678"),
                    shm.resolve("caracal_shmid_00010000"),
                )
            staleFiles.forEach { it.writeText("x") }
            val keepFile = shm.resolve("other_shared_file").apply { writeText("keep") }

            CompositorLifecycle.pruneStaleSysvIpcFiles(rootfs)

            staleFiles.forEach { assertFalse(it.exists()) }
            assertTrue(keepFile.exists())
        } finally {
            rootfs.deleteRecursively()
        }
    }
}
