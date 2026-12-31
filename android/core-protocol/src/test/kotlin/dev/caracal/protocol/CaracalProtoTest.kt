package dev.caracal.protocol

import java.nio.ByteBuffer
import java.nio.ByteOrder
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class CaracalProtoTest {
    @Test
    fun wireMagicsMatchFourCcAscii() {
        assertEquals("CRCW", toFourCc(CaracalProto.MAGIC_CTRL))
        assertEquals("CRNP", toFourCc(CaracalProto.MAGIC_INPUT))
        assertEquals("CRDB", toFourCc(CaracalProto.MAGIC_META))
        assertEquals("CRTR", toFourCc(CaracalProto.MAGIC_TRLR))
        assertEquals("CRCM", toFourCc(CaracalProto.MAGIC_CAM))
        assertEquals("CRUS", toFourCc(CaracalProto.MAGIC_USB))
        assertEquals("CRBK", toFourCc(CaracalProto.MAGIC_UBLK))
        assertEquals("CRGS", toFourCc(CaracalProto.MAGIC_GPU))
        assertEquals("CRLB", toFourCc(CaracalProto.MAGIC_BIND))
        assertEquals("CRPT", toFourCc(CaracalProto.MAGIC_PORTAL))
        assertEquals("CR3D", toFourCc(CaracalProto.MAGIC_CR3D))
    }

    @Test
    fun structSizesAndAudioConstantsAreConsistent() {
        assertEquals(1, CaracalProto.PROTO_VERSION)
        assertEquals(152, CaracalProto.CTRL_WINDOW_CREATE_BYTES)
        assertEquals(24, CaracalProto.CTRL_WINDOW_RESIZE_BYTES)
        assertEquals(8, CaracalProto.CTRL_WINDOW_ID_BYTES)
        assertEquals(24, CaracalProto.CTRL_DISPLAY_METRICS_BYTES)
        assertEquals(16, CaracalProto.CTRL_CLIPBOARD_HDR_BYTES)
        assertEquals(16, CaracalProto.CTRL_IME_COMMIT_HDR_BYTES)
        assertEquals(16, CaracalProto.CTRL_IME_DELETE_SURROUNDING_BYTES)
        assertEquals(16, CaracalProto.CTRL_CURSOR_SHAPE_BYTES)
        assertEquals(16, CaracalProto.CTRL_POINTER_LOCK_BYTES)
        assertEquals(0, CaracalProto.POINTER_LOCK_UNLOCKED)
        assertEquals(1, CaracalProto.POINTER_LOCK_LOCKED)
        assertEquals(2, CaracalProto.POINTER_LOCK_CONFINED)
        assertEquals(16, CaracalProto.CTRL_WINDOW_ICON_HDR_BYTES)
        assertEquals(24, CaracalProto.CTRL_DND_DROP_HDR_BYTES)
        assertEquals(2 * 1024 * 1024, CaracalProto.CTRL_MAX_CLIP_BYTES)
        assertEquals(128, CaracalProto.CTRL_MAX_ICON_DIM)
        assertEquals(1, CaracalProto.IME_PREEDIT_HAS_CURSOR)
        assertEquals(16, CaracalProto.PRESENT_HELLO_BYTES)
        assertEquals(36, CaracalProto.INPUT_MSG_BYTES)
        assertEquals(13, CaracalProto.INPUT_PTR_LEAVE)
        assertEquals(14, CaracalProto.INPUT_TABLET_PROXIMITY_IN)
        assertEquals(19, CaracalProto.INPUT_TABLET_BUTTON)
        assertEquals(20, CaracalProto.INPUT_PTR_REL_MOTION)
        assertEquals(1, CaracalProto.INPUT_KEY_HAS_MODS)
        assertEquals(1, CaracalProto.INPUT_KEY_MOD_SHIFT)
        assertEquals(2, CaracalProto.INPUT_KEY_MOD_LOCK)
        assertEquals(4, CaracalProto.INPUT_KEY_MOD_CTRL)
        assertEquals(8, CaracalProto.INPUT_KEY_MOD_ALT)
        assertEquals(16, CaracalProto.INPUT_KEY_MOD_NUM)
        assertEquals(64, CaracalProto.INPUT_KEY_MOD_SUPER)
        assertEquals(1, CaracalProto.INPUT_AXIS_FIXED256)
        assertEquals(64, CaracalProto.PRESENT_TRAILER_BYTES)
        assertEquals(32, CaracalProto.PRESENT_DAMAGE_BYTES)
        assertEquals(32, CaracalProto.PRESENT_GPU_REF_BYTES)
        assertEquals(0x200, CaracalProto.PRESENT_FMT_BGRA_PASSTHROUGH)
        assertEquals(0x400, CaracalProto.PRESENT_FMT_SLOT_DAMAGE)
        assertEquals(0x800, CaracalProto.PRESENT_FMT_AHB_ZERO_COPY)
        assertEquals(0x0004, CaracalProto.PRESENT_FRAME_BGRA)
        assertEquals(0x0008, CaracalProto.PRESENT_FRAME_OPAQUE)
        assertEquals(0x0010, CaracalProto.PRESENT_FRAME_HAS_DAMAGE)
        assertEquals(0x0020, CaracalProto.PRESENT_FRAME_GPU_RES)
        assertEquals(0xCA00000000000000uL, CaracalProto.CARACAL_DMABUF_MOD_VENDOR)
        assertEquals(0xFF00000000000000uL, CaracalProto.CARACAL_DMABUF_MOD_MASK)
        assertEquals(0x00FFFFFFFFFFFFFFuL, CaracalProto.CARACAL_DMABUF_TOKEN_MASK)
        assertEquals(15, CaracalProto.GPU_OP_EXPORT_AHB)
        assertEquals(16, CaracalProto.GPU_OP_IMPORT_AHB)
        assertEquals(1, CaracalProto.GPU_FLAG_EXPORT_TOKEN)
        assertEquals(2, CaracalProto.GPU_FLAG_RELEASE_TOKEN)
        assertEquals(3, CaracalProto.PRESENT_SWAPCHAIN_SLOTS)
        assertEquals(CaracalProto.AUDIO_CHANNELS * 2, CaracalProto.AUDIO_BYTES_PER_FRAME)
        assertEquals(48_000, CaracalProto.AUDIO_RATE)
        assertEquals(16 * 1024 * 1024, CaracalProto.GPU_MAX_PAYLOAD)
    }

    @Test
    fun cr3dConstantsMatchProtocol() {
        assertEquals(5L, CaracalProto.GPU_PARAM_EXECBUFFER_CAPS)
        assertEquals(1L, CaracalProto.GPU_EXEC_CAP_AHB_SYNC)
        assertEquals(1L shl 1, CaracalProto.GPU_EXEC_CAP_VK_CLEAR)
        assertEquals(1L shl 2, CaracalProto.GPU_EXEC_CAP_VK_BLIT)
        assertEquals(1L shl 3, CaracalProto.GPU_EXEC_CAP_VK_GRAPHICS)
        assertEquals(1L shl 4, CaracalProto.GPU_EXEC_CAP_VK_COMPUTE)
        assertEquals(1L shl 5, CaracalProto.GPU_EXEC_CAP_VENUS_VTEST)
        assertEquals(1, CaracalProto.CR3D_OP_CLEAR)
        assertEquals(2, CaracalProto.CR3D_OP_BLIT)
        assertEquals(3, CaracalProto.CR3D_OP_CREATE_SHADER)
        assertEquals(4, CaracalProto.CR3D_OP_DESTROY_SHADER)
        assertEquals(5, CaracalProto.CR3D_OP_DRAW)
        assertEquals(6, CaracalProto.CR3D_OP_DISPATCH_COMPUTE)
    }

    @Test
    fun opcodeTablesAreUniqueAndOrdered() {
        val ctrlOps =
            listOf(
                CaracalProto.CTRL_WINDOW_CREATE,
                CaracalProto.CTRL_WINDOW_DESTROY,
                CaracalProto.CTRL_WINDOW_TITLE,
                CaracalProto.CTRL_WINDOW_RESIZE,
                CaracalProto.CTRL_WINDOW_ACTIVATE,
                CaracalProto.CTRL_DISPLAY_METRICS,
                CaracalProto.CTRL_EXEC_COMMAND,
                CaracalProto.CTRL_CLIPBOARD_SET,
                CaracalProto.CTRL_IME_COMMIT,
                CaracalProto.CTRL_IME_PREEDIT,
                CaracalProto.CTRL_IME_DELETE_SURROUNDING,
                CaracalProto.CTRL_CURSOR_SHAPE,
                CaracalProto.CTRL_WINDOW_ICON,
                CaracalProto.CTRL_DND_DROP,
                CaracalProto.CTRL_DND_OUT,
                CaracalProto.CTRL_POINTER_LOCK,
            )
        assertEquals((1..16).toList(), ctrlOps)

        val usbOps =
            listOf(
                CaracalProto.USB_OP_LIST,
                CaracalProto.USB_OP_OPEN,
                CaracalProto.USB_OP_CLOSE,
                CaracalProto.USB_OP_CONTROL,
                CaracalProto.USB_OP_BULK_IO,
            )
        assertEquals((1..5).toList(), usbOps)

        val ublkOps = listOf(CaracalProto.UBLK_OP_INFO, CaracalProto.UBLK_OP_READ, CaracalProto.UBLK_OP_WRITE)
        assertEquals((1..3).toList(), ublkOps)

        val portalOps =
            listOf(
                CaracalProto.PORTAL_OP_NOTIFY,
                CaracalProto.PORTAL_OP_SECRET_PUT,
                CaracalProto.PORTAL_OP_SECRET_GET,
                CaracalProto.PORTAL_OP_SECRET_DEL,
                CaracalProto.PORTAL_OP_OPEN_URL,
                CaracalProto.PORTAL_OP_PRINT_PDF,
                CaracalProto.PORTAL_OP_SCREENCAST_START,
                CaracalProto.PORTAL_OP_SCREENCAST_STOP,
                CaracalProto.PORTAL_OP_OPEN_FILE,
                CaracalProto.PORTAL_OP_SAVE_FILE,
            )
        assertEquals((1..10).toList(), portalOps)
        assertEquals(CaracalProto.PORTAL_OP_SAVE_FILE, CaracalProto.PORTAL_OP_MAX)
        assertTrue(CaracalProto.CAMERA_MAX_WIDTH >= CaracalProto.CAMERA_DEFAULT_WIDTH)
        assertTrue(CaracalProto.CAMERA_MAX_HEIGHT >= CaracalProto.CAMERA_DEFAULT_HEIGHT)
    }

    private fun toFourCc(value: Int): String {
        val bytes = ByteBuffer.allocate(4).order(ByteOrder.LITTLE_ENDIAN).putInt(value).array()
        return String(bytes, Charsets.US_ASCII)
    }
}
