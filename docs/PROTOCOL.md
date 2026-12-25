# Caracal Wire Protocol (`v1`)

The canonical wire protocol definitions live in [`crates/caracal-proto/src/lib.rs`](../crates/caracal-proto/src/lib.rs) with compile-time layout assertions and Kotlin mirrors in `android/core-protocol/src/main/kotlin/dev/caracal/protocol/CaracalProto.kt`. All host-guest IPC uses `AF_UNIX` `SOCK_STREAM` sockets under `0700` directories (`context.filesDir/run`, bind-mounted at `/run/caracal-host`) with `0600` socket modes.

## Common rules

- **Authentication:** Every accepted connection checks `SO_PEERCRED` (`caracal_proto::check_peercred(fd, expected_uid)`). Connections from any UID other than the host UID are rejected with `-EACCES` and closed immediately.
- **Byte order and alignment:** Fixed-size `#[repr(C)]` little-endian structs (`PROTO_VERSION = 1`) with compile-time `size_of::<T>()` assertions.
- **Envelope:** Framed control/RPC planes start with `MsgHdr` (16 bytes: `magic: u32`, `version: u16`, `msg_type: u16`, `payload_len: u32`, `flags: u32`) followed by `payload_len` bytes. Hard caps reject oversized frames before allocation.
- **File descriptors:** Passed strictly via `SCM_RIGHTS` (`recv_with_fds` / `send_with_fds`) with an explicit expected count per message type. Unexpected or excess fds are closed and treated as protocol errors.
- **Trust boundary:** Host parsers treat guest peers as lower-trust input; all wire planes are exercised by the 18-mode `caracal-fuzz-proto` harness and cross-UID `SO_PEERCRED` regression tests (see [docs/SECURITY.md](SECURITY.md)).
- **Socket partitioning:** `ctrl.sock`, `input.sock`, `present.sock`, and `audio_*.sock` live under `/run/caracal-host/session/` (session processes only); `camera.sock`, `usb.sock`, `portal.sock`, and `gpu.sock` live under `/run/caracal-host/caps/` (bind-mounted selectively into authorized app sandboxes).

## Planes

