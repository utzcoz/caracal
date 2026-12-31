use core::mem::{size_of, zeroed};
use core::ptr;
use core::sync::atomic::{AtomicU32, Ordering};
use std::os::unix::io::RawFd;

pub const PROTO_VERSION: u16 = 1;

// FourCC magic values (little-endian dumps read as ASCII).
pub const MAGIC_CTRL: u32 = 0x5743_5243; // "CRCW"
pub const MAGIC_INPUT: u32 = 0x504E_5243; // "CRNP"
pub const MAGIC_META: u32 = 0x4244_5243; // "CRDB"
pub const MAGIC_TRLR: u32 = 0x5254_5243; // "CRTR"
pub const MAGIC_CAM: u32 = 0x4D43_5243; // "CRCM"
pub const MAGIC_USB: u32 = 0x5355_5243; // "CRUS"
pub const MAGIC_UBLK: u32 = 0x4B42_5243; // "CRBK"
pub const MAGIC_GPU: u32 = 0x5347_5243; // "CRGS"
pub const MAGIC_BIND: u32 = 0x424C_5243; // "CRLB"
pub const MAGIC_PORTAL: u32 = 0x5450_5243; // "CRPT"
pub const MAGIC_ELEVATE: u32 = 0x5645_5243; // "CREV"

// Envelope header limits.
pub const CTRL_MAX_EXEC_BYTES: u32 = 16 * 1024;
pub const CTRL_MAX_CLIP_BYTES: u32 = 2 * 1024 * 1024;
pub const CTRL_MAX_CURSOR_DIM: u32 = 256;
pub const CTRL_MAX_ICON_DIM: u32 = 128;
pub const CTRL_MAX_ICON_BYTES: u32 = 16 + (CTRL_MAX_ICON_DIM * CTRL_MAX_ICON_DIM * 4);
pub const GPU_MAX_PAYLOAD: u32 = 16 * 1024 * 1024;
pub const USB_BLK_MAX_IO_BYTES: u32 = 1024 * 1024;

// Input plane constants.
pub const INPUT_READY: u8 = 1;
pub const INPUT_BTN_TAP: u32 = 1 << 16;
pub const INPUT_KEY_HAS_MODS: u32 = 1 << 0;
pub const INPUT_KEY_MOD_SHIFT: u32 = 1 << 0;
pub const INPUT_KEY_MOD_LOCK: u32 = 1 << 1;
pub const INPUT_KEY_MOD_CTRL: u32 = 1 << 2;
pub const INPUT_KEY_MOD_ALT: u32 = 1 << 3;
pub const INPUT_KEY_MOD_NUM: u32 = 1 << 4;
pub const INPUT_KEY_MOD_SUPER: u32 = 1 << 6;
pub const INPUT_AXIS_FIXED256: u32 = 1 << 0;
pub const INPUT_AXIS_DEFER_FRAME: u32 = 0x80;

pub const INPUT_KEY: u16 = 1;
pub const INPUT_PTR_MOTION: u16 = 2;
pub const INPUT_PTR_BUTTON: u16 = 3;
pub const INPUT_PTR_AXIS: u16 = 4;
pub const INPUT_TOUCH_DOWN: u16 = 5;
pub const INPUT_TOUCH_UP: u16 = 6;
pub const INPUT_TOUCH_MOTION: u16 = 7;
pub const INPUT_TOUCH_CANCEL: u16 = 8;
pub const INPUT_TOUCH_FRAME: u16 = 9;
pub const INPUT_PINCH_BEGIN: u16 = 10;
pub const INPUT_PINCH_UPDATE: u16 = 11;
pub const INPUT_PINCH_END: u16 = 12;
pub const INPUT_PTR_LEAVE: u16 = 13;
pub const INPUT_TABLET_PROXIMITY_IN: u16 = 14;
pub const INPUT_TABLET_PROXIMITY_OUT: u16 = 15;
pub const INPUT_TABLET_DOWN: u16 = 16;
pub const INPUT_TABLET_UP: u16 = 17;
pub const INPUT_TABLET_MOTION: u16 = 18;
pub const INPUT_TABLET_BUTTON: u16 = 19;
pub const INPUT_PTR_REL_MOTION: u16 = 20;
pub const TABLET_TOOL_PEN: u32 = 1;
pub const TABLET_TOOL_ERASER: u32 = 2;

// Control plane message types.
pub const CTRL_WINDOW_CREATE: u16 = 1;
pub const CTRL_WINDOW_DESTROY: u16 = 2;
pub const CTRL_WINDOW_TITLE: u16 = 3;
pub const CTRL_WINDOW_RESIZE: u16 = 4;
pub const CTRL_WINDOW_ACTIVATE: u16 = 5;
pub const CTRL_DISPLAY_METRICS: u16 = 6;
pub const CTRL_EXEC_COMMAND: u16 = 7;
pub const CTRL_CLIPBOARD_SET: u16 = 8;
pub const CTRL_IME_COMMIT: u16 = 9;
pub const CTRL_IME_PREEDIT: u16 = 10;
pub const CTRL_IME_DELETE_SURROUNDING: u16 = 11;
pub const CTRL_CURSOR_SHAPE: u16 = 12;
pub const CTRL_WINDOW_ICON: u16 = 13;
pub const CTRL_DND_DROP: u16 = 14;
pub const CTRL_DND_OUT: u16 = 15;
pub const CTRL_POINTER_LOCK: u16 = 16;
pub const POINTER_LOCK_UNLOCKED: u32 = 0;
pub const POINTER_LOCK_LOCKED: u32 = 1;
pub const POINTER_LOCK_CONFINED: u32 = 2;
pub const IME_PREEDIT_HAS_CURSOR: u32 = 1;

// Present plane constants.
pub const PRESENT_FMT_RGBA8888: u32 = 1;
pub const PRESENT_FMT_SWAPCHAIN: u32 = 0x100;
pub const PRESENT_FMT_BGRA_PASSTHROUGH: u32 = 0x200;
pub const PRESENT_FMT_SLOT_DAMAGE: u32 = 0x400;
pub const PRESENT_FMT_AHB_ZERO_COPY: u32 = 0x800;
pub const PRESENT_SWAPCHAIN_SLOTS: u32 = 3;
pub const PRESENT_HELLO_SWAPCHAIN: u16 = 0x0001;
pub const PRESENT_ACK: u8 = 1;
pub const PRESENT_FRAME_MAGIC: u8 = 0x46; // 'F'
pub const PRESENT_RELEASE_MAGIC: u8 = 0x52; // 'R'
pub const PRESENT_FRAME_HAS_FENCE: u16 = 0x0001;
pub const PRESENT_FRAME_SETTLED: u16 = 0x0002;
pub const PRESENT_FRAME_BGRA: u16 = 0x0004;
pub const PRESENT_FRAME_OPAQUE: u16 = 0x0008;
pub const PRESENT_FRAME_HAS_DAMAGE: u16 = 0x0010;
pub const PRESENT_FRAME_GPU_RES: u16 = 0x0020;
pub const CARACAL_DMABUF_MOD_VENDOR: u64 = 0xCA00_0000_0000_0000;
pub const CARACAL_DMABUF_MOD_MASK: u64 = 0xFF00_0000_0000_0000;
pub const CARACAL_DMABUF_TOKEN_MASK: u64 = 0x00FF_FFFF_FFFF_FFFF;
pub const PRESENT_REL_HAS_FENCE: u16 = 0x0001;
pub const PRESENT_REL_UNUSABLE: u16 = 0x0002;
pub const PRESENT_TRAILER_BYTES: u64 = 64;
pub const PRESENT_WRITER_BIT: u32 = 0x8000_0000;
pub const PRESENT_LOCK_SPIN_ITERS: u32 = 1024;
pub const PRESENT_LOCK_YIELD_ITERS: u32 = 16;
pub const PRESENT_LOCK_SLEEP_NS: i64 = 250_000; // 250 us
pub const PRESENT_LOCK_TIMEOUT_NS: u64 = 100_000_000; // 100 ms

// Audio constants.
pub const AUDIO_RATE: u32 = 48_000;
pub const AUDIO_CHANNELS: u32 = 2;
pub const AUDIO_BYTES_PER_FRAME: u32 = 4;

// Camera constants.
pub const CAMERA_DEFAULT_WIDTH: u32 = 640;
pub const CAMERA_DEFAULT_HEIGHT: u32 = 480;
pub const CAMERA_MIN_WIDTH: u32 = 160;
pub const CAMERA_MIN_HEIGHT: u32 = 120;
pub const CAMERA_MAX_WIDTH: u32 = 1920;
pub const CAMERA_MAX_HEIGHT: u32 = 1080;
pub const CAMERA_FMT_YUYV: u32 = 0x5659_5559;
pub const CAMERA_FMT_NV12: u32 = 0x3231_564E;
pub const CAMERA_FMT_I420: u32 = 0x3231_5559;

