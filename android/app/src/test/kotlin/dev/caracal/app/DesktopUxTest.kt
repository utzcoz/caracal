package dev.caracal.app

import android.view.PointerIcon
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class DesktopUxTest {
    @Test
    fun cursorShapeMapperTranslatesWaylandShapesToPointerIcons() {
        assertEquals(PointerIcon.TYPE_ARROW, CursorShapeMapper.toAndroidPointerType(1))
        assertEquals(PointerIcon.TYPE_HAND, CursorShapeMapper.toAndroidPointerType(4))
        assertEquals(PointerIcon.TYPE_TEXT, CursorShapeMapper.toAndroidPointerType(9))
        assertEquals(PointerIcon.TYPE_GRAB, CursorShapeMapper.toAndroidPointerType(16))
        assertEquals(PointerIcon.TYPE_GRABBING, CursorShapeMapper.toAndroidPointerType(17))
        assertEquals(PointerIcon.TYPE_HORIZONTAL_DOUBLE_ARROW, CursorShapeMapper.toAndroidPointerType(26))
        assertEquals(PointerIcon.TYPE_VERTICAL_DOUBLE_ARROW, CursorShapeMapper.toAndroidPointerType(27))
        assertEquals(PointerIcon.TYPE_ARROW, CursorShapeMapper.toAndroidPointerType(0))
        assertEquals(PointerIcon.TYPE_ARROW, CursorShapeMapper.toAndroidPointerType(999))
    }

    @Test
    fun stylusPressureAndTiltEncodeAndClampProperly() {
        assertEquals(0, InputEventMapper.encodeStylusPressure(-0.25f))
        assertEquals(0, InputEventMapper.encodeStylusPressure(0f))
        assertEquals(32_768, InputEventMapper.encodeStylusPressure(0.5f))
        assertEquals(65_535, InputEventMapper.encodeStylusPressure(1f))
        assertEquals(65_535, InputEventMapper.encodeStylusPressure(1.8f))

        assertEquals(0, InputEventMapper.encodeStylusTilt(0f, 0f))

        val quarterPi = (Math.PI / 4.0).toFloat()
        val halfPi = (Math.PI / 2.0).toFloat()
        val pi = Math.PI.toFloat()

        val tilt0 = InputEventMapper.encodeStylusTilt(quarterPi, 0f)
        val x0 = (tilt0 shr 16).toShort().toInt()
        val y0 = (tilt0 and 0xFFFF).toShort().toInt()
        assertEquals(0, x0)
        assertEquals(4500, y0)

        val tilt90 = InputEventMapper.encodeStylusTilt(quarterPi, halfPi)
        val x90 = (tilt90 shr 16).toShort().toInt()
        val y90 = (tilt90 and 0xFFFF).toShort().toInt()
        assertEquals(-4500, x90)
        assertEquals(0, y90)

        val tilt180 = InputEventMapper.encodeStylusTilt(quarterPi, pi)
        val x180 = (tilt180 shr 16).toShort().toInt()
        val y180 = (tilt180 and 0xFFFF).toShort().toInt()
        assertEquals(0, x180)
        assertEquals(-4500, y180)
    }

    @Test
    fun clipboardDigestAndPngMagicBehaveCorrectly() {
        val textBytes = "hello".toByteArray(Charsets.UTF_8)
        val digestA = DesktopBridgeSync.computeClipDigest("text/plain", textBytes)
        val digestB = DesktopBridgeSync.computeClipDigest("TEXT/PLAIN", textBytes)
        val digestHtml = DesktopBridgeSync.computeClipDigest("text/html", textBytes)
        val digestOther =
            DesktopBridgeSync.computeClipDigest("text/plain", "world".toByteArray(Charsets.UTF_8))

        assertEquals(digestA, digestB)
        assertNotEquals(digestA, digestHtml)
        assertNotEquals(digestA, digestOther)
        assertEquals(64, digestA.length)

        val pngHeader = byteArrayOf(0x89.toByte(), 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A)
        assertTrue(DesktopBridgeSync.isPngMagic(pngHeader))
        assertFalse(DesktopBridgeSync.isPngMagic(pngHeader.copyOf(4)))
        val jpegHeader = byteArrayOf(0xFF.toByte(), 0xD8.toByte(), 0xFF.toByte(), 0xE0.toByte(), 0, 0, 0, 0)
        assertFalse(DesktopBridgeSync.isPngMagic(jpegHeader))
    }

    @Test
    fun dropStagingHelperSanitizesNamesAndFormatsUriList() {
        assertEquals("report.pdf", DropStagingHelper.sanitizeFileName("../../dir/report.pdf"))
        assertEquals("note.txt", DropStagingHelper.sanitizeFileName("C:\\temp\\note\u0000\n.txt"))
        assertEquals("dropped-file", DropStagingHelper.sanitizeFileName("   "))
        assertEquals("dropped-file", DropStagingHelper.sanitizeFileName("..."))
        assertEquals(128, DropStagingHelper.sanitizeFileName("a".repeat(200)).length)

        val payload =
            DropStagingHelper.buildUriListPayload(
                listOf(
                    "/home/caracal/Downloads/Dropped/My Report.pdf",
                    "relative/ignored.txt",
                    "/bad\u0000path",
                    "/home/caracal/Downloads/Dropped/photo.png",
                ),
            )
        val text = payload.toString(Charsets.UTF_8)
        assertEquals(
            "file:///home/caracal/Downloads/Dropped/My%20Report.pdf\r\n" +
                "file:///home/caracal/Downloads/Dropped/photo.png\r\n",
            text,
        )
    }

    @Test
    fun openWithMatcherRanksInstalledAppsByMimeType() {
        val apps =
            listOf(
                sampleApp("kate", "Kate"),
                sampleApp("okular", "Okular"),
                sampleApp("libreoffice", "LibreOffice"),
                sampleApp("gwenview", "Gwenview"),
                sampleApp("vlc", "VLC"),
                sampleApp("mpv", "mpv"),
                sampleApp("krita", "Krita"),
            )

        assertEquals(
            listOf("okular", "libreoffice", "krita"),
            OpenWithMatcher.rankAppsForMime("application/pdf", apps).take(3).map { it.id },
        )
        assertEquals(
            listOf("libreoffice", "okular"),
            OpenWithMatcher.rankAppsForMime(
                    "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                    apps,
                )
                .take(2)
                .map { it.id },
        )
        assertEquals(
            listOf("gwenview", "krita"),
            OpenWithMatcher.rankAppsForMime("image/png", apps).take(2).map { it.id },
        )
        assertEquals(
            listOf("vlc", "mpv"),
            OpenWithMatcher.rankAppsForMime("video/mp4", apps).take(2).map { it.id },
        )
        assertEquals(
            "kate",
            OpenWithMatcher.rankAppsForMime("text/plain", apps).first().id,
        )
        assertEquals(
            "gwenview",
            OpenWithMatcher.rankAppsForMime("application/x-unknown", apps).first().id,
        )
    }

    @Test
    fun resolveEffectiveLaunchExecQuotesExtraArgs() {
        val fileWithQuote = "/home/caracal/Downloads/Incoming/it's a doc.odt"
        val quoted = "'/home/caracal/Downloads/Incoming/it'\"'\"'s a doc.odt'"

        assertEquals(
            "libreoffice $quoted --nologo",
            resolveEffectiveLaunchExec("libreoffice", extraArgs = listOf(fileWithQuote)),
        )
        assertEquals(
            "mpv --player-operation-mode=pseudo-gui $quoted",
            resolveEffectiveLaunchExec("mpv", extraArgs = listOf(fileWithQuote)),
        )
        assertEquals(
            "chromium $quoted --ozone-platform=wayland --no-sandbox --no-zygote " +
                "--disable-gpu-sandbox --password-store=basic",
            resolveEffectiveLaunchExec(
                "chromium",
                quirkProfile = "chromium-ozone",
                extraArgs = listOf(fileWithQuote),
            ),
        )
        assertEquals(
            "kate $quoted",
            resolveEffectiveLaunchExec("kate", extraArgs = listOf(fileWithQuote)),
        )
    }

    @Test
    fun openWithActivityIsRegisteredAndPermissionsStaySeparated() {
        val mainManifest = locateManifest("src/main/AndroidManifest.xml").readText()
        val fossManifest = locateManifest("src/foss/AndroidManifest.xml").readText()

        assertTrue(mainManifest.contains("android:name=\".OpenWithLinuxActivity\""))
        assertTrue(mainManifest.contains("android.intent.action.VIEW"))
        assertTrue(mainManifest.contains("android.intent.action.SEND"))
        assertFalse(mainManifest.contains("MANAGE_EXTERNAL_STORAGE"))
        assertFalse(mainManifest.contains("REQUEST_INSTALL_PACKAGES"))

        assertTrue(fossManifest.contains("MANAGE_EXTERNAL_STORAGE"))
        assertTrue(fossManifest.contains("REQUEST_INSTALL_PACKAGES"))
    }

    private fun sampleApp(id: String, name: String): CatalogManager.CatalogApp =
        CatalogManager.CatalogApp(
            id = id,
            name = name,
            summary = "",
            packageName = id,
            version = "1.0",
            exec = id,
        )

    private fun locateManifest(relativePath: String): File {
        val direct = File(relativePath)
        val nested = File("android/app", relativePath)
        return if (direct.isFile) direct else nested
    }
}
