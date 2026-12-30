package dev.caracal.backend.tracebox

import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SubsystemMigratorTest {
    @Test
    fun readSchemaVersionHandlesAbsentInvalidAndValidValues() {
        val rootfs = Files.createTempDirectory("caracal-schema-").toFile()
        try {
            assertEquals(0, SubsystemMigrator.readSchemaVersion(rootfs))
            val versionFile = File(rootfs, "etc/caracal/schema-version").apply { parentFile?.mkdirs() }
            versionFile.writeText("not-a-number\n")
            assertEquals(0, SubsystemMigrator.readSchemaVersion(rootfs))
            versionFile.writeText("-5\n")
            assertEquals(0, SubsystemMigrator.readSchemaVersion(rootfs))
            versionFile.writeText("2\n")
            assertEquals(2, SubsystemMigrator.readSchemaVersion(rootfs))
        } finally {
            rootfs.deleteRecursively()
        }
    }

    @Test
    fun ensureStandardUserCreatesAccountsDirsAndXdgSymlinkIdempotently() {
        val rootfs = Files.createTempDirectory("caracal-user-").toFile()
        try {
            File(rootfs, "etc").mkdirs()
            File(rootfs, "etc/passwd").writeText("root:x:0:0:root:/root:/bin/bash\n")
            File(rootfs, "etc/group").writeText("root:x:0:\nsudo:x:27:\naudio:x:29:existing\n")
            File(rootfs, "etc/shadow").writeText("root:*:19800:0:99999:7:::\n")

            SubsystemMigrator.ensureStandardUserAndMigrateRoot(rootfs)
            val passwdOnce = File(rootfs, "etc/passwd").readText()
            val groupOnce = File(rootfs, "etc/group").readText()
            val shadowOnce = File(rootfs, "etc/shadow").readText()

            assertTrue(passwdOnce.contains("caracal:x:1000:1000:Caracal User:/home/caracal:/bin/bash"))
            assertTrue(groupOnce.contains("caracal:x:1000:"))
            assertTrue(groupOnce.contains("sudo:x:27:caracal"))
            assertTrue(groupOnce.contains("audio:x:29:existing,caracal"))
            assertTrue(groupOnce.contains("video:x:44:caracal"))
            assertTrue(groupOnce.contains("plugdev:x:46:caracal"))
            assertTrue(groupOnce.contains("render:x:992:caracal"))
            assertTrue(shadowOnce.contains("caracal:!:19800:0:99999:7:::"))

            for (dir in
                listOf(
                    "home/caracal/.config",
                    "home/caracal/.local/share",
                    "home/caracal/.cache",
                    "home/caracal/.local/state",
                    "home/caracal/Desktop",
                    "home/caracal/Documents",
                    "home/caracal/Downloads",
                    "run/user/1000/pulse",
                )) {
                assertTrue("Expected dir $dir", File(rootfs, dir).isDirectory)
            }

            val xdgLink = File(rootfs, "run/xdg").toPath()
            assertTrue(Files.isSymbolicLink(xdgLink))
            assertEquals("user/1000", Files.readSymbolicLink(xdgLink).toString())
            assertEquals(
                SubsystemMigrator.CURRENT_SCHEMA_VERSION,
                SubsystemMigrator.readSchemaVersion(rootfs),
            )
            assertTrue(SubsystemMigrator.CURRENT_SCHEMA_VERSION >= 17)

            SubsystemMigrator.ensureStandardUserAndMigrateRoot(rootfs)
            assertEquals(passwdOnce, File(rootfs, "etc/passwd").readText())
            assertEquals(groupOnce, File(rootfs, "etc/group").readText())
            assertEquals(shadowOnce, File(rootfs, "etc/shadow").readText())
        } finally {
            rootfs.deleteRecursively()
        }
    }

    @Test
    fun migratesRootEntriesHandlesCollisionsAndRewritesConfigs() {
        val rootfs = Files.createTempDirectory("caracal-migrate-").toFile()
        try {
            File(rootfs, "etc").mkdirs()
            val rootDir = File(rootfs, "root").apply { mkdirs() }
            val homeDir = File(rootfs, "home/caracal").apply { mkdirs() }
            File(rootDir, ".bashrc").writeText("# keep in root\n")
            File(rootDir, ".profile").writeText("# keep in root\n")
            File(rootDir, ".cache/item").apply {
                parentFile?.mkdirs()
                writeText("cache")
            }
            File(rootDir, "notes.txt").writeText("from-root")
            File(rootDir, "conflict.txt").writeText("root-version")
            File(homeDir, "conflict.txt").writeText("home-version")
            File(rootDir, ".config/gtk-3.0/bookmarks").apply {
                parentFile?.mkdirs()
                writeText("file:///root/Documents Documents\n")
            }
            File(rootDir, ".config/user-dirs.dirs").apply {
                parentFile?.mkdirs()
                writeText("XDG_DOWNLOAD_DIR=\"/root/Downloads\"\n")
            }

            val movedFirst = SubsystemMigrator.ensureStandardUserAndMigrateRoot(rootfs)
            assertTrue(movedFirst >= 3)
            assertTrue(File(rootDir, ".bashrc").isFile)
            assertTrue(File(rootDir, ".profile").isFile)
            assertTrue(File(rootDir, ".cache/item").isFile)
            assertTrue(File(rootDir, "README_MOVED.txt").isFile)
            assertEquals("from-root", File(homeDir, "notes.txt").readText())
            assertEquals("home-version", File(homeDir, "conflict.txt").readText())
            assertEquals("root-version", File(homeDir, "Migrated-From-Root/conflict.txt").readText())
            assertEquals(
                "file:///home/caracal/Documents Documents\n",
                File(homeDir, ".config/gtk-3.0/bookmarks").readText(),
            )
            assertEquals(
                "XDG_DOWNLOAD_DIR=\"/home/caracal/Downloads\"\n",
                File(homeDir, ".config/user-dirs.dirs").readText(),
            )

            val movedSecond = SubsystemMigrator.ensureStandardUserAndMigrateRoot(rootfs)
            assertEquals(0, movedSecond)
        } finally {
            rootfs.deleteRecursively()
        }
    }

    @Test
    fun runtimeManifestRoundTripsApkVersionCode() {
        val json =
            RuntimeManifestIo.formatManifestJson(
                apkVersionCode = 42L,
                apkVersionName = "0.6.0-rc\"1",
                arch = "arm64",
                protoVersion = 1,
                schemaVersion = SubsystemMigrator.CURRENT_SCHEMA_VERSION,
                runtimeDigest = "deadbeef0123",
            )
        assertEquals(42L, RuntimeManifestIo.parseApkVersionCode(json))
        assertEquals("deadbeef0123", RuntimeManifestIo.parseRuntimeDigest(json))
        assertTrue(json.contains("\"schemaVersion\": ${SubsystemMigrator.CURRENT_SCHEMA_VERSION}"))
        assertTrue(json.contains("\"0.6.0-rc\\\"1\""))
    }

    @Test
    fun parseCompositorVersionJsonHandlesMergedTraceboxStderr() {
        val output =
            """
            caracal-tracebox: rootfs=/data/rootfs loader=/lib/libcaracal_loader.so
            {"component":"caracal-compositor","protoVersion":1,"minProtoVersion":1,"maxProtoVersion":2,"abi":"amd64"}
            caracal-tracebox: exit 0
            """
                .trimIndent()
        val info = SubsystemMigrator.parseCompositorVersionJson(output)
        assertEquals("caracal-compositor", info?.component)
        assertEquals(1, info?.protoVersion)
        assertEquals(1, info?.minProtoVersion)
        assertEquals(2, info?.maxProtoVersion)
        assertEquals("amd64", info?.abi)
        assertNull(SubsystemMigrator.parseCompositorVersionJson("not json at all"))
        assertNull(SubsystemMigrator.parseCompositorVersionJson("""{"component":"caracal-compositor"}"""))
    }

    @Test
    fun needsMigrationDetectsSchemaVersionRuntimeAndDigestChanges() {
        val cur = SubsystemMigrator.CURRENT_SCHEMA_VERSION
        assertFalse(SubsystemMigrator.needsMigration(cur, 10L, 10L, true, "abc", "abc"))
        assertFalse(SubsystemMigrator.needsMigration(cur, 10L, 10L, true, null, ""))
        assertTrue(SubsystemMigrator.needsMigration(cur - 1, 10L, 10L, true, "abc", "abc"))
        assertTrue(SubsystemMigrator.needsMigration(cur, 9L, 10L, true, "abc", "abc"))
        assertTrue(SubsystemMigrator.needsMigration(cur, 10L, 10L, false, "abc", "abc"))
        assertTrue(SubsystemMigrator.needsMigration(cur, 10L, 10L, true, "old", "new"))
        assertTrue(SubsystemMigrator.needsMigration(cur, 10L, 10L, true, null, "new"))
    }

    @Test
    fun runtimeManifestBackupAndRestorePreservesVersionDigestAndSchema() {
        val rootfs = Files.createTempDirectory("caracal-backup-rootfs-").toFile()
        val backupDir = Files.createTempDirectory("caracal-backup-store-").toFile()
        try {
            val manifestFile = File(rootfs, RuntimeManifestIo.MANIFEST_REL_PATH)
            val schemaFile = File(rootfs, "etc/caracal/schema-version")
            val oldManifest =
                RuntimeManifestIo.formatManifestJson(
                    apkVersionCode = 7L,
                    apkVersionName = "0.7.0",
                    arch = "amd64",
                    protoVersion = 1,
                    schemaVersion = 17,
                    runtimeDigest = "old-digest",
                )
            SubsystemMigrator.writeTextAtomic(manifestFile, oldManifest)
            SubsystemMigrator.writeTextAtomic(schemaFile, "17\n")

            RuntimeManifestIo.backupManagedFiles(rootfs, backupDir)

            val newManifest =
                RuntimeManifestIo.formatManifestJson(
                    apkVersionCode = 8L,
                    apkVersionName = "0.8.0",
                    arch = "amd64",
                    protoVersion = 1,
                    schemaVersion = SubsystemMigrator.CURRENT_SCHEMA_VERSION,
                    runtimeDigest = "new-digest",
                )
            SubsystemMigrator.writeTextAtomic(manifestFile, newManifest)
            SubsystemMigrator.writeTextAtomic(schemaFile, "${SubsystemMigrator.CURRENT_SCHEMA_VERSION}\n")

            RuntimeManifestIo.restoreBackup(backupDir, rootfs)

            assertEquals(7L, RuntimeManifestIo.readApkVersionCode(rootfs))
            assertEquals("old-digest", RuntimeManifestIo.readRuntimeDigest(rootfs))
            assertEquals(17, SubsystemMigrator.readSchemaVersion(rootfs))
        } finally {
            rootfs.deleteRecursively()
            backupDir.deleteRecursively()
        }
    }

    @Test
    fun hostDnsResolverFormatsAndChecksManualOverride() {
        val formatted =
            HostDnsResolver.formatResolvConf(
                listOf("fe80::1%wlan0", "10.0.0.53", "10.0.0.53"),
                "corp.local, example.com",
            )
        assertTrue(formatted.contains("search corp.local example.com\n"))
        assertTrue(formatted.contains("nameserver fe80::1\n"))
        assertTrue(formatted.contains("nameserver 10.0.0.53\n"))
        assertFalse(formatted.contains("%wlan0"))

        val fallback = HostDnsResolver.formatResolvConf(listOf("  ", ""))
        assertTrue(fallback.contains("nameserver 8.8.8.8\n"))
        assertTrue(fallback.contains("nameserver 1.1.1.1\n"))
        assertTrue(fallback.contains("nameserver 2001:4860:4860::8888\n"))

        val rootfs = Files.createTempDirectory("caracal-dns-").toFile()
        try {
            assertTrue(HostDnsResolver.shouldBindDynamicResolv(rootfs))
            File(rootfs, "etc/caracal/resolv.conf.manual").apply {
                parentFile?.mkdirs()
                writeText("manual")
            }
            assertFalse(HostDnsResolver.shouldBindDynamicResolv(rootfs))
        } finally {
            rootfs.deleteRecursively()
        }
    }

    @Test
    fun migratesLegacyKdeGlobalsStubWhilePreservingCustomPalette() {
        val rootfs = Files.createTempDirectory("caracal-kde-").toFile()
        try {
            val fullPalette =
                "[Colors:Window]\nBackgroundNormal=32,35,38\n[General]\nColorScheme=BreezeDark\n"
            File(rootfs, "etc/xdg/kdeglobals").apply {
                parentFile?.mkdirs()
                writeText(fullPalette)
            }
            val userKde =
                File(rootfs, "home/caracal/.config/kdeglobals").apply {
                    parentFile?.mkdirs()
                    writeText("[General]\nColorScheme=BreezeDark\n")
                }

            SubsystemMigrator.ensureStandardUserAndMigrateRoot(rootfs)
            assertEquals(fullPalette, userKde.readText())

            val customPalette = "[Colors:Window]\nBackgroundNormal=255,255,255\n"
            userKde.writeText(customPalette)
            SubsystemMigrator.ensureStandardUserAndMigrateRoot(rootfs)
            assertEquals(customPalette, userKde.readText())
        } finally {
            rootfs.deleteRecursively()
        }
    }
}