| Plane | Socket path | Magic | Guest peer | Structs, framing & payload | Limits / timeouts |
| --- | --- | --- | --- | --- | --- |
| Control | `session/ctrl.sock` | `CRCW` (`0x5743_5243`) | `caracal-compositor` | `MsgHdr` (16 B) + `CtrlWindowCreate` (152 B), `CtrlWindowResize` (24 B), `CtrlWindowId` (8 B), `CtrlDisplayMetrics` (24 B), `CtrlClipboardHdr` (16 B), `CtrlImeCommitHdr` (16 B); opcodes `CTRL_WINDOW_CREATE` (1), `DESTROY` (2), `TITLE` (3), `RESIZE` (4), `ACTIVATE` (5), `DISPLAY_METRICS` (6), `EXEC_COMMAND` (7), `CLIPBOARD_SET` (8), `IME_COMMIT` (9). | `CTRL_MAX_EXEC_BYTES` = 16 KiB; `CTRL_MAX_CLIP_BYTES` = 64 KiB; `CTRL_MAX_CURSOR_DIM` = 256 px; MIME <= 256 B; dims `<= 16384 px`. |
| Input | `session/input.sock` | `CRNP` (`0x504E_5243`) | `caracal-compositor` | Fixed 36-byte `InputMsg`: `INPUT_KEY` (1, `INPUT_KEY_HAS_MODS` + XKB modifier bits `SHIFT`/`LOCK`/`CTRL`/`ALT`/`NUM`/`SUPER`), `INPUT_PTR_MOTION` (2), `INPUT_PTR_BUTTON` (3, incl. `INPUT_BTN_TAP`), `INPUT_PTR_AXIS` (4, `INPUT_AXIS_FIXED256`, `INPUT_AXIS_DEFER_FRAME`), `INPUT_TOUCH_*` (5..9), `INPUT_PINCH_*` (10..12), `INPUT_PTR_LEAVE` (13). Single-byte `INPUT_READY` (`1`) ack back to host. | Fixed 36 B records; non-blocking separation from `ctrl.sock`. |
| Present | `session/present.sock` | `CRDB` (`0x4244_5243`) / `CRTR` (`0x5254_5243`) | `caracal-compositor` | Client sends `PresentHello` (16 B, explicit `window_token`, optional `PRESENT_HELLO_SWAPCHAIN`). Host replies with `PresentMeta` (28 B, `PRESENT_FMT_SWAPCHAIN` count=3 or `PRESENT_FMT_RGBA8888` count=1) + `SCM_RIGHTS` fds. Swapchain exchanges 4 B `PresentFrame` (`'F'`, slot, flags + optional acquire fence) and 4 B `PresentRelease` (`'R'`, slot, flags + optional release fence or `PRESENT_REL_UNUSABLE`). `MEMFD` uses 64 B `PresentTrailer` (`CRTR`) + 1 B `PRESENT_ACK`. | 1..3 fds max; `CRTR` 3-phase bounded lock (`1024` spins, `16` `sched_yield()`, `250 us` sleep, `100 ms` deadline). |
| Audio out / in | `session/audio_out.sock`, `session/audio_in.sock` | Raw PCM | `caracal-audio-fwd` | Unframed interleaved `s16le`, `AUDIO_RATE` = 48 kHz, `AUDIO_CHANNELS` = 2 (`AUDIO_BYTES_PER_FRAME` = 4 B) between PulseAudio pipe FIFOs and `crates/caracal-host/src/audio_aaudio.rs` (`AAudio`). | Fixed sample rate; 64 KiB ring buffer (~341 ms); idle suspend releases mic. |
| Camera | `caps/camera.sock` | `CRCM` (`0x4D43_5243`) | `libcaracal_shim.so` (`v4l2.rs`) | Client sends 20-byte `CameraReq` (even width `160..1920`, even height `120..1080`, `CAMERA_FMT_YUYV`/`NV12`/`I420`). Host streams tightly packed raw frames (~30 fps) until EOF. | Defaults `640x480 YUYV`; `CameraSessionGuard` closes `Camera2` immediately on EOF. |
| USB / Block | `caps/usb.sock` | `CRUS` (`0x5355_5243`) / `CRBK` (`0x4B42_5243`) | `libcaracal_shim.so` | `UsbReq` (32 B) / `UsbResp` (24 B) (`USB_OP_LIST`..`USB_OP_BULK_IO` 1..5) and `UsbBlkReq` (24 B) (`UBLK_OP_INFO`..`UBLK_OP_WRITE` 1..3) with `SCM_RIGHTS` fd handoff where applicable. | `USB_BLK_MAX_IO_BYTES` = 1 MiB per RPC chunk. |
| GPU | `caps/gpu.sock` | `CRGS` (`0x5347_5243`) | `libcaracal_shim.so` / `caracal-gpu-probe` | 64-byte `GpuReq` / 32-byte `GpuResp`: `GPU_OP_PING` (1), `GET_PARAM` (2), `GET_CAPS` (3), `CONTEXT_INIT` (4), `RESOURCE_CREATE_3D` (5), `RESOURCE_CREATE_BLOB` (6), `RESOURCE_UNREF` (7), `RESOURCE_INFO` (8), `EXPORT_BLOB` (9), `IMPORT_FD` (10), `EXECBUFFER` (11), `TRANSFER_TO_HOST` (12), `TRANSFER_FROM_HOST` (13), `WAIT` (14). Passes dma-buf/memfd and `sync_file` fds via `SCM_RIGHTS`. | `GPU_MAX_PAYLOAD` = 16 MiB; status codes `GPU_STATUS_OK`..`GPU_STATUS_ERR_UNSUPPORTED` (0..3). |
| Late binds | `CARACAL_LATE_BINDS_SOCK` | `CRLB` (`0x424C_5243`) | `libcaracal_tracebox.so` (`late_binds.rs`) | 24-byte `BindMountReq` (`BIND_OP_ADD` = 1, `BIND_OP_REMOVE` = 2, `BIND_FLAG_READONLY` = 1) followed by host and guest path bytes. | Paths absolute, no NUL bytes, max 4096 B; read-only targets return `-EROFS` on writes. |
| Portal | `caps/portal.sock` | `CRPT` (`0x5450_5243`) | `caracal-notify`, `caracal-secret`, `caracal-open-url`, `caracal-print` | 16-byte `PortalHdr` (`PORTAL_OP_NOTIFY`..`PORTAL_OP_SCREENCAST_STOP` 1..8) followed by UTF-8/binary payload. | Payload `<= CTRL_MAX_CLIP_BYTES` (64 KiB); `OPEN_URL` accepts `http://`/`https://` only. |

## Differences from ad-hoc protocols

1. **Explicit window binding on `present.sock`:** Clients send a 64-bit host-issued `window_token` inside `PresentHello` on connect instead of relying on connection arrival ordering, preventing mis-paired surfaces during rapid window opens or crashes.
2. **Socket directory split:** `session/` and `caps/` directories separate privileged session control/input/presentation planes from per-capability bridge planes.
3. **Versioned, statically asserted headers everywhere:** Every framed struct enforces compile-time `size_of::<T>()` assertions and runtime `magic`/`version`/`payload_len` validation before allocation.

## Versioning policy

- Additive message types or optional flags stay within `PROTO_VERSION = 1` (ignored only when explicitly marked optional).
- Breaking struct layout changes bump `PROTO_VERSION` and fail the connection handshake loudly rather than mis-parsing.
- `caracal-compositor --version-json` reports `protoVersion`, `minProtoVersion`, `maxProtoVersion`, and `abi` for pre-flight compatibility checks on startup.
