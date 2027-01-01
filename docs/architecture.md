# Caracal Architecture

Caracal runs unmodified Debian 13 (`trixie/slim`) desktop apps inside an Android `untrusted_app` sandbox on Android 14 (API 34+) phones, tablets, and desktop modes. The default configuration needs no root, custom ROM, or OEM SELinux changes.

## 1. Stock Android Constraints

| Stock Android 14+ constraint | Caracal approach |
| --- | --- |
| No `INSTALL_PACKAGES` | Distributes directly via F-Droid and GitHub Releases. |
| No `vendor_sepolicy.cil` access to `/dev/dri/renderD128` | Probes direct Turnip KGSL on verified Adreno 6xx/7xx; defaults everywhere else to isolated `:gpu` Venus `vtest` and pure-Rust `CRGS`/`CR3D` over `AF_UNIX` + `AHardwareBuffer`. |
| No pre-granted `SYSTEM_ALERT_WINDOW` | Renders windows as standard `Activity` tasks; requests overlay permission only for background-launch relief or the Dev HUD. |
| 32-child Phantom Process Monitor cap | Isolates apps in `:slot_0..15`, detects active monitoring on `ON_RESUME` (`PhantomProcessDetector`), links to Developer Options, and offers optional Shizuku relief (`backend-shizuku`). |
| No `proc_mem.force_override=ptrace` | Tries `process_vm_readv`/`process_vm_writev` first, falling back to `PTRACE_PEEKDATA`/`PTRACE_POKEDATA`. |
| Varying Landlock ABI (5.15/6.1/6.18 kernels) | Probes `landlock_abi()` at runtime and applies ABI v1–v5 rulesets (`REFER`, `TRUNCATE`, TCP deny for `--no-net`, `IOCTL_DEV` on v5) with separate `:ro` and `:rw` rules. |
| Slow regional Debian mirrors | Ships mirror presets (`DebianMirrorConfig`, `MirrorSettingsActivity`) for Official Debian, TUNA, USTC, Aliyun, BFSU, Tencent Cloud, NJU, or custom Deb822 URIs with latency probing. |
| Optional elevated file & Bridge APK permissions | Defaults to Zero-Install Mode (`documentLaunchMode="always"`, `setLaunchBounds()`, `TaskDescription`, `ShortcutManager`) + SAF. Optional `REQUEST_INSTALL_PACKAGES` and `MANAGE_EXTERNAL_STORAGE` are user-granted. |
| Slow on-device compilation | Bundles verified pure-Rust helpers, offline MIT-only Mesa `25.0.0` packs (`assets/mesa/<arch>/mesa-pack.tgz`), and `virglrenderer 1.1.1` servers (`libcaracal_virgl_{server,render_server}.so`). |

## 2. System Architecture

