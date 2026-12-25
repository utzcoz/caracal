package dev.caracal.app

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
}
