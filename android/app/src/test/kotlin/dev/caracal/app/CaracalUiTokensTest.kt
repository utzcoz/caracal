package dev.caracal.app

import dev.caracal.backend.tracebox.RootfsProvisioner
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class CaracalUiTokensTest {
    @Test
    fun formatsBytesToMegabytes() {
        assertEquals("0.0 MB", formatBytesMb(0L))
        assertEquals("1.0 MB", formatBytesMb(1_048_576L))
        assertEquals("28.8 MB", formatBytesMb(30_213_496L))
    }

    @Test
    fun selectsStarterAppsPreferringFootAndKwrite() {
        val sample =
            listOf(
                fakeApp("kolourpaint"),
                fakeApp("kwrite"),
                fakeApp("chromium"),
                fakeApp("foot"),
            )
        assertEquals(listOf("foot", "kwrite"), selectStarterApps(sample).map { it.id })

        val fallback = listOf(fakeApp("alpha"), fakeApp("beta"), fakeApp("gamma"))
        assertEquals(listOf("alpha", "beta"), selectStarterApps(fallback).map { it.id })
    }

    @Test
    fun detectsBundledGuestRuntimePresence() {
        val dir =
            File.createTempFile("caracal-rt-", "").apply {
                delete()
                mkdirs()
            }
        try {
            assertFalse(RootfsProvisioner.isGuestRuntimePresent(dir))
            val comp = File(dir, "usr/local/bin/caracal-compositor")
            comp.parentFile?.mkdirs()
            comp.writeText("stub")
            assertTrue(RootfsProvisioner.isGuestRuntimePresent(dir))
        } finally {
            dir.deleteRecursively()
        }
    }

    private fun fakeApp(id: String): CatalogManager.CatalogApp =
        CatalogManager.CatalogApp(
            id = id,
            name = id,
            summary = "summary",
            packageName = id,
            version = "1.0",
            exec = id,
            packages = listOf(id),
            categories = listOf("System"),
            quirkProfile = "wayland-native",
            architectures = setOf(HostArchitecture.ARM64, HostArchitecture.X86_64),
            archOverrides = emptyMap(),
        )
}