```mermaid
flowchart TB
    subgraph Host["Android 14+ Host (untrusted_app, Kotlin src/main/kotlin)"]
        Hub["MainActivity (Compose Material 3 Adaptive UI, Themes, Localization, Store, Mirrors, Permissions, Settings)"]
        Diag["DiagnosticsActivity, LicensesActivity, MirrorSettingsActivity & PortalFileChooserActivity (non-exported)"]
        Win["CaracalWindowActivity (documentLaunchMode=always, freeform / DeX)"]
        BridgeOpt["Optional Bridge APKs (bridge-template EC v2 signer)"]
        HostSvc["CaracalHostService (FGS, libcaracal_host.so broker, ProcTelemetryUpdater, session/ & caps/)"]
        GpuSvc["CaracalGpuService (:gpu, libcaracal_gpu.so CRGS/CR3D + virglrenderer Venus vtest + Turnip probe)"]
        Slots["CaracalSlot0..15Service (:slot_0..15, OOM priority + crash isolation)"]
        Bridges["CaracalDocumentsProvider / DesktopBridgeSync / Print / AAudio / Camera2 / ScreencastService / UsbManager"]
    end

    subgraph Backends["RuntimeBackend Interface (backend-api)"]
        T0["Tier 0: TraceboxBackend (default: ptrace + seccomp + static-PIE loader)"]
        T1["Tier 1: ShizukuBackend (optional: phantom cap + silent bridge install)"]
        T2["Tier 2: AvfBackend (optional: AVF Linux Terminal via vsock)"]
        T3["Tier 3: RootNsBackend (optional: clone namespaces / chroot)"]
    end

    subgraph Guest["Debian 13 (trixie/slim) Userspace"]
        Comp["caracal-compositor (pure-Rust Wayland + extensions + XWayland + quirks + IME + clipboard)"]
        Sudo["caracal-sudo (static musl sudo -> elevate.sock)"]
        Daemons["Shared D-Bus / caracal-xdg-portal / PulseAudio / caracal-audio-fwd / portals"]
        Apps["Linux Desktop Apps (Qt/KDE, Wayland-native, Electron/Chromium, X11, CLI)"]
    end

    Hub --> HostSvc
    Win <--> HostSvc
    BridgeOpt -.->|"Binder (constant-time cert digest check)"| HostSvc
    HostSvc --> Bridges
    HostSvc --> Slots
    Slots --> T0
    T1 -.-> T0
    Slots -.-> T2
    Slots -.-> T3
    T0 --> Comp
    T0 --> Apps
    T2 -.-> Apps
    T3 -.-> Comp
    HostSvc <-->|"AF_UNIX run/session/ (0700/0600, SO_PEERCRED)"| Comp
    HostSvc <-->|"AF_UNIX run/session/audio_*.sock"| Daemons
    HostSvc <-->|"AF_UNIX run/caps/<sock> (per-app: gpu, portal; opt-in camera, usb, elevate)"| Apps
    HostSvc <-->|"AF_UNIX run/caps/elevate.sock (CREV + SCM_RIGHTS)"| Sudo
    GpuSvc <-->|"AF_UNIX run/caps/gpu.sock + caps/venus.sock + SCM_RIGHTS"| Apps
    Apps --> Sudo
    Apps --> Daemons

    classDef host fill:#1E3A5F,stroke:#60A5FA,stroke-width:1.5px,color:#F8FAFC
    classDef rust fill:#7C2D12,stroke:#FB923C,stroke-width:1.5px,color:#FFF7ED
    classDef gpu fill:#4C1D95,stroke:#C084FC,stroke-width:1.5px,color:#FAF5FF
    classDef guest fill:#115E59,stroke:#2DD4BF,stroke-width:1.5px,color:#F0FDFA
    classDef accent fill:#78350F,stroke:#FBBF24,stroke-width:1.5px,color:#FFFBEB

    class Hub,Diag,Win,BridgeOpt,HostSvc,Slots,Bridges host
    class GpuSvc gpu
    class T0,Comp,Sudo rust
    class T1,T2,T3 accent
    class Daemons,Apps guest

    style Host fill:#172554,stroke:#60A5FA,stroke-width:2px,color:#DBEAFE
    style Backends fill:#431407,stroke:#E87435,stroke-width:2px,color:#FFEDD5
    style Guest fill:#042F2E,stroke:#14B8A6,stroke-width:2px,color:#CCFBF1
```

### Pluggable `RuntimeBackend` Tiers

```kotlin
interface RuntimeBackend {
    val tier: BackendTier // TRACEBOX, SHIZUKU, AVF, ROOT_NS
    suspend fun probeCapabilities(): BackendCapabilities
    suspend fun provision(rootfs: RootfsSpec, onProgress: (SetupStage, Float) -> Unit)
    suspend fun spawnProcess(spec: SpawnSpec, slotId: Int): GuestProcessHandle
    suspend fun attachBindMount(hostPath: String, guestPath: String, readOnly: Boolean)
    suspend fun detachBindMount(guestPath: String)
    suspend fun shutdown(timeoutMs: Long)
}
```

| Tier | Module / Backend | Privileges | Purpose |
| --- | --- | --- | --- |
| Tier 0 (default) | `backend-tracebox` (`TraceboxBackend`) | None (`untrusted_app`) | Runs glibc Debian 13 binaries on the host kernel via `ptrace`, `seccomp`, Landlock, and a static-PIE loader. |
| Tier 1 (optional) | `backend-shizuku` (`ShizukuBackend`) | Shizuku / Wireless ADB | Keeps Tier 0 execution; lifts `max_phantom_processes` and enables silent Bridge APK updates. |
| Tier 2 (optional) | `backend-avf` (`AvfBackend`) | Android AVF (API 35+) | Runs a Debian VM over `vsock` for Docker/KVM workloads and hypervisor isolation. |
| Tier 3 (optional) | `backend-root` (`RootNsBackend`) | Root / custom ROM | Uses real `clone(CLONE_NEWNS|CLONE_NEWPID|CLONE_NEWUSER)` namespaces with zero `ptrace` overhead. |

## 3. Tier 0 Execution Engine (`caracal-tracebox` & `caracal-loader`)

Android 10+ SELinux blocks `untrusted_app` from calling `execve()` on writable files under `app_data_file`. Caracal splits execution between `nativeLibraryDir` (executable) and `app_data_file` (writable rootfs):

| Component | Crate / Location | Role |
| --- | --- | --- |
| `libcaracal_tracebox.so` | `crates/caracal-tracebox` (`nativeLibraryDir`) | Pure-Rust `ptrace(PTRACE_SEIZE)` + `seccomp-BPF` + Landlock supervisor. |
| `libcaracal_loader.so` | `crates/caracal-loader` (`nativeLibraryDir`) | `#![no_std]` static-PIE ELF loader with zero `DT_NEEDED` (`x86_64`, `aarch64`). |
| `libcaracal_shim.so` | `crates/caracal-shim` (optional host lib) | Optional `#![no_std]` `MIT OR Apache-2.0` `cdylib` (zero `libgcc_s.so.1`); no longer bundled or `LD_PRELOAD`ed. |
| `CaracalSlot0..15Service` | `android/app` (`:slot_0..15`) | Isolated Binder services (`TRANSACT_LAUNCH_PROCESS`, `IS_RUNNING`, `STOP_PROCESS`) with `DeathRecipient` cleanup and crash counting in `SlotManager`. |

