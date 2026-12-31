# Caracal Wire Protocol (`v1`)

The canonical wire protocol definitions live in [`crates/caracal-proto/src/lib.rs`](../crates/caracal-proto/src/lib.rs) with compile-time layout assertions and Kotlin mirrors in `android/core-protocol/src/main/kotlin/dev/caracal/protocol/CaracalProto.kt`. All host-guest IPC uses `AF_UNIX` `SOCK_STREAM` sockets under `0700` directories (`context.filesDir/run`, bind-mounted at `/run/caracal-host`) with `0600` socket modes.

## Common rules

- **Authentication:** Every accepted connection checks `SO_PEERCRED` (`caracal_proto::check_peercred(fd, expected_uid)`). Connections from any UID other than the host UID are rejected with `-EACCES` and closed immediately.
- **Byte order and alignment:** Fixed-size `#[repr(C)]` little-endian structs (`PROTO_VERSION = 1`) with compile-time `size_of::<T>()` assertions.
- **Envelope:** Framed control/RPC planes start with `MsgHdr` (16 bytes: `magic: u32`, `version: u16`, `msg_type: u16`, `payload_len: u32`, `flags: u32`) followed by `payload_len` bytes. Hard caps reject oversized frames before allocation.
- **File descriptors:** Passed strictly via `SCM_RIGHTS` (`recv_with_fds` / `send_with_fds`) with an explicit expected count per message type. Unexpected or excess fds are closed and treated as protocol errors.
- **Trust boundary:** Host parsers treat guest peers as lower-trust input; all wire planes are exercised by the 25-mode `caracal-fuzz-proto` harness and cross-UID `SO_PEERCRED` regression tests (see [docs/security.md](security.md)).
- **Socket partitioning:** `ctrl.sock`, `input.sock`, `present.sock`, and `audio_*.sock` live under `/run/caracal-host/session/` (session processes only); `camera.sock`, `usb.sock`, `portal.sock`, `gpu.sock`, `venus.sock`, and `elevate.sock` live under `/run/caracal-host/caps/` and are bind-mounted individually per app sandbox (`gpu.sock`, `venus.sock` when available, and `portal.sock` by default; `camera.sock`, `usb.sock`, and `elevate.sock` policy-controlled).

## Planes

### Plane Topology & Socket Partitioning

```mermaid
flowchart TD
    subgraph Host["Android Host (SO_PEERCRED, 0700/0600)"]
        HostSvc["CaracalHostService (libcaracal_host.so)"]
        GpuSvc["CaracalGpuService (:gpu, libcaracal_gpu.so)"]
        TraceCtl["TraceboxBackend (Late-Bind Controller)"]
    end

    subgraph SessionPlanes["Session Planes — /run/caracal-host/session/"]
        Ctrl["Control: ctrl.sock (CRCW)"]
        Input["Input: input.sock (CRNP, 36 B records)"]
        Present["Present: present.sock (CRDB / CRTR + SCM_RIGHTS)"]
        Audio["Audio: audio_out.sock & audio_in.sock (48 kHz s16le)"]
    end

    subgraph CapPlanes["Capability & Supervisor Planes — /run/caracal-host/caps/ & CRLB"]
        GpuPlane["GPU: caps/gpu.sock (CRGS/CR3D + dma-buf/sync_file)"]
        VenusPlane["Venus: caps/venus.sock (virglrenderer vtest, 0600)"]
        CamPlane["Camera: caps/camera.sock (CRCM)"]
        UsbPlane["USB / Block: caps/usb.sock (CRUS / CRBK)"]
        PortalPlane["Portal: caps/portal.sock (CRPT)"]
        ElevatePlane["Elevation: caps/elevate.sock (CREV + SCM_RIGHTS)"]
        BindPlane["Late Binds: CARACAL_LATE_BINDS_SOCK (CRLB)"]
    end

    subgraph GuestPeers["Debian 13 Guest Peers"]
        Comp["caracal-compositor"]
        AudioFwd["caracal-audio-fwd (PulseAudio FIFOs)"]
        Sudo["caracal-sudo (sudo symlink)"]
        Portals["caracal-xdg-portal & caracal-notify / secret / open-url / print / open-file / save-file"]
        TBGuest["caracal-tracebox (late_binds, V4L2, SysV IPC, SCM_CREDENTIALS)"]
    end

    HostSvc <--> Ctrl
    HostSvc <--> Input
    HostSvc <--> Present
    HostSvc <--> Audio
    HostSvc <--> CamPlane
    HostSvc <--> UsbPlane
    HostSvc <--> PortalPlane
    HostSvc <--> ElevatePlane
    GpuSvc <--> GpuPlane
    GpuSvc <--> VenusPlane
    TraceCtl --> BindPlane

    Ctrl <--> Comp
    Input <--> Comp
    Present <--> Comp
    Audio <--> AudioFwd
    GpuPlane <--> TBGuest
    VenusPlane <--> TBGuest
    CamPlane <--> TBGuest
    UsbPlane <--> TBGuest
    PortalPlane <--> Portals
    ElevatePlane <--> Sudo
    BindPlane --> TBGuest

    classDef host fill:#1E3A5F,stroke:#60A5FA,stroke-width:1.5px,color:#F8FAFC
    classDef rust fill:#7C2D12,stroke:#FB923C,stroke-width:1.5px,color:#FFF7ED
    classDef gpu fill:#4C1D95,stroke:#C084FC,stroke-width:1.5px,color:#FAF5FF
    classDef guest fill:#115E59,stroke:#2DD4BF,stroke-width:1.5px,color:#F0FDFA
    classDef accent fill:#78350F,stroke:#FBBF24,stroke-width:1.5px,color:#FFFBEB

    class HostSvc,TraceCtl host
    class GpuSvc,GpuPlane,VenusPlane gpu
    class Ctrl,Input,Present,Audio rust
    class CamPlane,UsbPlane,PortalPlane,ElevatePlane,BindPlane accent
    class Comp,AudioFwd,Sudo,Portals,TBGuest guest

    style Host fill:#172554,stroke:#60A5FA,stroke-width:2px,color:#DBEAFE
    style SessionPlanes fill:#431407,stroke:#E87435,stroke-width:2px,color:#FFEDD5
    style CapPlanes fill:#2E1065,stroke:#A855F7,stroke-width:2px,color:#F3E8FF
    style GuestPeers fill:#042F2E,stroke:#14B8A6,stroke-width:2px,color:#CCFBF1
```