// GPU RPC opcodes.
pub const GPU_OP_PING: u16 = 1;
pub const GPU_OP_GET_PARAM: u16 = 2;
pub const GPU_OP_GET_CAPS: u16 = 3;
pub const GPU_OP_CONTEXT_INIT: u16 = 4;
pub const GPU_OP_RESOURCE_CREATE_3D: u16 = 5;
pub const GPU_OP_RESOURCE_CREATE_BLOB: u16 = 6;
pub const GPU_OP_RESOURCE_UNREF: u16 = 7;
pub const GPU_OP_RESOURCE_INFO: u16 = 8;
pub const GPU_OP_EXPORT_BLOB: u16 = 9;
pub const GPU_OP_IMPORT_FD: u16 = 10;
pub const GPU_OP_EXECBUFFER: u16 = 11;
pub const GPU_OP_TRANSFER_TO_HOST: u16 = 12;
pub const GPU_OP_TRANSFER_FROM_HOST: u16 = 13;
pub const GPU_OP_WAIT: u16 = 14;
pub const GPU_OP_EXPORT_AHB: u16 = 15;
pub const GPU_OP_IMPORT_AHB: u16 = 16;

// GPU RPC flags.
pub const GPU_FLAG_EXPORT_TOKEN: u32 = 1;
pub const GPU_FLAG_RELEASE_TOKEN: u32 = 2;
pub const GPU_FLAG_DAMAGE_RECT: u32 = 4;
pub const GPU_FLAG_RETURN_FENCE: u32 = 8;
pub const GPU_RESP_FLAG_HAS_FENCE: u32 = 1;

// GPU RPC parameter keys and status codes.
pub const GPU_PARAM_VULKAN_API: u64 = 1;
pub const GPU_PARAM_AHB_SUPPORTED: u64 = 2;
pub const GPU_PARAM_MAX_CONTEXTS: u64 = 3;
pub const GPU_PARAM_MAX_RESOURCES: u64 = 4;
pub const GPU_PARAM_EXECBUFFER_CAPS: u64 = 5;
pub const GPU_EXEC_CAP_AHB_SYNC: u64 = 1 << 0;
pub const GPU_EXEC_CAP_VK_CLEAR: u64 = 1 << 1;
pub const GPU_EXEC_CAP_VK_BLIT: u64 = 1 << 2;
pub const GPU_EXEC_CAP_VK_GRAPHICS: u64 = 1 << 3;
pub const GPU_EXEC_CAP_VK_COMPUTE: u64 = 1 << 4;
pub const GPU_EXEC_CAP_VENUS_VTEST: u64 = 1 << 5;
pub const GPU_STATUS_OK: u16 = 0;
pub const GPU_STATUS_ERR_INVALID: u16 = 1;
pub const GPU_STATUS_ERR_NOMEM: u16 = 2;
pub const GPU_STATUS_ERR_UNSUPPORTED: u16 = 3;

// CR3D execbuffer command stream constants.
pub const MAGIC_CR3D: u32 = 0x4433_5243; // "CR3D"
pub const CR3D_VERSION: u16 = 1;
pub const CR3D_MAX_CMDS: u16 = 256;
pub const CR3D_MAX_SHADER_BYTES: u32 = 256 * 1024;
pub const CR3D_MAX_VERTICES: u32 = 65_536;
pub const CR3D_MAX_DISPATCH_DIM: u32 = 65_535;
pub const CR3D_OP_CLEAR: u16 = 1;
pub const CR3D_OP_BLIT: u16 = 2;
pub const CR3D_OP_CREATE_SHADER: u16 = 3;
pub const CR3D_OP_DESTROY_SHADER: u16 = 4;
pub const CR3D_OP_DRAW: u16 = 5;
pub const CR3D_OP_DISPATCH_COMPUTE: u16 = 6;
pub const CR3D_STAGE_VERTEX: u32 = 1;
pub const CR3D_STAGE_FRAGMENT: u32 = 2;
pub const CR3D_STAGE_COMPUTE: u32 = 3;
pub const CR3D_TOPO_TRIANGLE_LIST: u32 = 0;
pub const CR3D_TOPO_TRIANGLE_STRIP: u32 = 1;
pub const CR3D_DRAW_FLAG_CLEAR: u32 = 1 << 0;
pub const CR3D_DRAW_FLAG_BLEND_ALPHA: u32 = 1 << 1;
pub const CR3D_FILTER_NEAREST: u32 = 0;
pub const CR3D_FILTER_LINEAR: u32 = 1;
pub const SPIRV_MAGIC: u32 = 0x0723_0203;

// Late bind-mount RPC opcodes and flags.
pub const BIND_OP_ADD: u16 = 1;
pub const BIND_OP_REMOVE: u16 = 2;
pub const BIND_FLAG_READONLY: u32 = 1;

// USB and USB block RPC opcodes.
pub const USB_OP_LIST: u16 = 1;
pub const USB_OP_OPEN: u16 = 2;
pub const USB_OP_CLOSE: u16 = 3;
pub const USB_OP_CONTROL: u16 = 4;
pub const USB_OP_BULK_IO: u16 = 5;
pub const UBLK_OP_INFO: u16 = 1;
pub const UBLK_OP_READ: u16 = 2;
pub const UBLK_OP_WRITE: u16 = 3;

// Host portal RPC opcodes.
pub const PORTAL_OP_NOTIFY: u16 = 1;
pub const PORTAL_OP_SECRET_PUT: u16 = 2;
pub const PORTAL_OP_SECRET_GET: u16 = 3;
pub const PORTAL_OP_SECRET_DEL: u16 = 4;
pub const PORTAL_OP_OPEN_URL: u16 = 5;
pub const PORTAL_OP_PRINT_PDF: u16 = 6;
pub const PORTAL_OP_SCREENCAST_START: u16 = 7;
pub const PORTAL_OP_SCREENCAST_STOP: u16 = 8;
pub const PORTAL_OP_OPEN_FILE: u16 = 9;
pub const PORTAL_OP_SAVE_FILE: u16 = 10;
pub const PORTAL_OP_MAX: u16 = PORTAL_OP_SAVE_FILE;