Key `caracal-tracebox` behaviors:

- **Targeted `PTRACE_O_TRACESECCOMP` traps:** Intercepts path syscalls (incl. `mknodat`/`mknod`, `fchdir`, `*xattr`), `execve`/`execveat` (`MAX_EXEC_ARGS=4096`, `MAX_EXEC_SCRATCH=256 KiB`), `bind`/`connect`, virtual credential calls, SysV IPC, `SCM_CREDENTIALS`, 6 `/dev/video0` `VIDIOC_*` ioctls, and file-backed `--anon-exec` `mmap`. Returns `-ENOSYS` for `clone3`, `close_range`, and `openat2`.
- **Zero `LD_PRELOAD` in guest apps:** Emulates SysV IPC (`shm*`/`sem*`, including atomic `sem_otime`/`sem_ctime` in `SemFileState` for `IPC_STAT`), `SCM_CREDENTIALS` (`sendmsg`/`recvmsg`), and `/dev/video0` via a kernel FIFO + pump thread (`v4l2.rs`) directly inside the tracer.
- **Virtual credentials & performance:** Generalizes `-0` into `VirtCred` (`--uid`, `--gid`, `--groups`) with virtual DAC `-EACCES`, caches per-PID `cwd`, and classifies `SYS_fstat` ownership with zero allocations.
- **Landlock, late binds & SIGSYS:** Supports `-b host:guest:ro` / `--ro-bind`, `--no-net`, ABI v1–v5 profiles (`--landlock-profile=none|user|compositor|admin`), `CRLB` late binds (`BIND_FLAG_READONLY` -> `-EROFS`), `x86_64`/`aarch64` `SIGSYS` rewriting (preserving `sigsys_restore_regs`), panic-free `EPIPE`-safe logging, and hardened `ShmatOpenSeccomp` teardown.
- **SELinux probe short-circuiting:** Blocks denied probes of `/dev/block*`, `/sys/dev/block*`, `/sys/class/net*`, `/sys/devices/virtual/net*`, `/sys/firmware/acpi*`, `dm-*`, `/proc/cgroups`, `/proc/sys/net*`, `/proc/sys/fs/{pipe-max-size,binfmt_misc*}`, `/proc/sys/vm/mmap_min_addr`, and `/proc/sys/kernel/{osrelease,arch}`.
- **Known `AF_NETLINK` limit:** Stock Android seccomp/SELinux blocks `AF_NETLINK`, so Node.js tools that unconditionally call `os.networkInterfaces()` (such as `http-server`) hit `EPROTONOSUPPORT`. Direct `node:http` servers work normally.

In `caracal-loader`, redirected `execve`/`execveat` calls reserve the `PT_LOAD` span, apply segment protections via merged boundary spans (`prot_spans.rs`, safe for 4 KB-aligned binaries on 16 KB kernels, zero GOT calls), build `auxv`, and jump to the guest dynamic linker. `crates/caracal-tracebox/src/mem_io.rs` tries `process_vm_readv`/`process_vm_writev` first and falls back to `PTRACE_PEEKDATA`/`PTRACE_POKEDATA` when denied (`EPERM`/`ENOSYS`).

## 4. GPU Hardware Acceleration & Zero-Copy Presentation

Caracal keeps hardware acceleration self-contained on stock Android 14+ devices where OEM SELinux blocks `/dev/dri/*`. It combines driver auto-probing (`GpuDriverPolicy`, `turnip.rs`), an isolated `:gpu` process hosting MIT-only `virglrenderer` Venus `vtest` and a pure-Rust `CRGS`/`CR3D` Vulkan executor, and a zero-copy `AHardwareBuffer` swapchain.

### 4.1 Acceleration Tiers

