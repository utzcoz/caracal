package dev.caracal.protocol

/** Mirrors constants in crates/caracal-proto/src/lib.rs (version 1). */
object CaracalProto {
    const val PROTO_VERSION = 1

    const val MAGIC_CTRL = 0x57435243
    const val MAGIC_INPUT = 0x504E5243
    const val MAGIC_META = 0x42445243
    const val MAGIC_TRLR = 0x52545243
    const val MAGIC_CAM = 0x4D435243
    const val MAGIC_USB = 0x53555243
    const val MAGIC_UBLK = 0x4B425243
    const val MAGIC_GPU = 0x53475243
    const val MAGIC_BIND = 0x424C5243
    const val MAGIC_PORTAL = 0x54505243
    const val MAGIC_ELEVATE = 0x56455243

    const val CTRL_WINDOW_CREATE = 1
    const val CTRL_WINDOW_DESTROY = 2
    const val CTRL_WINDOW_TITLE = 3
    const val CTRL_WINDOW_RESIZE = 4
    const val CTRL_WINDOW_ACTIVATE = 5
    const val CTRL_DISPLAY_METRICS = 6
    const val CTRL_EXEC_COMMAND = 7
    const val CTRL_CLIPBOARD_SET = 8
    const val CTRL_IME_COMMIT = 9
    const val CTRL_IME_PREEDIT = 10
    const val CTRL_IME_DELETE_SURROUNDING = 11
    const val CTRL_CURSOR_SHAPE = 12
    const val CTRL_WINDOW_ICON = 13
    const val CTRL_DND_DROP = 14
    const val CTRL_DND_OUT = 15
    const val CTRL_POINTER_LOCK = 16
    const val POINTER_LOCK_UNLOCKED = 0
    const val POINTER_LOCK_LOCKED = 1
    const val POINTER_LOCK_CONFINED = 2
    const val IME_PREEDIT_HAS_CURSOR = 1
    const val CTRL_MAX_CLIP_BYTES = 2 * 1024 * 1024
    const val CTRL_MAX_ICON_DIM = 128
    const val CTRL_MAX_ICON_BYTES = 16 + (CTRL_MAX_ICON_DIM * CTRL_MAX_ICON_DIM * 4)
    const val CTRL_WINDOW_CREATE_BYTES = 152
    const val CTRL_WINDOW_RESIZE_BYTES = 24
    const val CTRL_WINDOW_ID_BYTES = 8
    const val CTRL_DISPLAY_METRICS_BYTES = 24
    const val CTRL_CLIPBOARD_HDR_BYTES = 16
    const val CTRL_IME_COMMIT_HDR_BYTES = 16
    const val CTRL_IME_DELETE_SURROUNDING_BYTES = 16
    const val CTRL_CURSOR_SHAPE_BYTES = 16
    const val CTRL_POINTER_LOCK_BYTES = 16
    const val CTRL_WINDOW_ICON_HDR_BYTES = 16
    const val CTRL_DND_DROP_HDR_BYTES = 24
    const val PRESENT_HELLO_BYTES = 16
    const val PRESENT_HELLO_SWAPCHAIN = 0x0001

    const val INPUT_MSG_BYTES = 36
    const val INPUT_READY = 1
    const val INPUT_BTN_TAP = 1 shl 16
    const val INPUT_KEY_HAS_MODS = 1 shl 0
    const val INPUT_KEY_MOD_SHIFT = 1 shl 0
    const val INPUT_KEY_MOD_LOCK = 1 shl 1
    const val INPUT_KEY_MOD_CTRL = 1 shl 2
    const val INPUT_KEY_MOD_ALT = 1 shl 3
    const val INPUT_KEY_MOD_NUM = 1 shl 4
    const val INPUT_KEY_MOD_SUPER = 1 shl 6
    const val INPUT_AXIS_FIXED256 = 1 shl 0
    const val INPUT_AXIS_DEFER_FRAME = 0x80
    const val INPUT_PTR_LEAVE = 13
    const val INPUT_TABLET_PROXIMITY_IN = 14
    const val INPUT_TABLET_PROXIMITY_OUT = 15
    const val INPUT_TABLET_DOWN = 16
    const val INPUT_TABLET_UP = 17
    const val INPUT_TABLET_MOTION = 18
    const val INPUT_TABLET_BUTTON = 19
    const val INPUT_PTR_REL_MOTION = 20
    const val TABLET_TOOL_PEN = 1
    const val TABLET_TOOL_ERASER = 2

