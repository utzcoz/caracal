package dev.caracal.app

import android.content.ClipData
import android.content.Context
import android.net.Uri
import android.view.View
import androidx.test.core.app.ApplicationProvider
import dev.caracal.protocol.CaracalProto
import java.io.File
import java.nio.file.Files
import java.nio.file.Paths
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class WindowingAndDndOutTest {
    private val context: Context
        get() = ApplicationProvider.getApplicationContext()

    @Test
    fun fractionalScalePolicyComputesQuarterStepsAndLogicalSizes() {
        val unit = DisplayScalePolicy.SCALE_1X_FIXED16
        assertEquals(unit, DisplayScalePolicy.computeFractionalScaleFixed16(0.75f))
        assertEquals(unit, DisplayScalePolicy.computeFractionalScaleFixed16(1.0f))
        assertEquals(unit * 5 / 4, DisplayScalePolicy.computeFractionalScaleFixed16(1.25f))
        assertEquals(unit * 3 / 2, DisplayScalePolicy.computeFractionalScaleFixed16(1.5f))
        assertEquals(unit * 7 / 4, DisplayScalePolicy.computeFractionalScaleFixed16(1.75f))
        assertEquals(unit * 2, DisplayScalePolicy.computeFractionalScaleFixed16(2.0f))
        assertEquals(unit * 5 / 2, DisplayScalePolicy.computeFractionalScaleFixed16(2.5f))
        assertEquals(unit * 3, DisplayScalePolicy.computeFractionalScaleFixed16(3.0f))
        assertEquals(unit * 3, DisplayScalePolicy.computeFractionalScaleFixed16(4.0f))

        assertEquals(0, DisplayScalePolicy.logicalDimensionFixed16(0, unit))
        assertEquals(1280, DisplayScalePolicy.logicalDimensionFixed16(1920, unit * 3 / 2))
        assertEquals(1536, DisplayScalePolicy.logicalDimensionFixed16(1920, unit * 5 / 4))
        assertEquals(960, DisplayScalePolicy.logicalDimensionFixed16(1920, unit * 2))
    }

    @Test
    fun windowBoundsStoreNormalizesKeysValidatesAndEvictsLru() {
        assertEquals("kwrite", WindowBoundsStore.normalizeKey("notes.txt — KWrite"))
        assertEquals("firefox", WindowBoundsStore.normalizeKey("Docs - Firefox"))
        assertEquals("my_app", WindowBoundsStore.normalizeKey("My App!"))

        assertNull(WindowBoundsStore.load(context, "unseen"))
        assertNull(WindowBoundsStore.buildLaunchBounds(context, "unseen"))

        WindowBoundsStore.save(context, "tiny", 100, 100)
        assertNull(WindowBoundsStore.load(context, "tiny"))

        WindowBoundsStore.save(context, "doc.txt — Kate", 1280, 800)
        assertEquals(SavedWindowSize(1280, 800), WindowBoundsStore.load(context, "other.txt — Kate"))
        val bounds = WindowBoundsStore.buildLaunchBounds(context, "Kate")
        assertNotNull(bounds)
        assertEquals(1280, bounds!!.width())
        assertEquals(800, bounds.height())

        for (i in 0 until WindowBoundsStore.MAX_ENTRIES + 5) {
            WindowBoundsStore.save(context, "app_$i", 800 + i, 600)
        }
        assertNull(WindowBoundsStore.load(context, "Kate"))
        assertNull(WindowBoundsStore.load(context, "app_0"))
        assertEquals(
            SavedWindowSize(800 + WindowBoundsStore.MAX_ENTRIES + 4, 600),
            WindowBoundsStore.load(context, "app_${WindowBoundsStore.MAX_ENTRIES + 4}"),
        )
    }

    @Test
    fun dragOutClipBuilderConfinesFileUris() {
        val rootfs = Files.createTempDirectory("caracal-dnd-out-").toFile()
        try {
            val docDir = File(rootfs, "home/caracal/Documents").apply { mkdirs() }
            val sampleFile = File(docDir, "my report.txt").apply { writeText("hello") }
            val outsideFile =
                File(rootfs, "etc/passwd").apply {
                    parentFile?.mkdirs()
                    writeText("root:x:0:0")
                }
            assertTrue(sampleFile.isFile && outsideFile.isFile)

            val uriPayload =
                ("# comment\r\n" +
                        "file:///home/caracal/Documents/my%20report.txt\r\n" +
                        "file:///home/caracal/Documents/../etc/passwd\r\n" +
                        "file:///etc/passwd\r\n" +
                        "file:///home/caracal/Documents/missing.txt\r\n")
                    .toByteArray(Charsets.UTF_8)
            val uriResult =
                DragOutClipBuilder.buildAndroidDragClipData(context, rootfs, "text/uri-list", uriPayload)
            assertNotNull(uriResult)
            assertEquals(1, uriResult!!.first.itemCount)
            assertEquals(View.DRAG_FLAG_GLOBAL or View.DRAG_FLAG_GLOBAL_URI_READ, uriResult.second)
            assertTrue(uriResult.first.getItemAt(0).uri.toString().contains("Documents%2Fmy%20report.txt"))

            val blockedResult =
                DragOutClipBuilder.buildAndroidDragClipData(
                    context,
                    rootfs,
                    "text/uri-list",
                    "file:///etc/passwd\r\n".toByteArray(Charsets.UTF_8),
                )
            assertNull(blockedResult)
        } finally {
            rootfs.deleteRecursively()
        }
    }

    @Test
    fun dragOutClipBuilderHandlesPngHtmlTextAndBounds() {
        val rootfs = Files.createTempDirectory("caracal-dnd-data-").toFile()
        try {
            val pngResult =
                DragOutClipBuilder.buildAndroidDragClipData(
                    context,
                    rootfs,
                    "image/png",
                    byteArrayOf(0x89.toByte(), 0x50, 0x4E, 0x47),
                )
            assertNotNull(pngResult)
            assertEquals(View.DRAG_FLAG_GLOBAL or View.DRAG_FLAG_GLOBAL_URI_READ, pngResult!!.second)

            val htmlResult =
                DragOutClipBuilder.buildAndroidDragClipData(
                    context,
                    rootfs,
                    "text/html",
                    "<b>Hi</b>".toByteArray(Charsets.UTF_8),
                )
            assertNotNull(htmlResult)
            assertEquals("Hi", htmlResult!!.first.getItemAt(0).text.toString())
            assertEquals("<b>Hi</b>", htmlResult.first.getItemAt(0).htmlText)
            assertEquals(View.DRAG_FLAG_GLOBAL, htmlResult.second)

            val textResult =
                DragOutClipBuilder.buildAndroidDragClipData(
                    context,
                    rootfs,
                    "text/plain;charset=utf-8",
                    "plain drag".toByteArray(Charsets.UTF_8),
                )
            assertNotNull(textResult)
            assertEquals("plain drag", textResult!!.first.getItemAt(0).text.toString())

            assertNull(
                DragOutClipBuilder.buildAndroidDragClipData(context, rootfs, "text/plain", ByteArray(0)),
            )
            assertNull(
                DragOutClipBuilder.buildAndroidDragClipData(
                    context,
                    rootfs,
                    "text/plain",
                    ByteArray(CaracalProto.CTRL_MAX_CLIP_BYTES + 1),
                ),
            )
        } finally {
            rootfs.deleteRecursively()
        }
    }

    @Test
    fun resolveExtraRuntimePackagesIncludesKdeRuntimeDeps() {
        val apps = CatalogManager.loadVerifiedCatalog(context).apps
        val sysmon = apps.first { it.id == "plasma-systemmonitor" }
        val elisa = apps.first { it.id == "elisa" }
        val sysmonExtras = resolveExtraRuntimePackages(sysmon.resolveFor(HostArchitecture.X86_64))
        val elisaExtras = resolveExtraRuntimePackages(elisa.resolveFor(HostArchitecture.X86_64))
        assertTrue("qml6-module-org-kde-coreaddons" in sysmonExtras)
        assertTrue("vlc-plugin-base" in elisaExtras)
    }

    @Test
    fun dragOutAndDropStagingUseExternalizedHomeForSlotSymlink() {
        val baseDir = Files.createTempDirectory("caracal-ext-home-test-").toFile()
        try {
            val slotDir = File(baseDir, "rootfs-slots/debian-13").apply { mkdirs() }
            val extHome = File(baseDir, "home/caracal").apply { mkdirs() }
            val rootfsLink = File(baseDir, "rootfs")
            Files.createSymbolicLink(rootfsLink.toPath(), Paths.get("rootfs-slots/debian-13"))
            assertTrue(slotDir.isDirectory)

            val docDir = File(extHome, "Documents").apply { mkdirs() }
            File(docDir, "report.txt").writeText("external-home")
            val uriPayload = "file:///home/caracal/Documents/report.txt\r\n".toByteArray(Charsets.UTF_8)
            val uriResult =
                DragOutClipBuilder.buildAndroidDragClipData(context, rootfsLink, "text/uri-list", uriPayload)
            assertNotNull(uriResult)
            assertEquals(1, uriResult!!.first.itemCount)

            val pngResult =
                DragOutClipBuilder.buildAndroidDragClipData(
                    context,
                    rootfsLink,
                    "image/png",
                    byteArrayOf(0x89.toByte(), 0x50, 0x4E, 0x47),
                )
            assertNotNull(pngResult)
            assertTrue(File(extHome, ".cache/caracal-drag-out.png").isFile)
            assertTrue(!File(slotDir, "home/caracal/.cache/caracal-drag-out.png").exists())

            val srcFile = File(baseDir, "incoming.txt").apply { writeText("dropped-body") }
            val clip = ClipData.newRawUri("file", Uri.fromFile(srcFile))
            val drop = DropStagingHelper.extractDropPayload(context, rootfsLink, clip)
            assertNotNull(drop)
            assertEquals("text/uri-list", drop!!.first)
            val staged = File(extHome, "Downloads/Dropped/incoming.txt")
            assertTrue(staged.isFile)
            assertEquals("dropped-body", staged.readText())
            assertTrue(!File(slotDir, "home/caracal/Downloads/Dropped/incoming.txt").exists())
        } finally {
            baseDir.deleteRecursively()
        }
    }
}