| Tier | Selection & Module | Guest Driver / ICD | Host Execution & Fallback |
| --- | --- | --- | --- |
| **Auto (default)** | `GpuDriverPreference.AUTO` (`GpuDriverPolicy.kt`, `turnip.rs`) | `freedreno_icd.json` when KGSL is ready, else `virtio_icd.json` | Probes Adreno 6xx/7xx + `O_RDWR` `/dev/kgsl-3d0`; falls back to `:gpu` Venus `vtest` if denied, non-Qualcomm, or blocked by `policy_disable_turnip`. |
| **Turnip KGSL** | Adreno 6xx/7xx (`vendor=0x5143`, `devid=0x06xx`/`0x07xx`) | Mesa `25.0.0` Turnip (`-Dfreedreno-kmds=kgsl`) + Zink | Direct `/dev/kgsl-3d0` bind mount with zero IPC hop. Untested on physical Adreno hardware; locked off when `turnip=disabled` or `policy_disable_turnip` is set. |
| **Venus `vtest`** | Mali, Xclipse, Adreno fallback, Intel, AMD | Mesa `25.0.0` Venus (`virtio_icd.json`) + Zink over `caps/venus.sock` | Runs in `:gpu` via `libcaracal_virgl_server.so` (`--no-fork --multi-clients --no-virgl --venus`) and `libcaracal_virgl_render_server.so` backed by stock Vulkan + `AHardwareBuffer`. |
| **`CRGS`/`CR3D` executor** | `caracal-gpu` (`server.rs`, `vk_exec.rs`) over `caps/gpu.sock` | `caracal-gpu-probe` & compositor `zwp_linux_dmabuf_v1` | Dynamic Vulkan 1.0/1.1 clear, blit, graphics, and compute with cached pipelines/layouts/staging plus `AHardwareBuffer` export/import (`execbuffer=vk_3d+ahb_sync`). |
| **GLES 3.0 & software** | Init failure, missing ICDs, `:gpu` crash, or forced software | Mesa `softpipe` / `pixman` | GLES 3.0 presenter (partial upload + shader CAS) or software rendering; adds `--disable-gpu --disable-gpu-compositing` for Chromium/Electron/QtWebEngine and `-shm` for Xwayland. |

Settings (`RuntimeBackendCard`) lets users choose **Auto**, **Venus**, or **Turnip**. When `turnip.rs` detects Qualcomm `0x5143`, Adreno 6xx/7xx, and `open("/dev/kgsl-3d0", O_RDWR | O_CLOEXEC)` succeeds, `:gpu` reports `turnip=kgsl_ready`; otherwise it reports `turnip=disabled` and resolves to Venus.

### 4.2 End-to-End GPU Acceleration Architecture

```mermaid
flowchart TB
    subgraph Guest["Debian 13 Guest Sandbox (caracal uid 1000)"]
        Apps["Linux Desktop Apps (Vulkan / OpenGL via Zink / Wayland / XWayland)"]
        MesaPack["Bundled MIT Mesa 25.0.0 (/usr/local/lib/caracal/mesa: freedreno_icd.json, virtio_icd.json, zink_dri.so, softpipe)"]
        Comp["caracal-compositor (Wayland + zwp_linux_dmabuf_v1 + XWayland)"]
        Apps --> MesaPack
    end

    subgraph FastPath["Snapdragon Adreno Fast Path (Auto when kgsl_ready)"]
        Kgsl["/dev/kgsl-3d0 (conditional bind; blocked by policy_disable_turnip)"]
    end

    subgraph GpuProc["Isolated :gpu Process (CaracalGpuService + IBinder.DeathRecipient)"]
        VirglSrv["libcaracal_virgl_server.so (--no-fork --multi-clients --no-virgl --venus + crash watchdog 5/60s)"]
        RenderSrv["libcaracal_virgl_render_server.so + libcaracal_ahb_gbm.a (AHB DMA-BUF shim)"]
        GfxSrv["libcaracal_gpu.so (CRGS 16-op + cached CR3D vk_exec.rs + turnip.rs probe)"]
        HostVK["Android Stock Vulkan Driver + AHardwareBuffer"]
        VirglSrv --> RenderSrv
        RenderSrv --> HostVK
        GfxSrv --> HostVK
    end

    subgraph Present["CaracalHostService (present.sock)"]
        AHB["Preferred: 3-slot zero-copy AHardwareBuffer (ASurfaceControl / EGLImageKHR) + sync_file + partial damage"]
        Upscale["Optional: LiteRT 2.5.0 QuickSRNetSmall upscaler"]
        MEMFD["Fallback: GLES 3.0 presenter / MEMFD + 64 B CRTR rw-lock trailer"]
    end

    SF["SurfaceFlinger (CaracalWindowActivity / CaracalSurfaceView)"]
    SW["Software fallback: softpipe / pixman"]

    MesaPack -.->|"Turnip KGSL (zero IPC hop)"| Kgsl
    MesaPack -->|"caps/venus.sock (0600, VN_DEBUG=vtest, VN_PERF=no_*_feedback)"| VirglSrv
    Apps -->|"caps/gpu.sock (0600, CRGS/CR3D + SCM_RIGHTS dma-buf/sync_file)"| GfxSrv
    Comp -->|"render straight to slot fd or PresentGpuRef"| AHB
    GfxSrv -.->|"Driver crash restarts :gpu only"| SW
    AHB --> Upscale
    Upscale --> SF
    AHB --> SF
    Comp -->|"damaged-box fallback on FLAG_UNUSABLE"| MEMFD
    MEMFD --> SF

    classDef host fill:#1E3A5F,stroke:#60A5FA,stroke-width:1.5px,color:#F8FAFC
    classDef rust fill:#7C2D12,stroke:#FB923C,stroke-width:1.5px,color:#FFF7ED
    classDef gpu fill:#4C1D95,stroke:#C084FC,stroke-width:1.5px,color:#FAF5FF
    classDef ok fill:#14532D,stroke:#4ADE80,stroke-width:1.5px,color:#F0FDFA
    classDef accent fill:#78350F,stroke:#FBBF24,stroke-width:1.5px,color:#FFFBEB
    classDef decision fill:#334155,stroke:#94A3B8,stroke-width:1.5px,color:#F8FAFC

    class Apps,MesaPack,Comp rust
    class Kgsl ok
    class VirglSrv,RenderSrv,GfxSrv,HostVK gpu
    class AHB ok
    class Upscale,MEMFD accent
    class SF host
    class SW decision

    style Guest fill:#042F2E,stroke:#14B8A6,stroke-width:2px,color:#CCFBF1
    style FastPath fill:#14532D,stroke:#4ADE80,stroke-width:2px,color:#DCFCE7
    style GpuProc fill:#2E1065,stroke:#A855F7,stroke-width:2px,color:#F3E8FF
    style Present fill:#172554,stroke:#60A5FA,stroke-width:2px,color:#DBEAFE
```