// Interactive PTY sudo elevation broker constants (`elevate.sock`).
pub const ELEVATE_MAX_PAYLOAD: u32 = 64 * 1024;
pub const ELEVATE_MAX_ARGS: usize = 256;
pub const ELEVATE_MAX_ENVS: usize = 256;
pub const ELEVATE_FLAG_PRESERVE_ENV: u16 = 1 << 0;
pub const ELEVATE_FLAG_NON_INTERACTIVE: u16 = 1 << 1;
pub const ELEVATE_STATUS_OK: u16 = 0;
pub const ELEVATE_STATUS_DENIED: u16 = 1;
pub const ELEVATE_STATUS_DISABLED: u16 = 2;
pub const ELEVATE_STATUS_INVALID: u16 = 3;
pub const ELEVATE_STATUS_SPAWN_ERR: u16 = 4;

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct MsgHdr {
    pub magic: u32,
    pub version: u16,
    pub msg_type: u16,
    pub payload_len: u32,
    pub flags: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct CtrlWindowCreate {
    pub window_token: u64,
    pub width: u32,
    pub height: u32,
    pub flags: u32,
    pub reserved: u32,
    pub title: [u8; 128],
}

impl Default for CtrlWindowCreate {
    fn default() -> Self {
        Self {
            window_token: 0,
            width: 0,
            height: 0,
            flags: 0,
            reserved: 0,
            title: [0u8; 128],
        }
    }
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct CtrlWindowResize {
    pub window_token: u64,
    pub width: u32,
    pub height: u32,
    pub scale_fixed16: u32,
    pub reserved: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct CtrlWindowId {
    pub window_token: u64,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct CtrlDisplayMetrics {
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
    pub scale_fixed16: u32,
    pub refresh_mhz: u32,
    pub display_id: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct CtrlClipboardHdr {
    pub mime_len: u32,
    pub data_len: u32,
    pub serial: u32,
    pub flags: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct CtrlImeCommitHdr {
    pub text_len: u32,
    pub cursor_pos: i32,
    pub flags: u32,
    pub reserved: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct CtrlImeDeleteSurrounding {
    pub before_length: u32,
    pub after_length: u32,
    pub flags: u32,
    pub reserved: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct CtrlCursorShape {
    pub window_token: u64,
    pub shape: u32,
    pub reserved: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct CtrlPointerLock {
    pub window_token: u64,
    pub mode: u32,
    pub reserved: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct CtrlWindowIconHdr {
    pub window_token: u64,
    pub width: u16,
    pub height: u16,
    pub name_len: u16,
    pub flags: u16,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct CtrlDndDropHdr {
    pub window_token: u64,
    pub x: i32,
    pub y: i32,
    pub mime_len: u32,
    pub data_len: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct InputMsg {
    pub magic: u32,
    pub version: u16,
    pub input_type: u16,
    pub time_ms: u32,
    pub code: u32,
    pub value_x: i32,
    pub value_y: i32,
    pub flags: u32,
    pub aux0: u32,
    pub aux1: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Cr3dBatchHdr {
    pub magic: u32,
    pub version: u16,
    pub cmd_count: u16,
    pub flags: u32,
    pub reserved: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Cr3dCmdHdr {
    pub opcode: u16,
    pub flags: u16,
    pub payload_len: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Cr3dClearCmd {
    pub res_id: u32,
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Cr3dBlitCmd {
    pub src_res_id: u32,
    pub dst_res_id: u32,
    pub src_x: u32,
    pub src_y: u32,
    pub src_w: u32,
    pub src_h: u32,
    pub dst_x: u32,
    pub dst_y: u32,
    pub dst_w: u32,
    pub dst_h: u32,
    pub filter: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Cr3dCreateShaderCmd {
    pub shader_id: u32,
    pub stage: u32,
    pub code_len: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Cr3dDestroyShaderCmd {
    pub shader_id: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Cr3dDrawCmd {
    pub target_res_id: u32,
    pub vert_shader_id: u32,
    pub frag_shader_id: u32,
    pub vbo_res_id: u32,
    pub vbo_offset: u32,
    pub vertex_stride: u32,
    pub vertex_count: u32,
    pub topology: u32,
    pub flags: u32,
    pub clear_rgba: [f32; 4],
    pub push_constants: [f32; 16],
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Cr3dDispatchCmd {
    pub comp_shader_id: u32,
    pub ssbo0_res_id: u32,
    pub ssbo1_res_id: u32,
    pub group_x: u32,
    pub group_y: u32,
    pub group_z: u32,
    pub push_constants: [u32; 4],
}

const _: () = {
    assert!(core::mem::size_of::<Cr3dBatchHdr>() == 16);
    assert!(core::mem::size_of::<Cr3dCmdHdr>() == 8);
    assert!(core::mem::size_of::<Cr3dClearCmd>() == 36);
    assert!(core::mem::size_of::<Cr3dBlitCmd>() == 44);
    assert!(core::mem::size_of::<Cr3dCreateShaderCmd>() == 12);
    assert!(core::mem::size_of::<Cr3dDestroyShaderCmd>() == 4);
    assert!(core::mem::size_of::<Cr3dDrawCmd>() == 116);
    assert!(core::mem::size_of::<Cr3dDispatchCmd>() == 40);
};

/// Validates a serialized `CR3D` command batch without allocating.
/// Returns the number of validated commands on success.
pub fn validate_cr3d_batch(buf: &[u8]) -> Result<usize, i32> {
    let hdr_sz = core::mem::size_of::<Cr3dBatchHdr>();
    let cmd_hdr_sz = core::mem::size_of::<Cr3dCmdHdr>();
    if buf.len() < hdr_sz {
        return Err(-libc::EINVAL);
    }
    let hdr = from_bytes_copy::<Cr3dBatchHdr>(&buf[..hdr_sz]).ok_or(-libc::EINVAL)?;
    if hdr.magic != MAGIC_CR3D || hdr.version != CR3D_VERSION || hdr.cmd_count > CR3D_MAX_CMDS {
        return Err(-libc::EINVAL);
    }
    let mut off = hdr_sz;
    for _ in 0..hdr.cmd_count {
        let cmd_end = off.checked_add(cmd_hdr_sz).ok_or(-libc::EINVAL)?;
        if cmd_end > buf.len() {
            return Err(-libc::EINVAL);
        }
        let ch = from_bytes_copy::<Cr3dCmdHdr>(&buf[off..cmd_end]).ok_or(-libc::EINVAL)?;
        off = cmd_end;
        let payload_len = ch.payload_len as usize;
        let payload_end = off.checked_add(payload_len).ok_or(-libc::EINVAL)?;
        if payload_end > buf.len() {
            return Err(-libc::EINVAL);
        }
        let payload = &buf[off..payload_end];
        validate_cr3d_cmd(ch.opcode, payload)?;
        off = payload_end;
    }
    if off != buf.len() {
        return Err(-libc::EINVAL);
    }
    Ok(hdr.cmd_count as usize)
}

fn validate_cr3d_cmd(opcode: u16, payload: &[u8]) -> Result<(), i32> {
    match opcode {
        CR3D_OP_CLEAR => {
            if payload.len() != core::mem::size_of::<Cr3dClearCmd>() {
                return Err(-libc::EINVAL);
            }
            let cmd = from_bytes_copy::<Cr3dClearCmd>(payload).ok_or(-libc::EINVAL)?;
            if cmd.res_id == 0 {
                return Err(-libc::EINVAL);
            }
        }
        CR3D_OP_BLIT => {
            if payload.len() != core::mem::size_of::<Cr3dBlitCmd>() {
                return Err(-libc::EINVAL);
            }
            let cmd = from_bytes_copy::<Cr3dBlitCmd>(payload).ok_or(-libc::EINVAL)?;
            if cmd.src_res_id == 0
                || cmd.dst_res_id == 0
                || (cmd.filter != CR3D_FILTER_NEAREST && cmd.filter != CR3D_FILTER_LINEAR)
            {
                return Err(-libc::EINVAL);
            }
        }
        CR3D_OP_CREATE_SHADER => {
            let hdr_sz = core::mem::size_of::<Cr3dCreateShaderCmd>();
            if payload.len() < hdr_sz {
                return Err(-libc::EINVAL);
            }
            let cmd =
                from_bytes_copy::<Cr3dCreateShaderCmd>(&payload[..hdr_sz]).ok_or(-libc::EINVAL)?;
            let code_len = cmd.code_len as usize;
            let code = &payload[hdr_sz..];
            let valid_stage = matches!(
                cmd.stage,
                CR3D_STAGE_VERTEX | CR3D_STAGE_FRAGMENT | CR3D_STAGE_COMPUTE
            );
            if cmd.shader_id == 0
                || !valid_stage
                || code_len != code.len()
                || code_len < 20
                || code_len > CR3D_MAX_SHADER_BYTES as usize
                || !code_len.is_multiple_of(4)
            {
                return Err(-libc::EINVAL);
            }
            let magic = u32::from_le_bytes([code[0], code[1], code[2], code[3]]);
            if magic != SPIRV_MAGIC {
                return Err(-libc::EINVAL);
            }
        }
        CR3D_OP_DESTROY_SHADER => {
            if payload.len() != core::mem::size_of::<Cr3dDestroyShaderCmd>() {
                return Err(-libc::EINVAL);
            }
            let cmd = from_bytes_copy::<Cr3dDestroyShaderCmd>(payload).ok_or(-libc::EINVAL)?;
            if cmd.shader_id == 0 {
                return Err(-libc::EINVAL);
            }
        }
        CR3D_OP_DRAW => {
            if payload.len() != core::mem::size_of::<Cr3dDrawCmd>() {
                return Err(-libc::EINVAL);
            }
            let cmd = from_bytes_copy::<Cr3dDrawCmd>(payload).ok_or(-libc::EINVAL)?;
            if cmd.target_res_id == 0
                || cmd.vert_shader_id == 0
                || cmd.frag_shader_id == 0
                || cmd.vertex_count == 0
                || cmd.vertex_count > CR3D_MAX_VERTICES
                || (cmd.topology != CR3D_TOPO_TRIANGLE_LIST
                    && cmd.topology != CR3D_TOPO_TRIANGLE_STRIP)
            {
                return Err(-libc::EINVAL);
            }
        }
        CR3D_OP_DISPATCH_COMPUTE => {
            if payload.len() != core::mem::size_of::<Cr3dDispatchCmd>() {
                return Err(-libc::EINVAL);
            }
            let cmd = from_bytes_copy::<Cr3dDispatchCmd>(payload).ok_or(-libc::EINVAL)?;
            if cmd.comp_shader_id == 0
                || cmd.ssbo0_res_id == 0
                || cmd.group_x == 0
                || cmd.group_y == 0
                || cmd.group_z == 0
                || cmd.group_x > CR3D_MAX_DISPATCH_DIM
                || cmd.group_y > CR3D_MAX_DISPATCH_DIM
                || cmd.group_z > CR3D_MAX_DISPATCH_DIM
            {
                return Err(-libc::EINVAL);
            }
        }
        _ => return Err(-libc::EINVAL),
    }
    Ok(())
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct PresentHello {
    pub magic: u32,
    pub version: u16,
    pub flags: u16,
    pub window_token: u64,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct PresentMeta {
    pub magic: u32,
    pub width: u32,
    pub height: u32,
    pub stride_bytes: u32,
    pub size: u32,
    pub format: u32,
    pub count: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct PresentFrame {
    pub magic: u8,
    pub slot: u8,
    pub flags: u16,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct PresentRelease {
    pub magic: u8,
    pub slot: u8,
    pub flags: u16,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct PresentTrailer {
    pub magic: u32,
    pub lock_state: u32,
    pub compositor_seq: u32,
    pub host_seq: u32,
    pub content_width: u32,
    pub content_height: u32,
    pub caption_top: u32,
    pub caption_height: u32,
    pub frame_flags: u32,
    pub reserved: [u32; 7],
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct PresentDamage {
    pub magic: u32,
    pub seq: u32,
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub reserved: [u32; 2],
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct PresentGpuRef {
    pub magic: u32,
    pub flags: u32,
    pub ahb_token: u64,
    pub width: u32,
    pub height: u32,
    pub format: u32,
    pub stride: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct CameraReq {
    pub magic: u32,
    pub version: u16,
    pub flags: u16,
    pub width: u32,
    pub height: u32,
    pub format: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct GpuReq {
    pub magic: u32,
    pub version: u16,
    pub opcode: u16,
    pub flags: u32,
    pub payload_len: u32,
    pub ctx_id: u64,
    pub res_id: u64,
    pub arg0: u64,
    pub arg1: u64,
    pub arg2: u64,
    pub fence_id: u64,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct GpuResp {
    pub magic: u32,
    pub version: u16,
    pub status: u16,
    pub flags: u32,
    pub payload_len: u32,
    pub value0: u64,
    pub value1: u64,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct BindMountReq {
    pub magic: u32,
    pub version: u16,
    pub op: u16,
    pub flags: u32,
    pub host_len: u32,
    pub guest_len: u32,
    pub reserved: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct UsbReq {
    pub magic: u32,
    pub version: u16,
    pub op: u16,
    pub dev_id: u32,
    pub payload_len: u32,
    pub arg0: u64,
    pub arg1: u64,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct UsbResp {
    pub magic: u32,
    pub version: u16,
    pub status: u16,
    pub payload_len: u32,
    pub reserved: u32,
    pub value0: u64,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct UsbBlkReq {
    pub magic: u32,
    pub version: u16,
    pub op: u16,
    pub dev_id: u32,
    pub len: u32,
    pub sector: u64,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct PortalHdr {
    pub magic: u32,
    pub version: u16,
    pub op: u16,
    pub payload_len: u32,
    pub flags: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct ElevateReqHdr {
    pub magic: u32,
    pub version: u16,
    pub flags: u16,
    pub payload_len: u32,
    pub reserved: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct ElevateResp {
    pub magic: u32,
    pub version: u16,
    pub status: u16,
    pub exit_code: i32,
    pub msg_len: u32,
}

const _: () = assert!(size_of::<MsgHdr>() == 16);
const _: () = assert!(size_of::<CtrlWindowCreate>() == 152);
const _: () = assert!(size_of::<CtrlWindowResize>() == 24);
const _: () = assert!(size_of::<CtrlWindowId>() == 8);
const _: () = assert!(size_of::<CtrlDisplayMetrics>() == 24);
const _: () = assert!(size_of::<CtrlClipboardHdr>() == 16);
const _: () = assert!(size_of::<CtrlImeCommitHdr>() == 16);
const _: () = assert!(size_of::<CtrlImeDeleteSurrounding>() == 16);
const _: () = assert!(size_of::<CtrlCursorShape>() == 16);
const _: () = assert!(size_of::<CtrlWindowIconHdr>() == 16);
const _: () = assert!(size_of::<CtrlDndDropHdr>() == 24);
const _: () = assert!(size_of::<InputMsg>() == 36);
const _: () = assert!(size_of::<PresentHello>() == 16);
const _: () = assert!(size_of::<PresentMeta>() == 28);
const _: () = assert!(size_of::<PresentFrame>() == 4);
const _: () = assert!(size_of::<PresentRelease>() == 4);
const _: () = assert!(size_of::<PresentTrailer>() == 64);
const _: () = assert!(size_of::<PresentDamage>() == 32);
const _: () = assert!(size_of::<PresentGpuRef>() == 32);
const _: () = assert!(
    size_of::<PresentGpuRef>() + size_of::<PresentDamage>() <= PRESENT_TRAILER_BYTES as usize
);
const _: () = assert!(size_of::<CameraReq>() == 20);
const _: () = assert!(size_of::<GpuReq>() == 64);
const _: () = assert!(size_of::<GpuResp>() == 32);
const _: () = assert!(size_of::<BindMountReq>() == 24);
const _: () = assert!(size_of::<UsbReq>() == 32);
const _: () = assert!(size_of::<UsbResp>() == 24);
const _: () = assert!(size_of::<UsbBlkReq>() == 24);
const _: () = assert!(size_of::<PortalHdr>() == 16);
const _: () = assert!(size_of::<ElevateReqHdr>() == 16);
const _: () = assert!(size_of::<ElevateResp>() == 16);

fn write_lp_str(out: &mut Vec<u8>, s: &str) -> Result<(), i32> {
    if s.contains('\0') {
        return Err(-libc::EINVAL);
    }
    let bytes = s.as_bytes();
    let len = u32::try_from(bytes.len()).map_err(|_| -libc::EMSGSIZE)?;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(bytes);
    Ok(())
}

fn read_lp_str(buf: &[u8], pos: &mut usize) -> Result<String, i32> {
    let end_len = pos.checked_add(4).ok_or(-libc::EINVAL)?;
    if end_len > buf.len() {
        return Err(-libc::EINVAL);
    }
    let len = u32::from_le_bytes([buf[*pos], buf[*pos + 1], buf[*pos + 2], buf[*pos + 3]]) as usize;
    *pos = end_len;
    let end_str = pos.checked_add(len).ok_or(-libc::EINVAL)?;
    if end_str > buf.len() {
        return Err(-libc::EINVAL);
    }
    let slice = &buf[*pos..end_str];
    *pos = end_str;
    if slice.contains(&0) {
        return Err(-libc::EINVAL);
    }
    std::str::from_utf8(slice)
        .map(str::to_owned)
        .map_err(|_| -libc::EINVAL)
}

pub fn encode_elevate_payload(cwd: &str, argv: &[String], env: &[String]) -> Result<Vec<u8>, i32> {
    if argv.is_empty() || argv.len() > ELEVATE_MAX_ARGS || env.len() > ELEVATE_MAX_ENVS {
        return Err(-libc::EINVAL);
    }
    let mut out = Vec::with_capacity(256);
    write_lp_str(&mut out, cwd)?;
    out.extend_from_slice(&(argv.len() as u32).to_le_bytes());
    for a in argv {
        write_lp_str(&mut out, a)?;
    }
    out.extend_from_slice(&(env.len() as u32).to_le_bytes());
    for e in env {
        write_lp_str(&mut out, e)?;
    }
    if out.len() > ELEVATE_MAX_PAYLOAD as usize {
        return Err(-libc::EMSGSIZE);
    }
    Ok(out)
}

pub fn decode_elevate_payload(bytes: &[u8]) -> Result<(String, Vec<String>, Vec<String>), i32> {
    if bytes.len() > ELEVATE_MAX_PAYLOAD as usize {
        return Err(-libc::EMSGSIZE);
    }
    let mut pos = 0usize;
    let cwd = read_lp_str(bytes, &mut pos)?;
    let argc_end = pos.checked_add(4).ok_or(-libc::EINVAL)?;
    if argc_end > bytes.len() {
        return Err(-libc::EINVAL);
    }
    let argc =
        u32::from_le_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]]) as usize;
    pos = argc_end;
    if argc == 0 || argc > ELEVATE_MAX_ARGS {
        return Err(-libc::EINVAL);
    }
    let mut argv = Vec::with_capacity(argc);
    for _ in 0..argc {
        argv.push(read_lp_str(bytes, &mut pos)?);
    }
    let envc_end = pos.checked_add(4).ok_or(-libc::EINVAL)?;
    if envc_end > bytes.len() {
        return Err(-libc::EINVAL);
    }
    let envc =
        u32::from_le_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]]) as usize;
    pos = envc_end;
    if envc > ELEVATE_MAX_ENVS {
        return Err(-libc::EINVAL);
    }
    let mut env = Vec::with_capacity(envc);
    for _ in 0..envc {
        env.push(read_lp_str(bytes, &mut pos)?);
    }
    if pos != bytes.len() {
        return Err(-libc::EINVAL);
    }
    Ok((cwd, argv, env))
}

pub fn as_bytes<T: Copy>(val: &T) -> &[u8] {
    unsafe { core::slice::from_raw_parts((val as *const T).cast::<u8>(), size_of::<T>()) }
}

pub fn from_bytes_copy<T: Copy>(bytes: &[u8]) -> Option<T> {
    if bytes.len() < size_of::<T>() {
        return None;
    }
    let mut out = core::mem::MaybeUninit::<T>::uninit();
    unsafe {
        ptr::copy_nonoverlapping(
            bytes.as_ptr(),
            out.as_mut_ptr().cast::<u8>(),
            size_of::<T>(),
        );
        Some(out.assume_init())
    }
}

pub fn validate_hdr(h: &MsgHdr, expected_magic: u32, max_payload: u32) -> Result<(), i32> {
    if h.magic != expected_magic {
        return Err(-libc::EPROTO);
    }
    if h.version != PROTO_VERSION {
        return Err(-libc::EPROTONOSUPPORT);
    }
    if h.payload_len > max_payload {
        return Err(-libc::EMSGSIZE);
    }
    Ok(())
}

pub fn validate_present_meta(m: &PresentMeta, fd_count: u32) -> Result<(), i32> {
    if m.magic != MAGIC_META {
        return Err(-libc::EPROTO);
    }
    if m.width == 0 || m.height == 0 || m.stride_bytes == 0 {
        return Err(-libc::EINVAL);
    }
    if m.width > 16_384 || m.height > 16_384 {
        return Err(-libc::EINVAL);
    }
    if (m.format & 0xFF) != PRESENT_FMT_RGBA8888 {
        return Err(-libc::EINVAL);
    }
    let min_stride = u64::from(m.width) * 4;
    if u64::from(m.stride_bytes) < min_stride {
        return Err(-libc::EINVAL);
    }
    if (m.format & PRESENT_FMT_SWAPCHAIN) != 0 {
        if m.count != PRESENT_SWAPCHAIN_SLOTS || fd_count != m.count {
            return Err(-libc::EINVAL);
        }
        if (m.format & (PRESENT_FMT_SLOT_DAMAGE | PRESENT_FMT_AHB_ZERO_COPY)) != 0 {
            let img_bytes = u64::from(m.stride_bytes) * u64::from(m.height);
            let tr_off = (img_bytes + 63) & !63u64;
            if u64::from(m.size) < tr_off + PRESENT_TRAILER_BYTES {
                return Err(-libc::EINVAL);
            }
        }
    } else {
        if m.count != 1 || fd_count != 1 {
            return Err(-libc::EINVAL);
        }
        let img_bytes = u64::from(m.stride_bytes) * u64::from(m.height);
        let tr_off = (img_bytes + 63) & !63u64;
        if u64::from(m.size) < tr_off + PRESENT_TRAILER_BYTES {
            return Err(-libc::EINVAL);
        }
    }
    Ok(())
}

pub fn validate_camera_req(r: &CameraReq) -> Result<(), i32> {
    if r.magic != MAGIC_CAM {
        return Err(-libc::EPROTO);
    }
    if r.version != PROTO_VERSION {
        return Err(-libc::EPROTONOSUPPORT);
    }
    if r.width < CAMERA_MIN_WIDTH || r.width > CAMERA_MAX_WIDTH {
        return Err(-libc::EINVAL);
    }
    if r.height < CAMERA_MIN_HEIGHT || r.height > CAMERA_MAX_HEIGHT {
        return Err(-libc::EINVAL);
    }
    if (r.width & 1) != 0 || (r.height & 1) != 0 {
        return Err(-libc::EINVAL);
    }
    if r.format != CAMERA_FMT_YUYV && r.format != CAMERA_FMT_NV12 && r.format != CAMERA_FMT_I420 {
        return Err(-libc::EINVAL);
    }
    Ok(())
}

pub fn trailer_offset(stride_bytes: u32, height: u32) -> usize {
    let img = u64::from(stride_bytes) * u64::from(height);
    ((img + 63) & !63u64) as usize
}

pub fn check_peercred(sock_fd: RawFd, expected_uid: u32) -> Result<(), i32> {
    let mut cred: libc::ucred = unsafe { zeroed() };
    let mut len = size_of::<libc::ucred>() as libc::socklen_t;
    let rc = unsafe {
        libc::getsockopt(
            sock_fd,
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&mut cred as *mut libc::ucred).cast(),
            &mut len,
        )
    };
    if rc != 0 {
        return Err(-last_errno());
    }
    if len as usize != size_of::<libc::ucred>() || cred.uid != expected_uid {
        return Err(-libc::EACCES);
    }
    Ok(())
}

/// Sends `data` with optional `SCM_RIGHTS` file descriptors on a Unix socket.
pub fn send_with_fds(sock_fd: RawFd, data: &[u8], fds: &[RawFd]) -> Result<usize, i32> {
    let mut iov = libc::iovec {
        iov_base: data.as_ptr().cast_mut().cast(),
        iov_len: data.len(),
    };
    let mut msg: libc::msghdr = unsafe { zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;

    // Supports up to 8 passed FDs safely in stack storage.
    if fds.len() > 8 {
        return Err(-libc::EINVAL);
    }
    let fds_bytes = core::mem::size_of_val(fds);
    let cmsg_space = unsafe { libc::CMSG_SPACE(fds_bytes as u32) as usize };
    let mut cmsg_buf = [0u64; 16]; // 128 B, 8-byte aligned
    if !fds.is_empty() {
        let buf_bytes = cmsg_buf.len() * size_of::<u64>();
        if cmsg_space > buf_bytes {
            return Err(-libc::EINVAL);
        }
        msg.msg_control = cmsg_buf.as_mut_ptr().cast();
        msg.msg_controllen = cmsg_space as _;
        unsafe {
            let cmsg = libc::CMSG_FIRSTHDR(&msg);
            (*cmsg).cmsg_level = libc::SOL_SOCKET;
            (*cmsg).cmsg_type = libc::SCM_RIGHTS;
            (*cmsg).cmsg_len = libc::CMSG_LEN(fds_bytes as u32) as _;
            ptr::copy_nonoverlapping(fds.as_ptr().cast::<u8>(), libc::CMSG_DATA(cmsg), fds_bytes);
        }
    }

    let n = loop {
        let r = unsafe { libc::sendmsg(sock_fd, &msg, libc::MSG_NOSIGNAL) };
        if r < 0 && last_errno() == libc::EINTR {
            continue;
        }
        break r;
    };
    if n < 0 {
        Err(-last_errno())
    } else {
        Ok(n as usize)
    }
}

/// Receives into `buf` and extracts up to `out_fds.len()` `SCM_RIGHTS` FDs.
/// Returns `(bytes_read, fd_count)`.
pub fn recv_with_fds(
    sock_fd: RawFd,
    buf: &mut [u8],
    out_fds: &mut [RawFd],
) -> Result<(usize, usize), i32> {
    recv_with_fds_flags(sock_fd, buf, out_fds, libc::MSG_CMSG_CLOEXEC)
}

/// Non-blocking variant of [`recv_with_fds`]; returns `Err(-EAGAIN)`/`Err(-EWOULDBLOCK)` when empty.
pub fn recv_with_fds_nonblock(
    sock_fd: RawFd,
    buf: &mut [u8],
    out_fds: &mut [RawFd],
) -> Result<(usize, usize), i32> {
    recv_with_fds_flags(
        sock_fd,
        buf,
        out_fds,
        libc::MSG_CMSG_CLOEXEC | libc::MSG_DONTWAIT,
    )
}

fn recv_with_fds_flags(
    sock_fd: RawFd,
    buf: &mut [u8],
    out_fds: &mut [RawFd],
    flags: libc::c_int,
) -> Result<(usize, usize), i32> {
    let mut iov = libc::iovec {
        iov_base: buf.as_mut_ptr().cast(),
        iov_len: buf.len(),
    };
    let mut cmsg_buf = [0u64; 16];
    let mut msg: libc::msghdr = unsafe { zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = cmsg_buf.as_mut_ptr().cast();
    msg.msg_controllen = (cmsg_buf.len() * size_of::<u64>()) as _;

    let n = loop {
        let r = unsafe { libc::recvmsg(sock_fd, &mut msg, flags) };
        if r < 0 && last_errno() == libc::EINTR {
            continue;
        }
        break r;
    };
    if n < 0 {
        return Err(-last_errno());
    }

    let mut fd_count = 0usize;
    unsafe {
        let mut cmsg = libc::CMSG_FIRSTHDR(&msg);
        while !cmsg.is_null() {
            if (*cmsg).cmsg_level == libc::SOL_SOCKET && (*cmsg).cmsg_type == libc::SCM_RIGHTS {
                let hdr_len = libc::CMSG_LEN(0) as usize;
                let total_len = (*cmsg).cmsg_len as usize;
                if total_len >= hdr_len {
                    let payload = total_len - hdr_len;
                    let n_fds = payload / size_of::<RawFd>();
                    let data_ptr = libc::CMSG_DATA(cmsg);
                    for i in 0..n_fds {
                        let mut fd: RawFd = -1;
                        ptr::copy_nonoverlapping(
                            data_ptr.add(i * size_of::<RawFd>()),
                            (&mut fd as *mut RawFd).cast::<u8>(),
                            size_of::<RawFd>(),
                        );
                        if fd_count < out_fds.len() {
                            out_fds[fd_count] = fd;
                            fd_count += 1;
                        } else if fd >= 0 {
                            libc::close(fd);
                        }
                    }
                }
            }
            cmsg = libc::CMSG_NXTHDR(&msg, cmsg);
        }
    }
    Ok((n as usize, fd_count))
}

#[inline]
fn monotonic_ns() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    unsafe {
        libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts);
    }
    (ts.tv_sec as u64)
        .saturating_mul(1_000_000_000)
        .saturating_add(ts.tv_nsec as u64)
}

#[inline]
fn lock_backoff(iter: u32) {
    if iter < PRESENT_LOCK_SPIN_ITERS {
        core::hint::spin_loop();
    } else if iter < PRESENT_LOCK_SPIN_ITERS + PRESENT_LOCK_YIELD_ITERS {
        unsafe {
            libc::sched_yield();
        }
    } else {
        let ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: PRESENT_LOCK_SLEEP_NS,
        };
        unsafe {
            libc::nanosleep(&ts, ptr::null_mut());
        }
    }
}

/// Acquires writer lock on a shared-memory `PresentTrailer`.
/// Returns `Ok(false)` if acquired cleanly, `Ok(true)` if force-taken after deadline.
///
/// # Safety
/// `trailer` must point to a valid, properly aligned `PresentTrailer`.
pub unsafe fn trailer_write_lock(trailer: *mut PresentTrailer) -> bool {
    let state = AtomicU32::from_ptr(ptr::addr_of_mut!((*trailer).lock_state));
    let start = monotonic_ns();
    let mut iter = 0u32;
    loop {
        if state
            .compare_exchange(0, PRESENT_WRITER_BIT, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
        {
            return false;
        }
        if monotonic_ns().wrapping_sub(start) >= PRESENT_LOCK_TIMEOUT_NS {
            state.store(PRESENT_WRITER_BIT, Ordering::Release);
            return true;
        }
        lock_backoff(iter);
        iter = iter.saturating_add(1);
    }
}

/// Releases writer lock on a shared-memory `PresentTrailer`.
///
/// # Safety
/// `trailer` must point to a valid, properly aligned `PresentTrailer`.
pub unsafe fn trailer_write_unlock(trailer: *mut PresentTrailer) {
    let state = AtomicU32::from_ptr(ptr::addr_of_mut!((*trailer).lock_state));
    state.fetch_and(!PRESENT_WRITER_BIT, Ordering::Release);
}

/// Acquires reader lock on a shared-memory `PresentTrailer`.
/// Returns `false` if acquired cleanly, `true` if force-taken after deadline.
///
/// # Safety
/// `trailer` must point to a valid, properly aligned `PresentTrailer`.
pub unsafe fn trailer_read_lock(trailer: *mut PresentTrailer) -> bool {
    let state = AtomicU32::from_ptr(ptr::addr_of_mut!((*trailer).lock_state));
    let start = monotonic_ns();
    let mut iter = 0u32;
    loop {
        let cur = state.load(Ordering::Relaxed);
        if (cur & PRESENT_WRITER_BIT) == 0 && cur < (PRESENT_WRITER_BIT - 1) {
            if state
                .compare_exchange(cur, cur + 1, Ordering::Acquire, Ordering::Relaxed)
                .is_ok()
            {
                return false;
            }
            continue;
        }
        if monotonic_ns().wrapping_sub(start) >= PRESENT_LOCK_TIMEOUT_NS {
            state.store(1, Ordering::Release);
            return true;
        }
        lock_backoff(iter);
        iter = iter.saturating_add(1);
    }
}

/// Releases reader lock on a shared-memory `PresentTrailer`.
///
/// # Safety
/// `trailer` must point to a valid, properly aligned `PresentTrailer`.
pub unsafe fn trailer_read_unlock(trailer: *mut PresentTrailer) {
    let state = AtomicU32::from_ptr(ptr::addr_of_mut!((*trailer).lock_state));
    let mut cur = state.load(Ordering::Relaxed);
    while (cur & !PRESENT_WRITER_BIT) > 0 {
        match state.compare_exchange(cur, cur - 1, Ordering::Release, Ordering::Relaxed) {
            Ok(_) => return,
            Err(next) => cur = next,
        }
    }
}

#[inline]
fn last_errno() -> i32 {
    std::io::Error::last_os_error()
        .raw_os_error()
        .unwrap_or(libc::EIO)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;

    #[test]
    fn header_validation() {
        let ok = MsgHdr {
            magic: MAGIC_CTRL,
            version: PROTO_VERSION,
            msg_type: CTRL_WINDOW_CREATE,
            payload_len: size_of::<CtrlWindowCreate>() as u32,
            flags: 0,
        };
        assert_eq!(validate_hdr(&ok, MAGIC_CTRL, CTRL_MAX_EXEC_BYTES), Ok(()));
        assert_eq!(
            validate_hdr(&ok, MAGIC_GPU, CTRL_MAX_EXEC_BYTES),
            Err(-libc::EPROTO)
        );

        let mut bad_ver = ok;
        bad_ver.version = 99;
        assert_eq!(
            validate_hdr(&bad_ver, MAGIC_CTRL, CTRL_MAX_EXEC_BYTES),
            Err(-libc::EPROTONOSUPPORT)
        );

        let mut too_big = ok;
        too_big.payload_len = CTRL_MAX_EXEC_BYTES + 1;
        assert_eq!(
            validate_hdr(&too_big, MAGIC_CTRL, CTRL_MAX_EXEC_BYTES),
            Err(-libc::EMSGSIZE)
        );
    }

    #[test]
    fn present_meta_and_camera_validation() {
        let meta = PresentMeta {
            magic: MAGIC_META,
            width: 320,
            height: 240,
            stride_bytes: 320 * 4,
            size: (trailer_offset(320 * 4, 240) as u32) + PRESENT_TRAILER_BYTES as u32,
            format: PRESENT_FMT_RGBA8888,
            count: 1,
        };
        assert_eq!(validate_present_meta(&meta, 1), Ok(()));
        assert_eq!(validate_present_meta(&meta, 2), Err(-libc::EINVAL));

        let mut swap = meta;
        swap.format = PRESENT_FMT_RGBA8888 | PRESENT_FMT_SWAPCHAIN;
        swap.count = PRESENT_SWAPCHAIN_SLOTS;
        assert_eq!(
            validate_present_meta(&swap, PRESENT_SWAPCHAIN_SLOTS),
            Ok(())
        );
        assert_eq!(validate_present_meta(&swap, 1), Err(-libc::EINVAL));

        let cam = CameraReq {
            magic: MAGIC_CAM,
            version: PROTO_VERSION,
            flags: 0,
            width: CAMERA_DEFAULT_WIDTH,
            height: CAMERA_DEFAULT_HEIGHT,
            format: CAMERA_FMT_YUYV,
        };
        assert_eq!(validate_camera_req(&cam), Ok(()));
        let mut odd_cam = cam;
        odd_cam.width = 641;
        assert_eq!(validate_camera_req(&odd_cam), Err(-libc::EINVAL));
    }

    #[test]
    fn peercred_and_scm_rights_roundtrip() {
        let mut sv = [-1 as RawFd; 2];
        assert_eq!(
            unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_STREAM, 0, sv.as_mut_ptr()) },
            0
        );
        let uid = unsafe { libc::getuid() };
        assert_eq!(check_peercred(sv[0], uid), Ok(()));
        assert_eq!(
            check_peercred(sv[0], uid.wrapping_add(1)),
            Err(-libc::EACCES)
        );

        let mut pipe_fds = [-1 as RawFd; 2];
        assert_eq!(unsafe { libc::pipe(pipe_fds.as_mut_ptr()) }, 0);
        let hello = PresentHello {
            magic: MAGIC_META,
            version: PROTO_VERSION,
            flags: 0,
            window_token: 42,
        };
        let sent = send_with_fds(sv[0], as_bytes(&hello), &[pipe_fds[0]]).unwrap();
        assert_eq!(sent, size_of::<PresentHello>());

        let mut buf = [0u8; size_of::<PresentHello>()];
        let mut recvd_fds = [-1 as RawFd; 2];
        let (n, fd_count) = recv_with_fds(sv[1], &mut buf, &mut recvd_fds).unwrap();
        assert_eq!(n, size_of::<PresentHello>());
        assert_eq!(fd_count, 1);
        assert_eq!(from_bytes_copy::<PresentHello>(&buf), Some(hello));

        unsafe {
            libc::close(recvd_fds[0]);
            libc::close(pipe_fds[0]);
            libc::close(pipe_fds[1]);
            libc::close(sv[0]);
            libc::close(sv[1]);
        }
    }

    #[test]
    fn trailer_rwlock_stress() {
        struct SyncTrailer(std::cell::UnsafeCell<PresentTrailer>);
        unsafe impl Sync for SyncTrailer {}
        unsafe impl Send for SyncTrailer {}

        let shared = Arc::new(SyncTrailer(std::cell::UnsafeCell::new(PresentTrailer {
            magic: MAGIC_TRLR,
            ..Default::default()
        })));

        let mut handles = Vec::new();
        for tid in 0..4u32 {
            let s = Arc::clone(&shared);
            handles.push(thread::spawn(move || {
                let ptr = s.0.get();
                for i in 0..2000u32 {
                    if tid % 2 == 0 {
                        unsafe {
                            assert!(!trailer_write_lock(ptr));
                            (*ptr).compositor_seq = (*ptr).compositor_seq.wrapping_add(1);
                            (*ptr).content_width = i;
                            trailer_write_unlock(ptr);
                        }
                    } else {
                        unsafe {
                            assert!(!trailer_read_lock(ptr));
                            let _ = core::ptr::read_volatile(&(*ptr).compositor_seq);
                            trailer_read_unlock(ptr);
                        }
                    }
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        let final_seq = unsafe { (*shared.0.get()).compositor_seq };
        assert_eq!(final_seq, 4000);
        let final_lock = unsafe { (*shared.0.get()).lock_state };
        assert_eq!(final_lock, 0);
    }

    #[test]
    fn ctrl_extended_structs_roundtrip() {
        let dm = CtrlDisplayMetrics {
            width: 2880,
            height: 1800,
            dpi: 240,
            scale_fixed16: 65536,
            refresh_mhz: 60_000,
            display_id: 0,
        };
        assert_eq!(
            from_bytes_copy::<CtrlDisplayMetrics>(as_bytes(&dm)),
            Some(dm)
        );

        let cb = CtrlClipboardHdr {
            mime_len: 24,
            data_len: 128,
            serial: 7,
            flags: 0,
        };
        assert_eq!(from_bytes_copy::<CtrlClipboardHdr>(as_bytes(&cb)), Some(cb));

        let ime = CtrlImeCommitHdr {
            text_len: 5,
            cursor_pos: 5,
            flags: 0,
            reserved: 0,
        };
        assert_eq!(
            from_bytes_copy::<CtrlImeCommitHdr>(as_bytes(&ime)),
            Some(ime)
        );
        let del = CtrlImeDeleteSurrounding {
            before_length: 3,
            after_length: 1,
            flags: 0,
            reserved: 0,
        };
        assert_eq!(
            from_bytes_copy::<CtrlImeDeleteSurrounding>(as_bytes(&del)),
            Some(del)
        );
        let cur = CtrlCursorShape {
            window_token: 42,
            shape: 9,
            reserved: 0,
        };
        assert_eq!(
            from_bytes_copy::<CtrlCursorShape>(as_bytes(&cur)),
            Some(cur)
        );
        let ico = CtrlWindowIconHdr {
            window_token: 7,
            width: 32,
            height: 32,
            name_len: 0,
            flags: 0,
        };
        assert_eq!(
            from_bytes_copy::<CtrlWindowIconHdr>(as_bytes(&ico)),
            Some(ico)
        );
        let dnd = CtrlDndDropHdr {
            window_token: 99,
            x: 120,
            y: 240,
            mime_len: 13,
            data_len: 28,
        };
        assert_eq!(from_bytes_copy::<CtrlDndDropHdr>(as_bytes(&dnd)), Some(dnd));
    }

    #[test]
    fn bridge_structs_roundtrip() {
        let bm = BindMountReq {
            magic: MAGIC_BIND,
            version: PROTO_VERSION,
            op: BIND_OP_ADD,
            flags: BIND_FLAG_READONLY,
            host_len: 12,
            guest_len: 10,
            reserved: 0,
        };
        assert_eq!(from_bytes_copy::<BindMountReq>(as_bytes(&bm)), Some(bm));

        let usb = UsbReq {
            magic: MAGIC_USB,
            version: PROTO_VERSION,
            op: USB_OP_LIST,
            dev_id: 1,
            payload_len: 0,
            arg0: 2,
            arg1: 3,
        };
        assert_eq!(from_bytes_copy::<UsbReq>(as_bytes(&usb)), Some(usb));

        let ur = UsbResp {
            magic: MAGIC_USB,
            version: PROTO_VERSION,
            status: 0,
            payload_len: 4,
            reserved: 0,
            value0: 99,
        };
        assert_eq!(from_bytes_copy::<UsbResp>(as_bytes(&ur)), Some(ur));

        let ublk = UsbBlkReq {
            magic: MAGIC_UBLK,
            version: PROTO_VERSION,
            op: UBLK_OP_READ,
            dev_id: 2,
            len: 512,
            sector: 10,
        };
        assert_eq!(from_bytes_copy::<UsbBlkReq>(as_bytes(&ublk)), Some(ublk));

        let pt = PortalHdr {
            magic: MAGIC_PORTAL,
            version: PROTO_VERSION,
            op: PORTAL_OP_NOTIFY,
            payload_len: 32,
            flags: 0,
        };
        assert_eq!(from_bytes_copy::<PortalHdr>(as_bytes(&pt)), Some(pt));
    }

    #[test]
    fn validate_hdr_covers_all_magics_and_rejections() {
        let magics = [
            MAGIC_CTRL,
            MAGIC_INPUT,
            MAGIC_META,
            MAGIC_TRLR,
            MAGIC_CAM,
            MAGIC_USB,
            MAGIC_UBLK,
            MAGIC_GPU,
            MAGIC_BIND,
            MAGIC_PORTAL,
        ];
        let max_payload = 1024u32;
        for magic in magics {
            let ok = MsgHdr {
                magic,
                version: PROTO_VERSION,
                msg_type: 1,
                payload_len: max_payload,
                flags: 0,
            };
            assert_eq!(validate_hdr(&ok, magic, max_payload), Ok(()));

            let bad_magic = MsgHdr {
                magic: magic ^ 1,
                ..ok
            };
            assert_eq!(
                validate_hdr(&bad_magic, magic, max_payload),
                Err(-libc::EPROTO)
            );

            let bad_version = MsgHdr {
                version: PROTO_VERSION + 1,
                ..ok
            };
            assert_eq!(
                validate_hdr(&bad_version, magic, max_payload),
                Err(-libc::EPROTONOSUPPORT)
            );

            let overflow = MsgHdr {
                payload_len: max_payload + 1,
                ..ok
            };
            assert_eq!(
                validate_hdr(&overflow, magic, max_payload),
                Err(-libc::EMSGSIZE)
            );
        }
    }

    #[test]
    fn validate_camera_req_bounds_and_formats() {
        for fmt in [CAMERA_FMT_YUYV, CAMERA_FMT_NV12, CAMERA_FMT_I420] {
            for (w, h) in [
                (CAMERA_MIN_WIDTH, CAMERA_MIN_HEIGHT),
                (CAMERA_DEFAULT_WIDTH, CAMERA_DEFAULT_HEIGHT),
                (CAMERA_MAX_WIDTH, CAMERA_MAX_HEIGHT),
            ] {
                let req = CameraReq {
                    magic: MAGIC_CAM,
                    version: PROTO_VERSION,
                    flags: 0,
                    width: w,
                    height: h,
                    format: fmt,
                };
                assert_eq!(validate_camera_req(&req), Ok(()));
            }
        }
        let base = CameraReq {
            magic: MAGIC_CAM,
            version: PROTO_VERSION,
            flags: 0,
            width: CAMERA_DEFAULT_WIDTH,
            height: CAMERA_DEFAULT_HEIGHT,
            format: CAMERA_FMT_YUYV,
        };
        assert_eq!(
            validate_camera_req(&CameraReq {
                magic: MAGIC_CTRL,
                ..base
            }),
            Err(-libc::EPROTO)
        );
        assert_eq!(
            validate_camera_req(&CameraReq {
                version: PROTO_VERSION + 1,
                ..base
            }),
            Err(-libc::EPROTONOSUPPORT)
        );
        for bad in [
            CameraReq {
                width: CAMERA_MIN_WIDTH - 2,
                ..base
            },
            CameraReq {
                height: CAMERA_MIN_HEIGHT - 2,
                ..base
            },
            CameraReq {
                width: CAMERA_MAX_WIDTH + 2,
                ..base
            },
            CameraReq {
                height: CAMERA_MAX_HEIGHT + 2,
                ..base
            },
            CameraReq { width: 641, ..base },
            CameraReq {
                height: 481,
                ..base
            },
            CameraReq {
                format: 0xDEAD_BEEF,
                ..base
            },
        ] {
            assert_eq!(validate_camera_req(&bad), Err(-libc::EINVAL));
        }
    }

    #[test]
    fn validate_present_meta_swapchain_and_overflow() {
        let valid_single = PresentMeta {
            magic: MAGIC_META,
            width: 320,
            height: 240,
            stride_bytes: 320 * 4,
            size: (trailer_offset(320 * 4, 240) as u32) + PRESENT_TRAILER_BYTES as u32,
            format: PRESENT_FMT_RGBA8888,
            count: 1,
        };
        assert_eq!(validate_present_meta(&valid_single, 1), Ok(()));

        let valid_swap = PresentMeta {
            format: PRESENT_FMT_RGBA8888 | PRESENT_FMT_SWAPCHAIN,
            count: PRESENT_SWAPCHAIN_SLOTS,
            ..valid_single
        };
        assert_eq!(
            validate_present_meta(&valid_swap, PRESENT_SWAPCHAIN_SLOTS),
            Ok(())
        );

        let swap_ext = PresentMeta {
            format: PRESENT_FMT_RGBA8888
                | PRESENT_FMT_SWAPCHAIN
                | PRESENT_FMT_BGRA_PASSTHROUGH
                | PRESENT_FMT_SLOT_DAMAGE,
            ..valid_swap
        };
        assert_eq!(
            validate_present_meta(&swap_ext, PRESENT_SWAPCHAIN_SLOTS),
            Ok(())
        );
        let undersized_ext = PresentMeta {
            size: 320 * 4 * 240,
            ..swap_ext
        };
        assert_eq!(
            validate_present_meta(&undersized_ext, PRESENT_SWAPCHAIN_SLOTS),
            Err(-libc::EINVAL)
        );

        let dmg = PresentDamage {
            magic: MAGIC_TRLR,
            seq: 7,
            x: 12,
            y: 34,
            width: 100,
            height: 50,
            reserved: [0; 2],
        };
        assert_eq!(size_of::<PresentDamage>(), 32);
        assert_eq!(from_bytes_copy::<PresentDamage>(as_bytes(&dmg)), Some(dmg));

        let swap_ahb = PresentMeta {
            format: PRESENT_FMT_RGBA8888 | PRESENT_FMT_SWAPCHAIN | PRESENT_FMT_AHB_ZERO_COPY,
            ..valid_swap
        };
        assert_eq!(
            validate_present_meta(&swap_ahb, PRESENT_SWAPCHAIN_SLOTS),
            Ok(())
        );
        let undersized_ahb = PresentMeta {
            size: 320 * 4 * 240,
            ..swap_ahb
        };
        assert_eq!(
            validate_present_meta(&undersized_ahb, PRESENT_SWAPCHAIN_SLOTS),
            Err(-libc::EINVAL)
        );

        let gpu_ref = PresentGpuRef {
            magic: MAGIC_GPU,
            flags: PRESENT_FRAME_OPAQUE as u32,
            ahb_token: 0x0012_3456_789A_BCDE,
            width: 1280,
            height: 720,
            format: 0x3432_4241,
            stride: 1280,
        };
        assert_eq!(size_of::<PresentGpuRef>(), 32);
        assert_eq!(
            from_bytes_copy::<PresentGpuRef>(as_bytes(&gpu_ref)),
            Some(gpu_ref)
        );
        assert_eq!(
            (CARACAL_DMABUF_MOD_VENDOR | gpu_ref.ahb_token) & CARACAL_DMABUF_MOD_MASK,
            CARACAL_DMABUF_MOD_VENDOR
        );
        assert_eq!(
            (CARACAL_DMABUF_MOD_VENDOR | gpu_ref.ahb_token) & CARACAL_DMABUF_TOKEN_MASK,
            gpu_ref.ahb_token
        );

        for (m, fds) in [
            (
                PresentMeta {
                    count: 0,
                    ..valid_single
                },
                0,
            ),
            (
                PresentMeta {
                    count: 4,
                    ..valid_swap
                },
                4,
            ),
            (
                PresentMeta {
                    width: 0,
                    ..valid_single
                },
                1,
            ),
            (
                PresentMeta {
                    height: 0,
                    ..valid_single
                },
                1,
            ),
            (
                PresentMeta {
                    stride_bytes: 320 * 4 - 4,
                    ..valid_single
                },
                1,
            ),
            (
                PresentMeta {
                    size: (320 * 4 * 240 - 1) as u32,
                    ..valid_single
                },
                1,
            ),
            (
                PresentMeta {
                    stride_bytes: u32::MAX,
                    height: 2,
                    ..valid_single
                },
                1,
            ),
        ] {
            assert_eq!(validate_present_meta(&m, fds), Err(-libc::EINVAL));
        }
    }

    #[test]
    fn trailer_rwlock_timeout_and_recovery() {
        let mut tr = PresentTrailer {
            magic: MAGIC_TRLR,
            lock_state: PRESENT_WRITER_BIT,
            ..Default::default()
        };
        let ptr: *mut PresentTrailer = &mut tr;
        unsafe {
            // Contended lock force-takes after deadline (returns true) and recovers cleanly.
            assert!(trailer_write_lock(ptr));
            assert_eq!(tr.lock_state, PRESENT_WRITER_BIT);
            trailer_write_unlock(ptr);
            assert_eq!(tr.lock_state, 0);

            // Uncontended acquire now succeeds immediately (returns false).
            assert!(!trailer_write_lock(ptr));
            trailer_write_unlock(ptr);
            assert!(!trailer_read_lock(ptr));
            trailer_read_unlock(ptr);
            assert_eq!(tr.lock_state, 0);
        }
    }

    #[test]
    fn recv_with_fds_nonblock_and_trailer_budget() {
        const {
            assert!(
                size_of::<PresentGpuRef>() + size_of::<PresentDamage>()
                    <= PRESENT_TRAILER_BYTES as usize
            );
            assert!(CTRL_DND_OUT == 15);
            assert!(size_of::<CtrlDndDropHdr>() == 24);
            assert!(CTRL_POINTER_LOCK == 16);
            assert!(INPUT_PTR_REL_MOTION == 20);
            assert!(size_of::<CtrlPointerLock>() == 16);
        }
        let mut sv = [-1 as RawFd; 2];
        assert_eq!(
            unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_STREAM, 0, sv.as_mut_ptr()) },
            0
        );
        let mut buf = [0u8; 4];
        let mut fds = [-1 as RawFd; 2];
        let err = recv_with_fds_nonblock(sv[1], &mut buf, &mut fds).unwrap_err();
        assert!(err == -libc::EAGAIN || err == -libc::EWOULDBLOCK);

        let mut pipe_fds = [-1 as RawFd; 2];
        assert_eq!(unsafe { libc::pipe(pipe_fds.as_mut_ptr()) }, 0);
        let payload = [1u8, 2, 3, 4];
        assert_eq!(send_with_fds(sv[0], &payload, &[pipe_fds[0]]), Ok(4));
        let (n, nfds) = recv_with_fds_nonblock(sv[1], &mut buf, &mut fds).unwrap();
        assert_eq!(n, 4);
        assert_eq!(buf, payload);
        assert_eq!(nfds, 1);
        assert!(fds[0] >= 0);

        unsafe {
            libc::close(fds[0]);
            libc::close(pipe_fds[0]);
            libc::close(pipe_fds[1]);
            libc::close(sv[0]);
            libc::close(sv[1]);
        }
    }

    #[test]
    fn elevate_payload_roundtrip_and_validation() {
        let argv = vec!["apt-get".to_owned(), "upgrade".to_owned()];
        let env = vec!["TERM=xterm-256color".to_owned(), "LANG=C.UTF-8".to_owned()];
        let encoded = encode_elevate_payload("/home/caracal", &argv, &env).unwrap();
        let (cwd, dec_argv, dec_env) = decode_elevate_payload(&encoded).unwrap();
        assert_eq!(cwd, "/home/caracal");
        assert_eq!(dec_argv, argv);
        assert_eq!(dec_env, env);

        assert_eq!(encode_elevate_payload("/", &[], &[]), Err(-libc::EINVAL));
        assert_eq!(
            encode_elevate_payload("/a\0b", &argv, &[]),
            Err(-libc::EINVAL)
        );
        let mut trailing = encoded.clone();
        trailing.push(0);
        assert_eq!(decode_elevate_payload(&trailing), Err(-libc::EINVAL));
        assert_eq!(
            decode_elevate_payload(&encoded[..encoded.len() - 1]),
            Err(-libc::EINVAL)
        );
    }

    #[test]
    fn cr3d_batch_validation_roundtrip_and_rejection() {
        let mut batch = Vec::new();
        let hdr = Cr3dBatchHdr {
            magic: MAGIC_CR3D,
            version: CR3D_VERSION,
            cmd_count: 2,
            flags: 0,
            reserved: 0,
        };
        batch.extend_from_slice(as_bytes(&hdr));

        let clear = Cr3dClearCmd {
            res_id: 1,
            r: 0.0,
            g: 1.0,
            b: 0.0,
            a: 1.0,
            x: 0,
            y: 0,
            w: 64,
            h: 64,
        };
        let clear_hdr = Cr3dCmdHdr {
            opcode: CR3D_OP_CLEAR,
            flags: 0,
            payload_len: core::mem::size_of::<Cr3dClearCmd>() as u32,
        };
        batch.extend_from_slice(as_bytes(&clear_hdr));
        batch.extend_from_slice(as_bytes(&clear));

        let spv_words = [SPIRV_MAGIC, 0x0001_0000u32, 0u32, 1u32, 0u32];
        let spv_len = (spv_words.len() * 4) as u32;
        let sh = Cr3dCreateShaderCmd {
            shader_id: 7,
            stage: CR3D_STAGE_COMPUTE,
            code_len: spv_len,
        };
        let sh_hdr = Cr3dCmdHdr {
            opcode: CR3D_OP_CREATE_SHADER,
            flags: 0,
            payload_len: (core::mem::size_of::<Cr3dCreateShaderCmd>() as u32) + spv_len,
        };
        batch.extend_from_slice(as_bytes(&sh_hdr));
        batch.extend_from_slice(as_bytes(&sh));
        for w in spv_words {
            batch.extend_from_slice(&w.to_le_bytes());
        }

        assert_eq!(validate_cr3d_batch(&batch), Ok(2));
        // Trailing byte rejected.
        let mut extra = batch.clone();
        extra.push(0);
        assert_eq!(validate_cr3d_batch(&extra), Err(-libc::EINVAL));
        // Truncated batch rejected.
        assert_eq!(
            validate_cr3d_batch(&batch[..batch.len() - 4]),
            Err(-libc::EINVAL)
        );
        // Bad magic rejected.
        let mut bad_magic = batch.clone();
        bad_magic[0] ^= 0xff;
        assert_eq!(validate_cr3d_batch(&bad_magic), Err(-libc::EINVAL));
        // Bad SPIR-V magic rejected.
        let spv_off = batch.len() - spv_len as usize;
        let mut bad_spv = batch;
        bad_spv[spv_off] ^= 1;
        assert_eq!(validate_cr3d_batch(&bad_spv), Err(-libc::EINVAL));
    }
}