### Session Plane Flows

```mermaid
sequenceDiagram
    participant Host as CaracalHostService
    participant Comp as caracal-compositor
    participant Audio as caracal-audio-fwd

    Note over Host,Comp: Control Plane — ctrl.sock (CRCW)
    Host->>Comp: CTRL_WINDOW_CREATE (window_token)
    Host->>Comp: CTRL_DISPLAY_METRICS / CLIPBOARD_SET / IME_COMMIT / IME_PREEDIT / IME_DELETE_SURROUNDING

    Note over Host,Comp: Present Plane — present.sock (CRDB / CRTR)
    Comp->>Host: PresentHello (window_token)
    Host->>Comp: PresentMeta + SCM_RIGHTS fds (3-slot swapchain or MEMFD)
    Comp->>Host: PresentFrame ('F', slot) or CRTR trailer update
    Host-->>Comp: PresentRelease ('R', slot) or PRESENT_ACK

    Note over Host,Comp: Input Plane — input.sock (CRNP)
    Host->>Comp: 36 B InputMsg (KEY / PTR / TOUCH / PINCH)
    Comp-->>Host: 1 B INPUT_READY

    Note over Host,Audio: Audio Plane — audio_out.sock / audio_in.sock
    Audio->>Host: Continuous 48 kHz stereo s16le PCM (output)
    Host-->>Audio: Continuous 48 kHz stereo s16le PCM (mic, idle suspend)
```

### Capability & Supervisor Plane Flows

```mermaid
sequenceDiagram
    participant Guest as Mesa / Portals / Tracebox
    participant Host as CaracalHostService
    participant GPU as CaracalGpuService (:gpu)

    Note over Guest,GPU: GPU Plane — caps/gpu.sock (CRGS/CR3D) & caps/venus.sock (vtest)
    Guest->>GPU: GpuReq (64 B) + SCM_RIGHTS (dma-buf / sync_file)
    GPU-->>Guest: GpuResp (32 B, status + payload)
    Guest->>GPU: Venus vtest ring commands (caps/venus.sock, AHB DMA-BUF backed)

    Note over Guest,Host: Camera Plane — caps/camera.sock (CRCM)
    Guest->>Host: CameraReq (20 B, size + YUYV / NV12 / I420)
    Host-->>Guest: Raw video frames (~30 fps until EOF closes Camera2)

    Note over Guest,Host: USB / Block Plane — caps/usb.sock (CRUS / CRBK)
    Guest->>Host: UsbReq / UsbBlkReq (<= 1 MiB chunk)
    Host-->>Guest: UsbResp + optional SCM_RIGHTS fd

    Note over Guest,Host: Portal Plane — caps/portal.sock (CRPT)
    Guest->>Host: PortalHdr (16 B) + payload (<= 2 MiB: notify / secret / open-url / print / screencast / open-file / save-file)

    Note over Guest,Host: Elevation Plane — caps/elevate.sock (CREV)
    Guest->>Host: ElevateReqHdr (16 B) + cwd/argv/env + SCM_RIGHTS [stdin, stdout, stderr]
    Host-->>Guest: ElevateResp (16 B, status + child exit code)

    Note over Guest,Host: Late-Bind Plane — CARACAL_LATE_BINDS_SOCK (CRLB)
    Host->>Guest: BindMountReq (24 B, ADD / REMOVE, optional READONLY)
```

