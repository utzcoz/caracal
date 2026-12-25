package dev.caracal.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class HostArchitectureTest {
    @Test
    fun detectsAbiPriorityAndFallbacks() {
        assertEquals(
            HostArchitecture.ARM64,
            HostArchitecture.detect(arrayOf("arm64-v8a", "x86_64"), "x86_64"),
        )
        assertEquals(
            HostArchitecture.X86_64,
            HostArchitecture.detect(arrayOf("x86_64", "arm64-v8a"), "aarch64"),
        )
        assertEquals(HostArchitecture.ARM64, HostArchitecture.detect(arrayOf("armeabi-v7a"), "aarch64"))
        assertEquals(HostArchitecture.X86_64, HostArchitecture.detect(emptyArray(), "amd64"))
        assertEquals(HostArchitecture.ARM64, HostArchitecture.detect(emptyArray(), "unknown-arch"))
    }

    @Test
    fun parsesKnownArchitectureAliases() {
        assertEquals(HostArchitecture.ARM64, HostArchitecture.parse("arm64"))
        assertEquals(HostArchitecture.ARM64, HostArchitecture.parse("arm64-v8a"))
        assertEquals(HostArchitecture.ARM64, HostArchitecture.parse("AARCH64"))
        assertEquals(HostArchitecture.X86_64, HostArchitecture.parse("x86_64"))
        assertEquals(HostArchitecture.X86_64, HostArchitecture.parse("amd64"))
        assertEquals(HostArchitecture.X86_64, HostArchitecture.parse("x64"))
        assertNull(HostArchitecture.parse("riscv64"))
    }

    @Test
    fun matchesDebianPackageArchitectures() {
        assertTrue(HostArchitecture.ARM64.matchesDebianPackageArch("arm64"))
        assertTrue(HostArchitecture.ARM64.matchesDebianPackageArch("all"))
        assertFalse(HostArchitecture.ARM64.matchesDebianPackageArch("amd64"))

        assertTrue(HostArchitecture.X86_64.matchesDebianPackageArch("amd64"))
        assertTrue(HostArchitecture.X86_64.matchesDebianPackageArch("all"))
        assertFalse(HostArchitecture.X86_64.matchesDebianPackageArch("arm64"))
    }
}
