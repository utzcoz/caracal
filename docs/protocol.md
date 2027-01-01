# Caracal Wire Protocol (`v1`)

Wire structs live in [`crates/caracal-proto/src/lib.rs`](../crates/caracal-proto/src/lib.rs) with compile-time layout assertions and Kotlin mirrors in `android/core-protocol/src/main/kotlin/dev/caracal/protocol/CaracalProto.kt`. All IPC uses `AF_UNIX` `SOCK_STREAM` sockets under `0700` directories (`context.filesDir/run`, bind-mounted at `/run/caracal-host`) with `0600` socket modes.

## Common Rules

- **Auth:** Every `accept()` calls `caracal_proto::check_peercred(fd, expected_uid)`. Mismatched UIDs fail with `-EACCES` and close immediately.
- **Layout:** Fixed `#[repr(C)]` little-endian structs (`PROTO_VERSION = 1`) with `size_of::<T>()` assertions.
- **Framing:** Control/RPC planes start with a 16-byte `MsgHdr` (`magic: u32`, `version: u16`, `msg_type: u16`, `payload_len: u32`, `flags: u32`). Payload caps are enforced before allocation.
- **FDs:** Transferred via `SCM_RIGHTS` (`recv_with_fds` / `send_with_fds`) with exact per-message counts; excess fds are closed as protocol errors.
- **Validation:** Host parsers treat guest input as lower trust; all planes are covered by the 25-mode `caracal-fuzz-proto` harness and cross-UID `SO_PEERCRED` tests (see [docs/security.md](security.md)).
- **Socket split:** `session/` holds `ctrl.sock`, `input.sock`, `present.sock`, and `audio_*.sock` (session processes only). `caps/` holds `gpu.sock`, `venus.sock`, `portal.sock` (default per-app), and policy-controlled `camera.sock`, `usb.sock`, and `elevate.sock`.

## Planes

### Topology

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

### Plane Summary

| Plane | Socket | Magic | Guest peer | Summary | Limits |
| --- | --- | --- | --- | --- | --- |
| Control | `session/ctrl.sock` | `CRCW` (`0x5743_5243`) | `caracal-compositor` | `MsgHdr` (16 B) + window, display, clipboard, IME, cursor, icon, DnD, pointer-lock msgs (opcodes 1..16). | Exec `16 KiB`; clip `2 MiB`; cursor `256 px`; icon `128 px` (`65552 B`); MIME `256 B`; dims `<= 16384 px`. |
| Input | `session/input.sock` | `CRNP` (`0x504E_5243`) | `caracal-compositor` | Fixed 36 B `InputMsg` records (opcodes 1..20) + 1 B `INPUT_READY` (`1`) ack. | Separate non-blocking socket from `ctrl.sock`. |
| Present | `session/present.sock` | `CRDB` (`0x4244_5243`) / `CRTR` (`0x5254_5243`) | `caracal-compositor` | 3-slot swapchain (`PresentHello` -> `PresentMeta` + fds -> `PresentFrame`/`PresentRelease`) or `MEMFD` + `CRTR` fallback. | 1..3 fds; `CRTR` lock: `1024` spins, `16` yields, `250 us` sleep, `100 ms` deadline. |
| Audio | `session/audio_out.sock`, `audio_in.sock` | Raw PCM | `caracal-audio-fwd` | Interleaved `s16le`, `48 kHz`, 2 channels (`AUDIO_BYTES_PER_FRAME` = 4 B) to/from `AAudio`. | 64 KiB ring buffer (~341 ms); idle mic suspend. |
| Camera | `caps/camera.sock` | `CRCM` (`0x4D43_5243`) | `caracal-tracebox` (`v4l2.rs`) | 20 B `CameraReq` (even `160..1920` x `120..1080`, `YUYV`/`NV12`/`I420`); raw frame stream (~30 fps). | Default `640x480 YUYV`; `CameraSessionGuard` closes `Camera2` on EOF. |
| USB / Block | `caps/usb.sock` | `CRUS` (`0x5355_5243`) / `CRBK` (`0x4B42_5243`) | Guest USB clients | `UsbReq` (32 B) / `UsbResp` (24 B, ops 1..5) and `UsbBlkReq` (24 B, ops 1..3) + optional `SCM_RIGHTS`. | `USB_BLK_MAX_IO_BYTES` = 1 MiB per RPC chunk. |
| GPU | `caps/gpu.sock`, `caps/venus.sock` | `CRGS` (`0x5347_5243`) / `CR3D` (`0x4433_5243`) / `vtest` | `caracal-gpu-probe` / Mesa | 64 B `GpuReq` / 32 B `GpuResp` (ops 1..16) + `CR3D` Vulkan batches; `venus.sock` runs `virglrenderer` `vtest`. | `GPU_MAX_PAYLOAD` = 16 MiB; `CR3D_MAX_CMDS` = 256; shader `256 KiB`; verts `65,536`; dispatch `65,535`. |
| Late binds | `CARACAL_LATE_BINDS_SOCK` | `CRLB` (`0x424C_5243`) | `libcaracal_tracebox.so` | 24 B `BindMountReq` (`BIND_OP_ADD`=1, `REMOVE`=2, `BIND_FLAG_READONLY`=1) + host/guest paths. | Absolute paths, no NUL, max 4096 B; `:ro` returns `-EROFS`. |
| Portal | `caps/portal.sock` | `CRPT` (`0x5450_5243`) | `caracal-xdg-portal` & CLI helpers | 16 B `PortalHdr` (`PORTAL_OP_NOTIFY`..`SAVE_FILE`, 1..10; `OPEN_FILE`=9, `SAVE_FILE`=10) + payload. | Payload `<= 2 MiB`; `OPEN_URL` allows `http://`/`https://` only. |
| Elevation | `caps/elevate.sock` | `CREV` (`0x5645_5243`) | `caracal-sudo` (`/usr/local/bin/sudo`) | 16 B `ElevateReqHdr` + `cwd`/`argv`/`env` + 3 `SCM_RIGHTS` fds (`[0, 1, 2]`); 16 B `ElevateResp`. | Payload `64 KiB`, `256` args, `256` envs; `0600` + `SO_PEERCRED`. |