### Plane Reference

| Plane | Socket path | Magic | Guest peer | Structs, framing & payload | Limits / timeouts |
| --- | --- | --- | --- | --- | --- |
| Control | `session/ctrl.sock` | `CRCW` (`0x5743_5243`) | `caracal-compositor` | `MsgHdr` (16 B) + `CtrlWindowCreate` (152 B), `CtrlWindowResize` (24 B), `CtrlWindowId` (8 B), `CtrlDisplayMetrics` (24 B), `CtrlClipboardHdr` (16 B), `CtrlImeCommitHdr` (16 B, reused by `IME_PREEDIT` with `IME_PREEDIT_HAS_CURSOR`), `CtrlImeDeleteSurrounding` (16 B), `CtrlCursorShape` (16 B), `CtrlWindowIconHdr` (16 B), `CtrlDndDropHdr` (24 B), `CtrlPointerLock` (16 B); opcodes `CTRL_WINDOW_CREATE` (1), `DESTROY` (2), `TITLE` (3), `RESIZE` (4), `ACTIVATE` (5), `DISPLAY_METRICS` (6), `EXEC_COMMAND` (7), `CLIPBOARD_SET` (8), `IME_COMMIT` (9), `IME_PREEDIT` (10), `IME_DELETE_SURROUNDING` (11), `CURSOR_SHAPE` (12), `WINDOW_ICON` (13), `DND_DROP` (14), `DND_OUT` (15), `POINTER_LOCK` (16). | `CTRL_MAX_EXEC_BYTES` = 16 KiB; `CTRL_MAX_CLIP_BYTES` = 2 MiB; `CTRL_MAX_CURSOR_DIM` = 256 px; `CTRL_MAX_ICON_DIM` = 128 px (`CTRL_MAX_ICON_BYTES` = 65552 B); MIME <= 256 B; dims `<= 16384 px`. |
| Input | `session/input.sock` | `CRNP` (`0x504E_5243`) | `caracal-compositor` | Fixed 36-byte `InputMsg`: `INPUT_KEY` (1, `INPUT_KEY_HAS_MODS` + XKB modifier bits `SHIFT`/`LOCK`/`CTRL`/`ALT`/`NUM`/`SUPER`), `INPUT_PTR_MOTION` (2), `INPUT_PTR_BUTTON` (3, incl. `INPUT_BTN_TAP`), `INPUT_PTR_AXIS` (4, `INPUT_AXIS_FIXED256`, `INPUT_AXIS_DEFER_FRAME`), `INPUT_TOUCH_*` (5..9), `INPUT_PINCH_*` (10..12), `INPUT_PTR_LEAVE` (13), `INPUT_TABLET_PROXIMITY_IN` (14), `INPUT_TABLET_PROXIMITY_OUT` (15), `INPUT_TABLET_DOWN` (16), `INPUT_TABLET_UP` (17), `INPUT_TABLET_MOTION` (18), `INPUT_TABLET_BUTTON` (19), `INPUT_PTR_REL_MOTION` (20). Single-byte `INPUT_READY` (`1`) ack back to host. | Fixed 36 B records; non-blocking separation from `ctrl.sock`. |
| Present | `session/present.sock` | `CRDB` (`0x4244_5243`) / `CRTR` (`0x5254_5243`) | `caracal-compositor` | Client sends `PresentHello` (16 B, explicit `window_token`, optional `PRESENT_HELLO_SWAPCHAIN`). Host replies with `PresentMeta` (28 B, `PRESENT_FMT_SWAPCHAIN` count=3 with optional `PRESENT_FMT_BGRA_PASSTHROUGH` / `PRESENT_FMT_SLOT_DAMAGE` / `PRESENT_FMT_AHB_ZERO_COPY` flags, or `PRESENT_FMT_RGBA8888` count=1) + `SCM_RIGHTS` fds. Swapchain exchanges 4 B `PresentFrame` (`'F'`, slot, flags incl. `PRESENT_FRAME_HAS_FENCE`/`SETTLED`/`BGRA`/`OPAQUE`/`HAS_DAMAGE`/`GPU_RES` + optional acquire fence via non-blocking fd recv and 32 B `PresentDamage` or `PresentGpuRef` in the 64 B slot trailer, with resize generation tagging on zero-copy slots) and 4 B `PresentRelease` (`'R'`, slot, flags + optional release fence or `PRESENT_REL_UNUSABLE`). `MEMFD` uses 64 B `PresentTrailer` (`CRTR`) + 1 B `PRESENT_ACK`. | 1..3 fds max; `CRTR` 3-phase bounded lock (`1024` spins, `16` `sched_yield()`, `250 us` sleep, `100 ms` deadline). |
| Audio out / in | `session/audio_out.sock`, `session/audio_in.sock` | Raw PCM | `caracal-audio-fwd` | Unframed interleaved `s16le`, `AUDIO_RATE` = 48 kHz, `AUDIO_CHANNELS` = 2 (`AUDIO_BYTES_PER_FRAME` = 4 B) between PulseAudio pipe FIFOs and `crates/caracal-host/src/audio_aaudio.rs` (`AAudio`). | Fixed sample rate; 64 KiB ring buffer (~341 ms); idle suspend releases mic. |
| Camera | `caps/camera.sock` | `CRCM` (`0x4D43_5243`) | `caracal-tracebox` (`v4l2.rs`) | Client sends 20-byte `CameraReq` (even width `160..1920`, even height `120..1080`, `CAMERA_FMT_YUYV`/`NV12`/`I420`). Host streams tightly packed raw frames (~30 fps) until EOF. | Defaults `640x480 YUYV`; `CameraSessionGuard` closes `Camera2` immediately on EOF. |
| USB / Block | `caps/usb.sock` | `CRUS` (`0x5355_5243`) / `CRBK` (`0x4B42_5243`) | Guest USB clients | `UsbReq` (32 B) / `UsbResp` (24 B) (`USB_OP_LIST`..`USB_OP_BULK_IO` 1..5, with host `on_usb_request` callback routing and request payload forwarding for `OPEN` (2), `CLOSE` (3), `CONTROL` (4), and `BULK_IO` (5)) and `UsbBlkReq` (24 B) (`UBLK_OP_INFO`..`UBLK_OP_WRITE` 1..3) with `SCM_RIGHTS` fd handoff where applicable. | `USB_BLK_MAX_IO_BYTES` = 1 MiB per RPC chunk. |
| GPU | `caps/gpu.sock` & `caps/venus.sock` | `CRGS` (`0x5347_5243`) / `CR3D` (`0x4433_5243`) / `vtest` | `caracal-gpu-probe` / Mesa | 64-byte `GpuReq` / 32-byte `GpuResp`: `GPU_OP_PING` (1), `GET_PARAM` (2, incl. `GPU_PARAM_EXECBUFFER_CAPS` = 5 returning `GPU_EXEC_CAP_AHB_SYNC` / `VK_CLEAR` / `VK_BLIT` / `VK_GRAPHICS` / `VK_COMPUTE` / `VENUS_VTEST`), `GET_CAPS` (3, reporting `turnip=kgsl_ready\|disabled`, `execbuffer=vk_3d+ahb_sync\|ahb_sync`, and `venus_vtest=ready\|unavailable`), `CONTEXT_INIT` (4), `RESOURCE_CREATE_3D` (5), `RESOURCE_CREATE_BLOB` (6), `RESOURCE_UNREF` (7), `RESOURCE_INFO` (8), `EXPORT_BLOB` (9), `IMPORT_FD` (10), `EXECBUFFER` (11, accepting `CR3D` batches with `Cr3dBatchHdr` 16 B, `Cr3dCmdHdr` 8 B, `CLEAR` 36 B, `BLIT` 44 B, `CREATE_SHADER` 12 B + SPIR-V, `DESTROY_SHADER` 4 B, `DRAW` 116 B, `DISPATCH_COMPUTE` 40 B; non-`CR3D` fast-paths `ahb_sync`), `TRANSFER_TO_HOST` (12), `TRANSFER_FROM_HOST` (13), `WAIT` (14), `EXPORT_AHB` (15), `IMPORT_AHB` (16). Flags: `GPU_FLAG_EXPORT_TOKEN` (1), `GPU_FLAG_RELEASE_TOKEN` (2), `GPU_FLAG_DAMAGE_RECT` (4), `GPU_FLAG_RETURN_FENCE` (8), plus `CARACAL_DMABUF_MOD_VENDOR` modifier token, persistent mmap scatter-gather transfers, and async unlock fences. Passes dma-buf/memfd, `AHardwareBuffer`, and `sync_file` fds via `SCM_RIGHTS`. `caps/venus.sock` (`0600`) serves MIT-only `virglrenderer 1.1.1` Venus `vtest` backed by Android NDK `AHardwareBuffer` DMA-BUF allocation (`__EGL_VENDOR_LIBRARY_DIRS`, `VN_DEBUG=vtest`, `VN_PERF=no_fence_feedback,no_event_feedback,no_query_feedback`, `VTEST_SOCKET_NAME`). | `GPU_MAX_PAYLOAD` = 16 MiB; `CR3D_MAX_CMDS` = 256; `CR3D_MAX_SHADER_BYTES` = 256 KiB; `CR3D_MAX_VERTICES` = 65,536; `CR3D_MAX_DISPATCH_DIM` = 65,535; status codes `GPU_STATUS_OK`..`GPU_STATUS_ERR_UNSUPPORTED` (0..3). |
| Late binds | `CARACAL_LATE_BINDS_SOCK` | `CRLB` (`0x424C_5243`) | `libcaracal_tracebox.so` (`late_binds.rs`) | 24-byte `BindMountReq` (`BIND_OP_ADD` = 1, `BIND_OP_REMOVE` = 2, `BIND_FLAG_READONLY` = 1) followed by host and guest path bytes. | Paths absolute, no NUL bytes, max 4096 B; read-only targets return `-EROFS` on writes. |
| Portal | `caps/portal.sock` | `CRPT` (`0x5450_5243`) | `caracal-xdg-portal` (`org.freedesktop.portal.Desktop`), `caracal-notify`, `caracal-secret`, `caracal-open-url`, `caracal-print`, `caracal-open-file`, `caracal-save-file` | 16-byte `PortalHdr` (`PORTAL_OP_NOTIFY`..`PORTAL_OP_SAVE_FILE` 1..10; `PORTAL_OP_OPEN_FILE` = 9, `PORTAL_OP_SAVE_FILE` = 10, `PORTAL_OP_MAX` = 10) followed by UTF-8/binary payload. | Payload `<= CTRL_MAX_CLIP_BYTES` (2 MiB); `OPEN_URL` accepts `http://`/`https://` only. |
| Elevation | `caps/elevate.sock` | `CREV` (`0x5645_5243`) | `caracal-sudo` (`/usr/local/bin/sudo`) | 16-byte `ElevateReqHdr` + length-prefixed `cwd`, `argv`, and `env` + exactly 3 `SCM_RIGHTS` fds (`[0, 1, 2]`), replying with 16-byte `ElevateResp` (`status`, child `exit_code`). Host spawns `caracal-tracebox -0 --landlock-profile admin` with sanitized env, forwards `SIGINT`/`SIGTERM`/`SIGHUP`, and kills orphaned child on disconnect. | `ELEVATE_MAX_PAYLOAD` = 64 KiB, `ELEVATE_MAX_ARGS` = 256, `ELEVATE_MAX_ENVS` = 256; `0600` + `SO_PEERCRED`. |

## Differences from ad-hoc protocols

1. **Explicit window binding on `present.sock`:** Clients send a 64-bit host-issued `window_token` inside `PresentHello` on connect instead of relying on connection arrival ordering, preventing mis-paired surfaces during rapid window opens or crashes.
2. **Socket directory split:** `session/` and `caps/` directories separate privileged session control/input/presentation planes from per-capability bridge planes.
3. **Versioned, statically asserted headers everywhere:** Every framed struct enforces compile-time `size_of::<T>()` assertions and runtime `magic`/`version`/`payload_len` validation before allocation.

## Versioning policy

- Additive message types or optional flags stay within `PROTO_VERSION = 1` (ignored only when explicitly marked optional).
- Breaking struct layout changes bump `PROTO_VERSION` and fail the connection handshake loudly rather than mis-parsing.
- `caracal-compositor --version-json` reports `protoVersion`, `minProtoVersion`, `maxProtoVersion`, and `abi` for pre-flight compatibility checks on startup.
