package dev.caracal.app

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class AdaptiveLayoutAndLicenseTest {
    @Test
    fun classifiesAdaptiveWidthBreakpoints() {
        assertEquals(AdaptiveWidthClass.COMPACT, classifyAdaptiveWidth(360))
        assertEquals(AdaptiveWidthClass.COMPACT, classifyAdaptiveWidth(599))
        assertEquals(AdaptiveWidthClass.MEDIUM, classifyAdaptiveWidth(600))
        assertEquals(AdaptiveWidthClass.MEDIUM, classifyAdaptiveWidth(839))
        assertEquals(AdaptiveWidthClass.EXPANDED, classifyAdaptiveWidth(840))
        assertEquals(AdaptiveWidthClass.EXPANDED, classifyAdaptiveWidth(1280))

        assertFalse(CaracalAdaptiveState(AdaptiveWidthClass.COMPACT, false, false).usePermanentDrawer)
        assertFalse(CaracalAdaptiveState(AdaptiveWidthClass.MEDIUM, false, false).usePermanentDrawer)
        assertFalse(CaracalAdaptiveState(AdaptiveWidthClass.EXPANDED, true, false).usePermanentDrawer)
        assertTrue(CaracalAdaptiveState(AdaptiveWidthClass.EXPANDED, false, false).usePermanentDrawer)
    }

    @Test
    fun formatsProductLabels() {
        assertEquals("Audio & Video", formatCategoryLabel("AudioVideo"))
        assertEquals("Text Editor", formatCategoryLabel("TextEditor"))
        assertEquals("Terminal", formatCategoryLabel("TerminalEmulator"))
        assertEquals("Web Browser", formatCategoryLabel("WebBrowser"))
        assertEquals("Graphics", formatCategoryLabel("RasterGraphics"))
        assertEquals("3D Graphics", formatCategoryLabel("3DGraphics"))
        assertEquals("Office", formatCategoryLabel("Office"))

        assertEquals("0 apps", formatAppCount(0))
        assertEquals("1 app", formatAppCount(1))
        assertEquals("12 apps", formatAppCount(12))

        assertEquals("Up to date", formatUpdateCount(0))
        assertEquals("1 update available", formatUpdateCount(1))
        assertEquals("4 updates available", formatUpdateCount(4))

        assertEquals("ARM64", formatArchBadge(HostArchitecture.ARM64))
        assertEquals("x86_64", formatArchBadge(HostArchitecture.X86_64))
    }

    @Test
    fun licenseCatalogIsCompleteAndFilterable() {
        val entries = LicenseRepository.allEntries()
        assertTrue(entries.isNotEmpty())
        assertEquals(entries.size, entries.map { it.id }.toSet().size)

        val caracal = entries.firstOrNull { it.id == LicenseRepository.CARACAL_ID }
        assertEquals("Apache-2.0", caracal?.spdxId)

        val requiredCategories = LicenseCategory.entries.filter { it != LicenseCategory.ALL }
        for (cat in requiredCategories) {
            assertTrue("Missing entries for $cat", entries.any { it.category == cat })
        }

        for (entry in entries) {
            assertTrue("Blank copyright on ${entry.id}", entry.copyright.isNotBlank())
            assertTrue("Blank spdxId on ${entry.id}", entry.spdxId.isNotBlank())
            assertTrue("Blank homepageUrl on ${entry.id}", entry.homepageUrl.isNotBlank())
        }

        val rustEntries = LicenseRepository.filterEntries(entries, LicenseCategory.RUST, "")
        assertTrue(rustEntries.isNotEmpty())
        assertTrue(rustEntries.all { it.category == LicenseCategory.RUST })

        val waylandMatches = LicenseRepository.filterEntries(entries, LicenseCategory.ALL, "wayland")
        assertTrue(waylandMatches.any { it.id == "wayland-rs" })
        assertTrue(waylandMatches.any { it.id == "wayland-xwayland" })

        val musl = entries.firstOrNull { it.id == "musl-libc" }
        assertEquals("MIT", musl?.spdxId)

        val unicodeIdent = entries.firstOrNull { it.id == "unicode-ident" }
        assertEquals("(MIT OR Apache-2.0) AND Unicode-3.0", unicodeIdent?.spdxId)
        assertEquals(LicenseTextId.UNICODE_3_0, unicodeIdent?.licenseTextId)

        val shim = entries.firstOrNull { it.id == "caracal-shim" }
        assertEquals("MIT OR Apache-2.0", shim?.spdxId)
        assertEquals(LicenseTextId.APACHE_OR_MIT, shim?.licenseTextId)
    }
}