### 4.3 Venus `vtest`, AHB DMA-BUF Shim & Mesa `25.0.0` Packs

Mobile Vulkan drivers such as Pixel 8 `Mali-G715 MC7` often advertise `VK_EXT_external_memory_dma_buf` **import** without **export**. Upstream `virglrenderer 1.1.1` then allocates via `minigbm` (`gbm_bo_create` -> `gbm_bo_get_fd` -> `vkAllocateMemory` import).

- **`virglrenderer 1.1.1` + AHB shim (`prebuilts/build-virglrenderer.sh`):**
  - Builds a static MIT-only cross-sysroot (`libdrm 2.4.124`, `libepoxy 1.5.10`, NDK `vulkan.pc`) plus `libcaracal_ahb_gbm.a` backed by `AHardwareBuffer_allocate(AHARDWAREBUFFER_FORMAT_BLOB)` and `AHardwareBuffer_getNativeHandle()` (`fcntl(F_DUPFD_CLOEXEC)`).
  - Configured with `-Dplatforms=[] -Dminigbm_allocation=true -Dvenus=true -Drender-server-worker=thread -Dvideo=false`, linking only Android system libs (`libandroid.so`, `libvulkan.so`, `liblog.so`, `libm.so`, `libdl.so`, `libc.so`), zero `libLLVM`, and >= 16 KB `PT_LOAD` alignment.
  - Supervised in `:gpu` by `crates/caracal-gpu/src/venus_vtest.rs` (`--no-fork --multi-clients --no-virgl --venus --socket-path <caps>/venus.sock`, `0600`, `RENDER_SERVER_EXEC_PATH` pointing to `libcaracal_virgl_render_server.so`). Restarts are capped at 5 per 60 seconds.
- **Guest environment (`MesaPackManager.resolveMesaGpuEnv`):**
  - Sets `VK_ICD_FILENAMES`, `LIBGL_DRIVERS_PATH`, `__EGL_VENDOR_LIBRARY_DIRS`, `GALLIUM_DRIVER=zink`, `MESA_LOADER_DRIVER_OVERRIDE=zink`, and `CARACAL_MESA_LIB_DIR`.
  - On Venus paths, sets `VTEST_SOCKET_NAME=/run/caracal-host/caps/venus.sock`, `VN_DEBUG=vtest`, and `VN_PERF=no_fence_feedback,no_event_feedback,no_query_feedback` to avoid cache-coherency stalls on non-I/O-coherent mobile GPUs.
- **Bundled Mesa `25.0.0` (`prebuilts/build-mesa.sh`, `prebuilts/stage-apk-gpu-packs.sh`):**
  - Built with `-Dllvm=disabled -Dvideo-codecs= -Dlibdir=lib -Dgallium-drivers=zink,softpipe -Dvulkan-drivers=virtio,freedreno` (plus `-Dfreedreno-kmds=kgsl` on `arm64`), zero `libLLVM`, and canonical ICD symlinks.
  - Cross-builds `x86_64 -> arm64` inside `linux/amd64` `debian:trixie-slim` without QEMU, staging uncompressed `assets/mesa/<arch>/mesa-pack.tgz`. `scripts/prune-split-apk-assets.py` removes opposite-arch packs from split APKs.
  - `BundledMesaPackInstaller.syncIfApplicable` syncs packs offline on startup while keeping user-installed custom packs.
- **Pixel 8 verification (`Android 17` / API 37, `Mali-G715 MC7`):**
  - `./scripts/test-gpu-venus-device.sh`: `mesa_pack=bundled`, `libcaracal_virgl_{server,render_server}.so=present`, `execbuffer=vk_3d+ahb_sync`, `venus_vtest=ready`, `selinux_avc_caracal=clean`.
  - `vulkaninfo --summary`: `Virtio-GPU Venus (Mali-G715 MC7)`, `driverName=venus`, `driverInfo=Mesa 25.0.0`, `apiVersion=1.3.269`.
  - `eglinfo -p surfaceless -B`: `zink Vulkan 1.3(Virtio-GPU Venus (Mali-G715 MC7) (MESA_VENUS))` (`OpenGL 3.2 Core/Compat`, `OpenGL ES 2.0`) with zero `virgl_server` errors.