### Detailed Structs & Opcodes

- **Control (`CRCW`):**
  - Structs: `CtrlWindowCreate` (152 B), `CtrlWindowResize` (24 B), `CtrlWindowId` (8 B), `CtrlDisplayMetrics` (24 B), `CtrlClipboardHdr` (16 B), `CtrlImeCommitHdr` (16 B, reused by `IME_PREEDIT` with `IME_PREEDIT_HAS_CURSOR`), `CtrlImeDeleteSurrounding` (16 B), `CtrlCursorShape` (16 B), `CtrlWindowIconHdr` (16 B), `CtrlDndDropHdr` (24 B), `CtrlPointerLock` (16 B).
  - Opcodes: `CREATE` (1), `DESTROY` (2), `TITLE` (3), `RESIZE` (4), `ACTIVATE` (5), `DISPLAY_METRICS` (6), `EXEC_COMMAND` (7), `CLIPBOARD_SET` (8), `IME_COMMIT` (9), `IME_PREEDIT` (10), `IME_DELETE_SURROUNDING` (11), `CURSOR_SHAPE` (12), `WINDOW_ICON` (13), `DND_DROP` (14), `DND_OUT` (15), `POINTER_LOCK` (16).
- **Input (`CRNP`):**
  - `INPUT_KEY` (1, `INPUT_KEY_HAS_MODS` + `SHIFT`/`LOCK`/`CTRL`/`ALT`/`NUM`/`SUPER`), `INPUT_PTR_MOTION` (2), `INPUT_PTR_BUTTON` (3, incl. `INPUT_BTN_TAP`), `INPUT_PTR_AXIS` (4, `INPUT_AXIS_FIXED256`, `INPUT_AXIS_DEFER_FRAME`), `INPUT_PTR_LEAVE` (13), `INPUT_PTR_REL_MOTION` (20).
  - `INPUT_TOUCH_*` (5..9), `INPUT_PINCH_*` (10..12), `INPUT_TABLET_PROXIMITY_IN`/`OUT` (14..15), `INPUT_TABLET_DOWN`/`UP`/`MOTION`/`BUTTON` (16..19).
