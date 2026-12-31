package dev.caracal.backend.tracebox

import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class DebianMirrorConfigTest {
    @Test
    fun presetLookupAndChineseMirrorDefaults() {
        assertEquals(DebianMirrorPreset.OFFICIAL, DebianMirrorPreset.fromId(null))
        assertEquals(DebianMirrorPreset.OFFICIAL, DebianMirrorPreset.fromId("unknown"))
        assertEquals(DebianMirrorPreset.TUNA, DebianMirrorPreset.fromId("tuna"))
        assertEquals(DebianMirrorPreset.USTC, DebianMirrorPreset.fromId("ustc"))
        assertEquals(DebianMirrorPreset.ALIYUN, DebianMirrorPreset.fromId("aliyun"))
        assertEquals(DebianMirrorPreset.BFSU, DebianMirrorPreset.fromId("bfsu"))
        assertEquals(DebianMirrorPreset.TENCENT, DebianMirrorPreset.fromId("tencent"))
        assertEquals(DebianMirrorPreset.NJU, DebianMirrorPreset.fromId("nju"))
        assertEquals(DebianMirrorPreset.CUSTOM, DebianMirrorPreset.fromId("custom"))

        assertTrue(DebianMirrorPreset.TUNA.aptUri.startsWith("http://mirrors.tuna.tsinghua.edu.cn/"))
        assertTrue(DebianMirrorPreset.USTC.securityUri.endsWith("/debian-security"))
        assertTrue(DebianMirrorPreset.TUNA.rootfsProxyPrefixes.isNotEmpty())
        assertTrue(DebianMirrorPreset.OFFICIAL.rootfsProxyPrefixes.isEmpty())
    }

    @Test
    fun urlValidationRejectsWhitespaceControlAndNonHttpSchemes() {
        assertTrue(DebianMirrorConfig.isValidHttpUrl("https://mirrors.tuna.tsinghua.edu.cn/debian"))
        assertTrue(DebianMirrorConfig.isValidHttpUrl("http://mirrors.ustc.edu.cn/debian/"))
        assertFalse(DebianMirrorConfig.isValidHttpUrl(""))
        assertFalse(DebianMirrorConfig.isValidHttpUrl("ftp://deb.debian.org/debian"))
        assertFalse(DebianMirrorConfig.isValidHttpUrl("file:///etc/apt"))
        assertFalse(DebianMirrorConfig.isValidHttpUrl("https://example.com/debian foo"))
        assertFalse(DebianMirrorConfig.isValidHttpUrl("https://example.com/debian\nSuites: sid"))
        assertFalse(DebianMirrorConfig.isValidHttpUrl("not a url"))
    }

    @Test
    fun customAptAndDerivedSecurityUri() {
        val sel =
            DebianMirrorSelection(
                preset = DebianMirrorPreset.CUSTOM,
                customAptUri = "https://mirror.example.org/debian/",
            )
        assertEquals("https://mirror.example.org/debian", DebianMirrorConfig.effectiveAptUri(sel))
        assertEquals(
            "https://mirror.example.org/debian-security",
            DebianMirrorConfig.effectiveSecurityUri(sel),
        )

        val explicitSec = sel.copy(customSecurityUri = "https://sec.example.org/debian-security/")
        assertEquals(
            "https://sec.example.org/debian-security",
            DebianMirrorConfig.effectiveSecurityUri(explicitSec),
        )

        val invalid = DebianMirrorSelection(preset = DebianMirrorPreset.CUSTOM, customAptUri = "ftp://bad")
        assertEquals(DebianMirrorPreset.OFFICIAL.aptUri, DebianMirrorConfig.effectiveAptUri(invalid))
    }

    @Test
    fun resolveRootfsUrlsOrdersMirrorFirstAndAlwaysAppendsOfficialFallback() {
        val artifact = RootfsProvisioner.PINNED_DEBIAN13.getValue("arm64")

        val officialUrls = DebianMirrorConfig.resolveRootfsUrls(artifact, DebianMirrorSelection.DEFAULT)
        assertEquals(listOf(artifact.url), officialUrls)

        val tunaUrls =
            DebianMirrorConfig.resolveRootfsUrls(
                artifact,
                DebianMirrorSelection(preset = DebianMirrorPreset.TUNA),
            )
        assertTrue(tunaUrls.size >= 2)
        assertEquals(artifact.url, tunaUrls.last())
        assertTrue(tunaUrls.first().endsWith("/${artifact.url}"))

        val customPrefix =
            DebianMirrorConfig.resolveRootfsUrls(
                artifact,
                DebianMirrorSelection(
                    preset = DebianMirrorPreset.CUSTOM,
                    customRootfsMirror = "https://proxy.example.org/",
                ),
            )
        assertEquals(listOf("https://proxy.example.org/${artifact.url}", artifact.url), customPrefix)

        val customDirect =
            DebianMirrorConfig.resolveRootfsUrls(
                artifact,
                DebianMirrorSelection(
                    preset = DebianMirrorPreset.CUSTOM,
                    customRootfsMirror = "https://cdn.example.org/debian13-arm64.tar.gz",
                ),
            )
        assertEquals(listOf("https://cdn.example.org/debian13-arm64.tar.gz", artifact.url), customDirect)
    }

    @Test
    fun applyAptSourcesWritesDeb822AndPreservesCustomLegacySources() {
        val rootfs = Files.createTempDirectory("caracal-mirror-").toFile()
        try {
            val legacy = File(rootfs, "etc/apt/sources.list")
            legacy.parentFile?.mkdirs()
            legacy.writeText("deb http://deb.debian.org/debian trixie main\n")

            DebianMirrorConfig.applyAptSources(
                rootfs,
                DebianMirrorSelection(preset = DebianMirrorPreset.USTC),
            )

            val deb822 = File(rootfs, "etc/apt/sources.list.d/debian.sources").readText(Charsets.UTF_8)
            assertTrue(deb822.contains("URIs: http://mirrors.ustc.edu.cn/debian"))
            assertTrue(deb822.contains("URIs: http://mirrors.ustc.edu.cn/debian-security"))
            assertTrue(deb822.contains("Suites: trixie trixie-updates"))
            assertTrue(deb822.contains("Suites: trixie-security"))
            assertTrue(deb822.contains("Signed-By: /usr/share/keyrings/debian-archive-keyring.pgp"))
            assertTrue(legacy.readText(Charsets.UTF_8).startsWith("# Managed by Caracal"))

            legacy.writeText("deb http://custom.internal/repo stable main\n")
            DebianMirrorConfig.applyAptSources(
                rootfs,
                DebianMirrorSelection(preset = DebianMirrorPreset.ALIYUN),
            )
            assertEquals(
                "deb http://custom.internal/repo stable main\n",
                legacy.readText(Charsets.UTF_8),
            )
        } finally {
            rootfs.deleteRecursively()
        }
    }

    @Test
    fun upgradesBuiltInMirrorsToHttpsWhenCaCertificatesPresent() {
        assertEquals(
            "https://deb.debian.org/debian",
            DebianMirrorConfig.upgradeBuiltInUriToHttps("http://deb.debian.org/debian"),
        )
        assertEquals(
            "https://mirrors.tuna.tsinghua.edu.cn/debian",
            DebianMirrorConfig.upgradeBuiltInUriToHttps("http://mirrors.tuna.tsinghua.edu.cn/debian"),
        )
        assertEquals(
            "http://custom.internal/debian",
            DebianMirrorConfig.upgradeBuiltInUriToHttps("http://custom.internal/debian"),
        )

        val rootfs = Files.createTempDirectory("caracal-mirror-https-").toFile()
        try {
            val sel = DebianMirrorSelection(preset = DebianMirrorPreset.TUNA)
            DebianMirrorConfig.applyAptSources(rootfs, sel)
            val httpSources = File(rootfs, "etc/apt/sources.list.d/debian.sources").readText(Charsets.UTF_8)
            assertTrue(httpSources.contains("URIs: http://mirrors.tuna.tsinghua.edu.cn/debian"))

            val caBundle = File(rootfs, "etc/ssl/certs/ca-certificates.crt")
            caBundle.parentFile?.mkdirs()
            caBundle.writeText("cert")
            DebianMirrorConfig.applyAptSources(rootfs, sel)
            val httpsSources = File(rootfs, "etc/apt/sources.list.d/debian.sources").readText(Charsets.UTF_8)
            assertTrue(httpsSources.contains("URIs: https://mirrors.tuna.tsinghua.edu.cn/debian"))
            assertTrue(httpsSources.contains("URIs: https://mirrors.tuna.tsinghua.edu.cn/debian-security"))
        } finally {
            rootfs.deleteRecursively()
        }
    }
}