### 4.4 `CRGS`/`CR3D` Executor & Swapchain Presentation

`crates/caracal-gpu/src/vk_exec.rs` executes framed `CR3D` batches over `caps/gpu.sock` (`CRGS`, 16 opcodes) directly on Android's dynamic Vulkan 1.0/1.1 loader. It supports clears, blits, SPIR-V graphics, and 2-SSBO compute dispatches with cached pipelines and staging buffers. Transfers use mmap scatter-gather, `EXPORT_AHB`/`IMPORT_AHB`, native `sync_file` fences, and optional LiteRT `2.5.0` upscaling.

```mermaid
sequenceDiagram
    participant Comp as caracal-compositor
    participant Host as CaracalHostService
    participant SF as SurfaceFlinger

    Comp->>Host: Connect present.sock + PresentHello (window_token)
    Host->>Host: Allocate 3-slot swapchain (PRESENT_FMT_SWAPCHAIN, optional BGRA / SLOT_DAMAGE / AHB_ZERO_COPY)
    Host->>Comp: PresentMeta (28 B, count=3) + 3 fds (SCM_RIGHTS)
    alt Swapchain import succeeds on all 3 slots
        loop Each frame (preserved across resize via generation tags)
            Comp->>Comp: Acquire slot + wait release fence
            Comp->>Comp: Render directly or submit zero-copy AHB token (PresentGpuRef)
            Comp->>Host: PresentFrame ('F', slot, flags + optional acquire fence & PresentDamage/PresentGpuRef)
            Host->>SF: Present buffer (ASurfaceControl / EGLImageKHR or GLES) + release tracking
            SF-->>Host: Release slot + optional release fence fd
            Host->>Comp: PresentRelease ('R', slot, optional release fence fd)
        end
    else Import fails or swapchain disabled
        Comp->>Host: PresentRelease (PRESENT_REL_UNUSABLE)
        Host->>Host: memfd_create (stride*height aligned to 64 B + 64 B CRTR trailer)
        Host->>Comp: PresentMeta (count=1, PRESENT_FMT_RGBA8888) + 1 memfd fd
        loop Each frame
            Comp->>Comp: Update buffer under CRTR rw-lock writer bit
            Comp->>Host: ACK (1 byte, non-blocking)
            Host->>SF: ANativeWindow_lock, copy under reader count, unlockAndPost
        end
    end
```

The 64-byte `MEMFD` trailer (`PresentTrailer` / `CRTR`) uses a 3-phase bounded rw-lock (1,024 CPU-relax spins, 16 `sched_yield()` calls, then 250 us `nanosleep()` retries up to a 100 ms force-take deadline) so a dead peer cannot stall the compositor.

## 5. Multi-Window, Input, and Desktop Integration

- **Zero-Install Mode (default):** `CaracalWindowActivity` sets `documentLaunchMode="always"`, `resizeableActivity="true"`, full `configChanges`, and default `<layout>` bounds (`960dp` x `640dp`). `setLaunchBounds()` places freeform windows on Android Desktop Mode and Samsung DeX; `TaskDescription` and `ShortcutHelper` manage titles, icons, and shortcuts.
- **Bridge APK Mode (optional):** `android/bridge-template/` provides `BridgeApkBuilder`, pure-Kotlin APK Signature Scheme v2 signing (`ApkSchemeV2Signer`, ECDSA-SHA256 `secp256r1`), and constant-time digest verification (`BridgeCallerVerifier`). `:app` no longer carries an unused dependency on `:bridge-template`.
- **Pure-Rust compositor (`crates/caracal-compositor/`):**
  - Zero runtime dependencies on `libwayland-*`, `libpixman-*`, or `libffi` (enforced by `scripts/test-local.sh`).
  - Exposes `--version-json`, panic-free `EPIPE`-safe logging, `O_NONBLOCK` 5s clipboard pipe timeouts, and client-scoped `wl_pointer` `leave`/`enter` transitions across multi-window clients via `leave_pointer_surface()` (keeping `ptr_target_win` synced with `ptr_entered`).
  - Implements `xdg_popup`/`xdg_positioner`, `xdg_toplevel` (non-zero `Maximized`/`Fullscreen` configure guards), `zxdg_decoration_manager_v1`, `wp_viewporter`, fractional scaling, cursor shapes, non-blocking primary selection, relative pointer/constraints, `xdg_activation_v1`, `zwp_linux_dmabuf_v1`, `StartDrag` cancellation, and `present.sock` reconnects.
  - Bundles XWayland (`xwayland.rs`), per-app quirks (`quirks.rs`, including Qt6 LibreOffice), `CARACAL_XKB_LAYOUT`/`CARACAL_XKB_VARIANT` compilation via `setxkbmap` + `xkbcomp` with US QWERTY fallback (`keymap.rs`), bidirectional clipboard, IME, shared session D-Bus (`/run/user/1000/bus`), `caracal-xdg-portal` (`Settings`, `OpenURI`, `Notification`, `FileChooser`, `Print`, `ScreenCast` with `caracal-theme` sync), and `caracal-audio-fwd`.