- **Present (`CRDB` / `CRTR`):**
  - `PresentHello` (16 B, explicit `window_token`, optional `PRESENT_HELLO_SWAPCHAIN`).
  - `PresentMeta` (28 B): `PRESENT_FMT_SWAPCHAIN` (count=3; optional `BGRA_PASSTHROUGH`/`SLOT_DAMAGE`/`AHB_ZERO_COPY`) or `PRESENT_FMT_RGBA8888` (count=1).
  - `PresentFrame` (4 B: `'F'`, slot, flags `HAS_FENCE`/`SETTLED`/`BGRA`/`OPAQUE`/`HAS_DAMAGE`/`GPU_RES`), optional acquire fence, and 32 B `PresentDamage`/`PresentGpuRef` in the 64 B slot trailer (resize generation tags on zero-copy slots).
  - `PresentRelease` (4 B: `'R'`, slot, flags + optional release fence or `PRESENT_REL_UNUSABLE`). `MEMFD` uses 64 B `PresentTrailer` (`CRTR`) + 1 B `PRESENT_ACK`.
- **USB / Block (`CRUS` / `CRBK`):** `USB_OP_LIST`..`BULK_IO` (1..5); `OPEN` (2), `CLOSE` (3), `CONTROL` (4), and `BULK_IO` (5) forward payloads to `on_usb_request`. Block ops: `UBLK_OP_INFO`..`WRITE` (1..3).
- **GPU (`CRGS` / `CR3D`):**
  - Opcodes 1..10: `PING` (1), `GET_PARAM` (2, `GPU_PARAM_EXECBUFFER_CAPS`=5 returning `AHB_SYNC`/`VK_CLEAR`/`VK_BLIT`/`VK_GRAPHICS`/`VK_COMPUTE`/`VENUS_VTEST`), `GET_CAPS` (3, reports `turnip=kgsl_ready|disabled`, `execbuffer=vk_3d+ahb_sync|ahb_sync`, `venus_vtest=ready|unavailable`), `CONTEXT_INIT` (4), `RESOURCE_CREATE_3D` (5), `RESOURCE_CREATE_BLOB` (6), `RESOURCE_UNREF` (7), `RESOURCE_INFO` (8), `EXPORT_BLOB` (9), `IMPORT_FD` (10).
  - Opcodes 11..16: `EXECBUFFER` (11), `TRANSFER_TO_HOST` (12), `TRANSFER_FROM_HOST` (13), `WAIT` (14), `EXPORT_AHB` (15), `IMPORT_AHB` (16).
  - `CR3D` structs: `Cr3dBatchHdr` (16 B), `Cr3dCmdHdr` (8 B), `CLEAR` (36 B), `BLIT` (44 B), `CREATE_SHADER` (12 B + SPIR-V), `DESTROY_SHADER` (4 B), `DRAW` (116 B), `DISPATCH_COMPUTE` (40 B).
  - Flags & statuses: `EXPORT_TOKEN` (1), `RELEASE_TOKEN` (2), `DAMAGE_RECT` (4), `RETURN_FENCE` (8), `CARACAL_DMABUF_MOD_VENDOR`; `GPU_STATUS_OK`..`ERR_UNSUPPORTED` (0..3).
- **Elevation (`CREV`):** Spawns `caracal-tracebox -0 --landlock-profile admin` with sanitized env, forwards `SIGINT`/`SIGTERM`/`SIGHUP`, and kills orphaned children on disconnect.

## Design Differences

1. **Explicit `window_token` on `present.sock`:** Avoids mis-paired surfaces during rapid opens or crashes.
2. **Directory split (`session/` vs `caps/`):** Isolates control/input/present planes from per-app capability bridges.
3. **Static header assertions:** Every framed struct enforces compile-time `size_of::<T>()` and runtime `magic`/`version`/`payload_len` checks before allocation.

## Versioning Policy

- Additive messages or optional flags stay within `PROTO_VERSION = 1` (ignored only when marked optional).
- Breaking struct changes bump `PROTO_VERSION` and fail the handshake explicitly.
- `caracal-compositor --version-json` reports `protoVersion`, `minProtoVersion`, `maxProtoVersion`, and `abi` on startup.