    const val PRESENT_FMT_RGBA8888 = 1
    const val PRESENT_FMT_SWAPCHAIN = 0x100
    const val PRESENT_FMT_BGRA_PASSTHROUGH = 0x200
    const val PRESENT_FMT_SLOT_DAMAGE = 0x400
    const val PRESENT_FMT_AHB_ZERO_COPY = 0x800
    const val PRESENT_SWAPCHAIN_SLOTS = 3
    const val PRESENT_TRAILER_BYTES = 64
    const val PRESENT_DAMAGE_BYTES = 32
    const val PRESENT_GPU_REF_BYTES = 32
    const val PRESENT_ACK = 1
    const val PRESENT_FRAME_MAGIC = 0x46
    const val PRESENT_RELEASE_MAGIC = 0x52
    const val PRESENT_FRAME_BGRA = 0x0004
    const val PRESENT_FRAME_OPAQUE = 0x0008
    const val PRESENT_FRAME_HAS_DAMAGE = 0x0010
    const val PRESENT_FRAME_GPU_RES = 0x0020
    const val PRESENT_REL_HAS_FENCE = 0x0001
    const val PRESENT_REL_UNUSABLE = 0x0002
    const val CARACAL_DMABUF_MOD_VENDOR = 0xCA00000000000000uL
    const val CARACAL_DMABUF_MOD_MASK = 0xFF00000000000000uL
    const val CARACAL_DMABUF_TOKEN_MASK = 0x00FFFFFFFFFFFFFFuL

    const val AUDIO_RATE = 48000
    const val AUDIO_CHANNELS = 2
    const val AUDIO_BYTES_PER_FRAME = 4

    const val CAMERA_DEFAULT_WIDTH = 640
    const val CAMERA_DEFAULT_HEIGHT = 480
    const val CAMERA_MAX_WIDTH = 1920
    const val CAMERA_MAX_HEIGHT = 1080
    const val CAMERA_FMT_YUYV = 0x56595559
    const val CAMERA_FMT_NV12 = 0x3231564E
    const val CAMERA_FMT_I420 = 0x32315559

    const val GPU_MAX_PAYLOAD = 16 * 1024 * 1024
    const val GPU_OP_EXPORT_AHB = 15
    const val GPU_OP_IMPORT_AHB = 16
    const val GPU_FLAG_EXPORT_TOKEN = 1
    const val GPU_FLAG_RELEASE_TOKEN = 2
    const val GPU_PARAM_VULKAN_API = 1L
    const val GPU_PARAM_AHB_SUPPORTED = 2L
    const val GPU_PARAM_MAX_CONTEXTS = 3L
    const val GPU_PARAM_MAX_RESOURCES = 4L
    const val GPU_STATUS_OK = 0
    const val GPU_STATUS_ERR_INVALID = 1
    const val GPU_STATUS_ERR_NOMEM = 2
    const val GPU_STATUS_ERR_UNSUPPORTED = 3

    const val BIND_OP_ADD = 1
    const val BIND_OP_REMOVE = 2
    const val BIND_FLAG_READONLY = 1

    const val USB_OP_LIST = 1
    const val USB_OP_OPEN = 2
    const val USB_OP_CLOSE = 3
    const val USB_OP_CONTROL = 4
    const val USB_OP_BULK_IO = 5
    const val UBLK_OP_INFO = 1
    const val UBLK_OP_READ = 2
    const val UBLK_OP_WRITE = 3

    const val PORTAL_OP_NOTIFY = 1
    const val PORTAL_OP_SECRET_PUT = 2
    const val PORTAL_OP_SECRET_GET = 3
    const val PORTAL_OP_SECRET_DEL = 4
    const val PORTAL_OP_OPEN_URL = 5
    const val PORTAL_OP_PRINT_PDF = 6
    const val PORTAL_OP_SCREENCAST_START = 7
    const val PORTAL_OP_SCREENCAST_STOP = 8
    const val PORTAL_OP_OPEN_FILE = 9
    const val PORTAL_OP_SAVE_FILE = 10
    const val PORTAL_OP_MAX = PORTAL_OP_SAVE_FILE

    const val ELEVATE_MAX_PAYLOAD = 64 * 1024
    const val ELEVATE_FLAG_PRESERVE_ENV = 1 shl 0
    const val ELEVATE_FLAG_NON_INTERACTIVE = 1 shl 1
    const val ELEVATE_STATUS_OK = 0
    const val ELEVATE_STATUS_DENIED = 1
    const val ELEVATE_STATUS_DISABLED = 2
    const val ELEVATE_STATUS_INVALID = 3
    const val ELEVATE_STATUS_SPAWN_ERR = 4
}