- **Display scaling & input:** `CtrlDisplayMetrics` pushes size, scale, DPI, and refresh over `ctrl.sock`; `CTRL_WINDOW_ACTIVATE` syncs focus. Separate `input.sock` sends 36-byte `InputMsg` records (`InputEventMapper.kt`) for keys, pointer/hover leave, buttons, scroll axes, touch, stylus, relative motion, and pinch gestures.
- **IME:** `CaracalSurfaceView` forwards CJK preedit (`CTRL_IME_PREEDIT`) and `CTRL_IME_DELETE_SURROUNDING` to `zwp_text_input_v3`.
- **Adaptive UI & packaging:** Material 3 Adaptive UI (`targetSdk 37`, Kotlin `2.4.21`, R8-shrunk `arm64-v8a`, `x86_64`, and `universal` splits) with monotonic `deriveVersionCode` across `alpha`/`beta`/`rc`/stable tags (`v0.5.0` -> `50099`). Supports system/light/dark themes, 5 locales (`en`, `zh`, `zh-CN`, `zh-HK`, `zh-TW`), locale-derived `CARACAL_XKB_LAYOUT`, and compact touch quick-keys (`WindowQuickKeysBar.kt`, `StickyModifierController`).
- **ANR mitigation, migration & MDM:**
  - `UiProgressCoalescer`, `UiLogBatcher`, 100 ms `ResumableChunkedDownloader` callbacks, off-main shortcut/preflight/URI I/O, and memoized Compose scans prevent installation ANRs.
  - `SubsystemMigrator` uses exclusive `.migration.lock`, `runtimeDigest`, and compositor ABI checks; `ProcessExitDiagnostics` backs `AbnormalExitRecoveryCard`; `StoragePreflight` and `SubsystemRepairHelper` handle disk checks, `dpkg --configure -a` / `apt-get install -f`, and battery guidance.
  - `AppUpdateChecker` wires verified APK downloads into `SoftwareUpdatesCard`; `EnterprisePolicyManager` enforces `app_restrictions.xml`; `DiagnosticsActivity` routes through `BackendSelector` (`AVF`/`ROOT_NS` labeled as experimental Diagnostics tiers).
  - Settings include **Mirrors**, **Permissions & Capabilities**, **Shared Android Folders**, and **Runtime Backend** (with `Auto`/`Venus`/`Turnip` chips).

## 6. System Bridges & Catalog

| Bridge | Android host | Guest side | Notes |
| --- | --- | --- | --- |
| Files | `CaracalDocumentsProvider`, `SafMountManager`, `PortalFileChooserActivity` | Late binds (`CRLB`), `caracal-open-file`, `caracal-save-file` | Exposes `/home/caracal` as **Caracal Files** (never `/root`), reports quota via `StorageManager.getAllocatableBytes`, keeps temp/clip files `0600`, mounts SAF folders under `/mnt/android/<name>`. |
| Audio & mic | `audio_aaudio.rs` (`AAudio`) | PulseAudio (`caracal.pa`), `caracal-audio-fwd` | Unframed `s16le` 48 kHz stereo PCM (64 KiB ring buffer); suspends idle mic/sink. |
| Camera | `Camera2` (`CameraBridgeCapture`), `CaracalBridgeManager` | `caracal-tracebox/src/v4l2.rs` | Opt-in `camera.sock` + `CAMERA` permission; unlinked FIFO + pump thread with 6 `VIDIOC_*` traps; `YUV_420_888` -> `YUYV`/`NV12`/`I420` up to `1920x1080@30fps`; closes `Camera2` on EOF. |
| Screen share | `ScreencastService` (`MediaProjection` FGS) | `portal.sock` (`PORTAL_OP_SCREENCAST_*`) | Guarded behind foreground service and `MediaProjection` consent. |
| USB | `UsbManager`, `UsbBridgeHelper` | `usb.sock` (`CRUS` / `CRBK`) | Opt-in `usb.sock`; device listing, open/close, control/bulk I/O, and block RPC up to 1 MiB. |
| Printing | `CaracalBridgeManager`, `PortalPrintHelper` | `caracal-print` | Sends guest PDF jobs to Android `PrintManager`. |
| Notifications & secrets | `NotificationManager`, `SecretStore` (AES-256-GCM) | `caracal-notify`, `caracal-secret` | No plaintext secrets on disk (`filesDir/secrets.enc`). |
| XDG Portal | `CaracalBridgeManager`, `PortalFileChooserActivity`, `PortalPrintHelper`, `ScreencastService` | `caracal-xdg-portal` (`org.freedesktop.portal.Desktop`) | Bridges `Settings` (`caracal-theme`), `OpenURI`, `Notification`, `FileChooser`, `Print`, and `ScreenCast` to `caps/portal.sock`. |
| URLs & OAuth | `CaracalBridgeManager.parseAllowedWebUri` | `caracal-open-url` | Allows only `http://` and `https://` links. |
| Telemetry & fonts | `ProcTelemetryUpdater` | `64-caracal-cjk.conf`, `kdeglobals` | Writes live `/proc/{uptime,loadavg,stat}` into `files/run/proc` (`0644` inside `0700` app dir), bound `:ro` at `/run/caracal-host/proc`; ships CJK/emoji fallbacks and BreezeDark palette. |
| Catalog & `.deb` | `CatalogManager`, `AptPackagesResolver`, `ArchiveUrlResolver`, `DebInstallerActivity`, `RootfsSlotManager` | `caracal-apt`, `dpkg`, `npm`, `caracal-sudo` | Ed25519-verified 243-app catalog (`#apt:`, `npmPackage`, `archiveUrl` / `#jb:`), signed rootfs manifest, resumable downloads, OS slots (`files/home/caracal`), mirrors, and local `.deb` confirmation. |

## 7. Security Model Summary

See [docs/security.md](security.md) for the threat model, trust boundaries, socket modes (`0700`/`0600`), `SO_PEERCRED` checks, Landlock/seccomp confinement, cryptography, privacy controls, and optional permissions.

## 8. Repository Layout

```text
caracal/
├── Cargo.toml                  # Pure-Rust workspace (Apache-2.0, edition 2021)
├── crates/
│   ├── caracal-proto/          # Wire protocol, CR3D validator, layout asserts, RW-lock, SO_PEERCRED, SCM_RIGHTS, 25-mode fuzzer
│   ├── caracal-loader/         # #![no_std] static-PIE ELF loader (zero DT_NEEDED, x86_64 + aarch64)
│   ├── caracal-tracebox/       # ptrace + seccomp-BPF + Landlock + SIGSYS + --anon-exec + CRLB + V4L2 + SysV IPC + SCM_CREDENTIALS
│   ├── caracal-shim/           # Optional host-side #![no_std] MIT OR Apache-2.0 cdylib (zero libgcc_s.so.1)
│   ├── caracal-host/           # Android JNI cdylib (broker, GLES/SurfaceControl, AAudio, bridges)
│   ├── caracal-gpu/            # Isolated :gpu CRGS/CR3D Vulkan 3D executor, Venus vtest supervisor, AHB server + probe
│   ├── caracal-compositor/     # Pure-Rust Wayland compositor, XWayland, quirks, IME, clipboard, caracal-xdg-portal, caracal-audio-fwd, caracal-sudo
│   └── caracal-avf-agent/      # Static musl AVF vsock guest agent for Tier 2 backend-avf
├── android/                    # Gradle + Kotlin (src/main/kotlin), Spotless + zero-baseline Detekt
│   ├── core-protocol/          # JNI/Kotlin bindings for caracal-proto + Ed25519SignatureVerifier
│   ├── backend-api/            # RuntimeBackend interface + capability probing
│   ├── backend-tracebox/       # Tier 0 TraceboxBackend, RootfsProvisioner, RootfsManifest, ResumableChunkedDownloader, RootfsSlotManager
│   ├── backend-shizuku/        # Tier 1 optional Shizuku / Wireless ADB backend
│   ├── backend-avf/            # Tier 2 optional AVF Linux Terminal vsock backend
│   ├── backend-root/           # Tier 3 optional root clone-namespace backend
│   ├── gpu-host/               # :gpu isolated CaracalGpuService + JNI bindings
│   ├── bridge-template/        # Optional Bridge APK builder, EC v2 signer, constant-time verifier
│   └── app/                    # Compose/Android UI, :slot_0..15, bridges, catalog
├── catalog/                    # Ed25519-signed catalog.json, catalog.sig, pubkey.ed25519, schema.json, verify-catalog.sh
├── prebuilts/                  # build-mesa.sh, build-virglrenderer.sh, stage-apk-gpu-packs.sh, build-rootfs.sh, generate-rootfs-manifest.py, verify-rootfs-manifest.sh
├── guest-overlay/              # Debian 13 scripts, portal service, fonts, BreezeDark kdeglobals, PulseAudio, policy-rc.d
├── scripts/                    # build-native.sh, build-guest-arm64.sh, test-*.sh, run-showcase.sh, prune-split-apk-assets.py, check-*.sh, generate-*.sh
└── docs/                       # app-ui-prototype.html, linux-subsystem-update-and-users.md, architecture.md, protocol.md, security.md, commercial-readiness.md, security-audit-scope.md
```
