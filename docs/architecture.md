# Caracal Architecture

Caracal runs unmodified Debian 13 (`trixie/slim`) desktop applications inside a normal Android `untrusted_app` sandbox from Android 14 (API 34+) tablets and desktop modes. No root, custom ROM, or proprietary OS hooks are required in the default configuration.

## 1. Design constraints and stock Android gaps

| Constraint on stock Android 14+ | Caracal design |
| --- | --- |
| No privileged updater (`INSTALL_PACKAGES`) | Distribute directly via F-Droid or GitHub Releases. |
| No OEM `vendor_sepolicy.cil` access to `/dev/dri/renderD128` | Performance-first GPU acceleration: auto-probe direct Turnip KGSL on verified Snapdragon Adreno 6xx/7xx (`/dev/kgsl-3d0`), defaulting everywhere else to isolated `:gpu` Venus `vtest` (MIT-only `virglrenderer 1.1.1` + Android NDK `AHardwareBuffer` DMA-BUF shim) and pure-Rust `CRGS`/`CR3D` Vulkan 3D execution over `AF_UNIX` + `AHardwareBuffer`. |
| No pre-granted `SYSTEM_ALERT_WINDOW` | Core windows are standard `Activity` tasks; request `SYSTEM_ALERT_WINDOW` only for optional background-launch relief or the Dev HUD overlay. |
| Phantom Process Monitor defaults to 32 child processes | Isolate apps into `:slot_0..15` services, detect active/default monitoring via `PhantomProcessDetector` (refreshing live on `ON_RESUME`), guide users to **Developer Options > Disable child process restrictions**, and offer optional Shizuku/Wireless ADB relief (`backend-shizuku`). |
| No `proc_mem.force_override=ptrace` kernel cmdline | Use `process_vm_readv`/`process_vm_writev` first; fall back automatically to `PTRACE_PEEKDATA`/`PTRACE_POKEDATA` when denied by vendor kernels. |
| Varying kernel Landlock ABI across OEM 5.15/6.1/6.18 kernels | Probe Landlock ABI at runtime (`landlock_abi()`) and apply ABI-v1–v5 rulesets (`REFER`, `TRUNCATE`, `NET` TCP deny for `--no-net`, `IOCTL_DEV` on v5) with separate `:ro` and `:rw` bind rules (graceful downgrade when ABI is unavailable). |
| Slow or unreachable Debian mirrors on regional networks | Provide configurable APT and rootfs mirror presets (`DebianMirrorConfig` + `MirrorSettingsActivity`): Official Debian, Tsinghua TUNA, USTC, Aliyun, BFSU, Tencent Cloud, NJU, or custom Deb822 URIs with live latency probing. |
| Optional elevated file & Bridge APK permissions | Default to **Zero-Install Mode** (`documentLaunchMode="always"`, `setLaunchBounds()`, dynamic `TaskDescription`, `ShortcutManager`) + SAF. Declare optional user-granted `REQUEST_INSTALL_PACKAGES` and `MANAGE_EXTERNAL_STORAGE` in `android/app/src/main/AndroidManifest.xml`. |
| Slow on-device compilation of compositor and Mesa | Ship prebuilt, Ed25519/SHA-256-verified pure-Rust compositor helpers alongside offline APK-bundled MIT-only Mesa `25.0.0` (`assets/mesa/<arch>/mesa-pack.tgz`) and `virglrenderer 1.1.1` binaries (`libcaracal_virgl_{server,render_server}.so`). |

## 2. System architecture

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

### Pluggable `RuntimeBackend` tiers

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
| Tier 0 (default) | `backend-tracebox` (`TraceboxBackend`) | None (`untrusted_app`) | Runs glibc Debian 13 binaries on the host kernel via `ptrace`, `seccomp`, dynamic Landlock probing, and a static-PIE loader. |
| Tier 1 (optional) | `backend-shizuku` (`ShizukuBackend`) | Shizuku / Wireless ADB | Keeps Tier 0 execution; lifts `max_phantom_processes` and enables silent updates of optional Bridge APKs. |
| Tier 2 (optional) | `backend-avf` (`AvfBackend`) | Android AVF (API 35+) | Delegates execution to a Debian VM over `vsock` for Docker/KVM workloads and stronger hypervisor isolation while reusing Caracal's UI and bridges. |
| Tier 3 (optional) | `backend-root` (`RootNsBackend`) | Root / custom ROM | Uses real `clone(CLONE_NEWNS|CLONE_NEWPID|CLONE_NEWUSER)` namespaces with zero `ptrace` overhead. |

## 3. Tier 0 execution engine (`caracal-tracebox` & `caracal-loader`)

Android 10+ SELinux blocks `untrusted_app` from calling `execve()` on writable files under `app_data_file`. Caracal splits execution between `nativeLibraryDir` (executable) and `app_data_file` (writable rootfs):

| Component | Crate / Location | Role |
| --- | --- | --- |
| `libcaracal_tracebox.so` | `crates/caracal-tracebox` (`nativeLibraryDir`) | Pure-Rust supervisor using `ptrace(PTRACE_SEIZE)` and `PTRACE_O_TRACESECCOMP` so only path (incl. `mknodat`/`mknod`, `fchdir`, and `*xattr`), `execve`/`execveat` (`MAX_EXEC_ARGS=4096`, `MAX_EXEC_SCRATCH=256 KiB` for large `update-alternatives` invocations), `bind`/`connect`, virtual credential syscalls, SysV IPC (`shm*`/`sem*`, including atomic `sem_otime`/`sem_ctime` tracking for `IPC_STAT`), `SCM_CREDENTIALS` (`sendmsg`/`recvmsg` when `SO_PASSCRED` is seen), the 6 virtual `/dev/video0` `VIDIOC_*` ioctls, and file-backed `--anon-exec` `mmap` syscalls trap (`clone3`/`close_range`/`openat2` return `-ENOSYS`). Generalizes `-0` into `VirtCred` (`--uid`, `--gid`, `--groups`) with virtual DAC `-EACCES`, caches per-PID `cwd`, classifies `SYS_fstat` ownership with zero allocations, supports `-b host:guest:ro` / `--ro-bind` and `--no-net`, applies ABI-v1–v5 Landlock profiles (`--landlock-profile=none\|user\|compositor\|admin`), rewrites `x86_64` and `aarch64` `SIGSYS` traps (preserving `sigsys_restore_regs` on syscall exit), uses panic-free `EPIPE`-safe stderr logging and hardened `ShmatOpenSeccomp` teardown, short-circuits `/dev/block*`, `/sys/dev/block*`, `/sys/class/net*`, `/sys/devices/virtual/net*`, `/sys/firmware/acpi*`, `dm-*`, `/proc/cgroups`, `/proc/sys/net*`, `/proc/sys/fs/{pipe-max-size,binfmt_misc*}`, `/proc/sys/vm/mmap_min_addr`, and `/proc/sys/kernel/{osrelease,arch}` Android SELinux probes, handles `CRLB` late binds (`BIND_FLAG_READONLY` -> `-EROFS`), and emulates `/dev/video0` via a kernel FIFO + pump thread (`v4l2.rs`). Eliminates `LD_PRELOAD` injection in guest apps. *(Note: `AF_NETLINK` is blocked by seccomp/SELinux on stock Android, so Node.js tools that call `os.networkInterfaces()` unconditionally—such as `http-server`—hit `EPROTONOSUPPORT` unless using `node:http` directly.)* |
| `libcaracal_loader.so` | `crates/caracal-loader` (`nativeLibraryDir`) | `#![no_std]` static-PIE ELF loader with zero `DT_NEEDED` dependencies (`x86_64` and `aarch64`). Intercepted guest `execve`/`execveat` redirects here to reserve the `PT_LOAD` span, upgrade segment protections with `mprotect` and merged overlapping boundary spans (`prot_spans.rs`, safe for 4 KB-aligned binaries on 16 KB kernels, zero GOT calls), construct `auxv`, and jump to the guest dynamic linker. |
| `libcaracal_shim.so` | `crates/caracal-shim` (optional host lib) | Minimal `#![no_std]` `MIT OR Apache-2.0` pure-Rust `cdylib` retained as an optional host-side compatibility library (zero `libgcc_s.so.1`); no longer bundled in APK guest-bins or injected via `LD_PRELOAD`. |
| `CaracalSlot0..15Service` | `android/app` (`:slot_0..15`) | Runs desktop app subtrees directly in separate Android processes via Binder RPC (`TRANSACT_LAUNCH_PROCESS`, `TRANSACT_IS_RUNNING`, `TRANSACT_STOP_PROCESS`) for crash isolation and per-app LMKD `oom_score_adj` priority, with automatic fallback and `DeathRecipient` cleanup/crash counting in `SlotManager`. |

Memory access inside `crates/caracal-tracebox/src/mem_io.rs` tries `process_vm_readv`/`process_vm_writev` first and switches cleanly to `PTRACE_PEEKDATA`/`PTRACE_POKEDATA` if denied (`EPERM`/`ENOSYS`) on hardened vendor kernels.

## 4. GPU Hardware Acceleration & Zero-Copy Presentation

Caracal keeps hardware acceleration fast, safe, and self-contained on stock Android 14+ devices where OEM SELinux blocks `/dev/dri/*` from `untrusted_app`. It combines automatic hardware-driver prioritization (`GpuDriverPolicy` + `turnip.rs`), an isolated `:gpu` process hosting both MIT-only `virglrenderer` Venus `vtest` and a pure-Rust `CRGS`/`CR3D` Vulkan 3D executor, and a zero-copy `AHardwareBuffer` presentation swapchain.

### 4.1 Acceleration tiers & performance-first selection

| Tier | Selection & Module | Guest Driver / ICD | Host Execution & Fallback Behavior |
| --- | --- | --- | --- |
| **Auto (default)** | `GpuDriverPreference.AUTO` (`GpuDriverPolicy.kt`, `turnip.rs`) | Selects `freedreno_icd.json` (Turnip) when verified, otherwise `virtio_icd.json` (Venus) | Probes Qualcomm Adreno 6xx/7xx + `O_RDWR` `/dev/kgsl-3d0` at startup; automatically falls back to isolated `:gpu` Venus `vtest` if denied, non-Qualcomm, or disabled by MDM (`policy_disable_turnip`). |
| **Turnip KGSL (fast path)** | Verified Snapdragon Adreno 6xx/7xx (`vendor=0x5143`, `devid=0x06xx`/`0x07xx`) | Mesa `25.0.0` Turnip (`freedreno_icd.json`, `-Dfreedreno-kmds=kgsl`) + Zink (`zink_dri.so`) | Direct guest access via conditional `/dev/kgsl-3d0` bind mount in `AppStoreManager` with zero IPC hop. Requires no SELinux weakening; hidden/locked when `turnip=disabled` or `policy_disable_turnip` is active. |
| **Venus `vtest` (default across SoCs)** | All Vulkan-capable SoCs (Mali, Xclipse, Adreno fallback, Intel, AMD) | Mesa `25.0.0` Venus (`virtio_icd.json`) + Zink (`zink_dri.so`) over `caps/venus.sock` | Runs inside isolated `:gpu` via `libcaracal_virgl_server.so` (`--no-fork --multi-clients --no-virgl --venus`) and `libcaracal_virgl_render_server.so` backed by Android stock Vulkan + `AHardwareBuffer` DMA-BUF allocation. |
| **Pure-Rust `CRGS`/`CR3D` executor** | `caracal-gpu` (`server.rs`, `vk_exec.rs`) over `caps/gpu.sock` | `caracal-gpu-probe` & compositor zero-copy buffers (`zwp_linux_dmabuf_v1`) | Dynamic Vulkan 1.0/1.1 command execution (`clear`, partial clear, `blit`, SPIR-V graphics/compute with cached render passes, pipelines, layouts, and staging buffers) plus `AHardwareBuffer` export/import (`execbuffer=vk_3d+ahb_sync`). |
| **GLES 3.0 & software fallback** | Init failure, missing ICDs, `:gpu` crash recovery, or forced software mode | Mesa `softpipe` (`GALLIUM_DRIVER=softpipe`) / `pixman` | Pure-Rust GLES 3.0 presenter (partial upload + shader CAS) or software rendering; passes `--disable-gpu --disable-gpu-compositing` to Chromium/Electron/QtWebEngine when hardware ICDs are absent and `-shm` to Xwayland. |

In Settings (`RuntimeBackendCard`), users can switch between **Auto**, **Venus**, and **Turnip** (`GpuDriverPreference`). When `turnip.rs` detects Qualcomm vendor `0x5143`, Adreno 6xx/7xx (`0x06xx`/`0x07xx`), and `open("/dev/kgsl-3d0", O_RDWR | O_CLOEXEC)` succeeds, `:gpu` reports `turnip=kgsl_ready`; otherwise it reports `turnip=disabled` and `GpuDriverPolicy` resolves cleanly to Venus. Enterprise MDM (`policy_disable_turnip`) overrides selection and suppresses `/dev/kgsl-3d0` binding.

### 4.2 End-to-end GPU acceleration architecture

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
    classDef ok fill:#14532D,stroke:#4ADE80,stroke-width:1.5px,color:#F0FDF4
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

### 4.3 Venus `vtest` + Android `AHardwareBuffer` DMA-BUF & Mesa `25.0.0` packaging

Many mobile Vulkan drivers (for example, Pixel 8 `Mali-G715 MC7`) advertise `VK_EXT_external_memory_dma_buf` **import** without DMA-BUF **export**. When allocating guest-visible GPU memory, upstream `virglrenderer 1.1.1` falls back to `minigbm` allocation (`gbm_bo_create` -> `gbm_bo_get_fd` -> `vkAllocateMemory` import).

- **Unpatched `virglrenderer 1.1.1` with Android NDK AHB shim (`prebuilts/build-virglrenderer.sh`):**
  - Builds a self-contained static MIT-only cross-sysroot (`libdrm 2.4.124`, `libepoxy 1.5.10`, NDK `vulkan.pc`) plus a minimal `libcaracal_ahb_gbm.a` shim implementing `gbm`/`minigbm` over `AHardwareBuffer_allocate(AHARDWAREBUFFER_FORMAT_BLOB)` and `AHardwareBuffer_getNativeHandle()` (`fcntl(F_DUPFD_CLOEXEC)`).
  - Configured with `-Dplatforms=[] -Dminigbm_allocation=true -Dvenus=true -Drender-server-worker=thread -Dvideo=false`, linking strictly Android system libraries (`libandroid.so`, `libvulkan.so`, `liblog.so`, `libm.so`, `libdl.so`, `libc.so`), zero `libLLVM`, and `>= 16 KB` `PT_LOAD` alignment.
  - Supervised inside `:gpu` by `crates/caracal-gpu/src/venus_vtest.rs` with `--no-fork --multi-clients --no-virgl --venus --socket-path <caps>/venus.sock` (`0600`), `RENDER_SERVER_EXEC_PATH` pointing to `libcaracal_virgl_render_server.so`, and a bounded crash watchdog (max 5 restarts per 60 seconds, reporting `venus_vtest=ready` / `unavailable`).
- **Guest Venus/Zink environment contract (`MesaPackManager.resolveMesaGpuEnv`):**
  - Sets `VK_ICD_FILENAMES`, `LIBGL_DRIVERS_PATH`, `__EGL_VENDOR_LIBRARY_DIRS` (for `libglvnd`), `GALLIUM_DRIVER=zink`, `MESA_LOADER_DRIVER_OVERRIDE=zink`, and `CARACAL_MESA_LIB_DIR`.
  - On Venus `vtest` paths (both bundled and system `virtio_icd.json`), sets `VTEST_SOCKET_NAME=/run/caracal-host/caps/venus.sock`, `VN_DEBUG=vtest`, and `VN_PERF=no_fence_feedback,no_event_feedback,no_query_feedback`. Disabling CPU-polled DMA-BUF feedback buffers avoids cache-coherency fence stalls on non-I/O-coherent mobile GPUs while keeping Vulkan/Zink synchronized over the Venus ring.
- **MIT-only Mesa `25.0.0` bundling (`prebuilts/build-mesa.sh`, `prebuilts/stage-apk-gpu-packs.sh`):**
  - Built with `-Dllvm=disabled -Dvideo-codecs= -Dlibdir=lib -Dgallium-drivers=zink,softpipe -Dvulkan-drivers=virtio,freedreno` (plus `-Dfreedreno-kmds=kgsl` on `arm64`), verified zero-`libLLVM`, with canonical `virtio_icd.json` and `freedreno_icd.json` symlinks and a root-relative tarball (`lib/`, `share/vulkan/icd.d/`, `share/glvnd/egl_vendor.d/`).
  - `stage-apk-gpu-packs.sh` supports QEMU-free `x86_64 -> arm64` Debian 13 multiarch cross-compilation inside `linux/amd64` `debian:trixie-slim`, staging uncompressed `assets/mesa/<arch>/mesa-pack.tgz` into APKs (`scripts/prune-split-apk-assets.py` strips opposite-arch packs from split APKs).
  - `BundledMesaPackInstaller.syncIfApplicable` runs offline on app startup (`MainSubsystemActions.kt`) for both migrated and existing up-to-date Debian 13 rootfs installs while preserving user-installed custom packs.
- **Verified real-device baseline (`Pixel 8`, `Android 17` / API 37, `Mali-G715 MC7`):**
  - `./scripts/test-gpu-venus-device.sh`: `mesa_pack=bundled`, `libcaracal_virgl_{server,render_server}.so=present`, `execbuffer=vk_3d+ahb_sync`, `venus_vtest=ready`, `selinux_avc_caracal=clean`.
  - Guest `vulkaninfo --summary` over `venus.sock`: `Virtio-GPU Venus (Mali-G715 MC7)`, `driverName=venus`, `driverInfo=Mesa 25.0.0`, `apiVersion=1.3.269`.
  - Guest `eglinfo -p surfaceless -B` over `venus.sock`: `zink Vulkan 1.3(Virtio-GPU Venus (Mali-G715 MC7) (MESA_VENUS))` (`OpenGL 3.2 Core/Compat`, `OpenGL ES 2.0`) with zero `virgl_server` errors.

### 4.4 Pure-Rust `CRGS`/`CR3D` Vulkan executor & swapchain presentation

`crates/caracal-gpu/src/vk_exec.rs` executes framed `CR3D` command streams over `caps/gpu.sock` (`CRGS` 16 opcodes) directly against Android's dynamic Vulkan 1.0/1.1 loader: full clear, `vkCmdClearAttachments` partial clear, linear/nearest blit, SPIR-V shader modules, graphics render passes, and 2-SSBO compute dispatches, with cached render passes, pipelines, descriptor/pipeline layouts, and staging buffers (evicted cleanly on shader destruction). Transfers use persistent mmap scatter-gather, `GPU_OP_EXPORT_AHB`/`GPU_OP_IMPORT_AHB`, native `sync_file` fences, flattened contiguous SHM conversion, and optional **LiteRT `2.5.0`** (`CompiledModel` + `TensorBuffer`, `QuickSRNetSmall`) upscaling.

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

The 64-byte `MEMFD` trailer (`PresentTrailer` / `CRTR`) uses a three-phase bounded rw-lock (1,024 CPU-relax spins, 16 `sched_yield()` calls, then 250 us `nanosleep()` retries up to a 100 ms force-take deadline) so `aarch64` maintains mutual exclusion and a dead peer cannot stall the compositor.

## 5. Multi-window, input, and desktop integration

- **Zero-Install Mode (default):** `CaracalWindowActivity` declares `documentLaunchMode="always"`, `resizeableActivity="true"`, full `configChanges`, and desktop default `<layout>` bounds (`960dp` x `640dp`). `ActivityOptions.setLaunchBounds()` places freeform windows on Android Desktop Mode and Samsung DeX. `TaskDescription` sets title and icon dynamically; `ShortcutHelper` pins shortcuts.
- **Bridge APK Mode (optional):** `android/bridge-template/` provides a pure-Kotlin template builder (`BridgeApkBuilder`), APK Signature Scheme v2 ECDSA-SHA256 (`secp256r1`, `0x7109871a`, `0x0201`) signer (`ApkSchemeV2Signer`), and constant-time certificate digest verifier (`BridgeCallerVerifier`).
- **Pure-Rust compositor (`crates/caracal-compositor/`):** Zero runtime dependency on `libwayland-*`, `libpixman-*`, or `libffi` (enforced by `scripts/test-local.sh`). Includes `--version-json` for startup protocol checks, panic-free runtime paths (`EPIPE`-safe logging, `O_NONBLOCK` 5s pipe-writer timeouts in `clipboard.rs`, and client-scoped `wl_pointer` `leave`/`enter` transitions across multi-window clients via `leave_pointer_surface()`), Wayland desktop extensions (`xdg_popup`/`xdg_positioner`, `xdg_toplevel` lifecycle with non-zero `Maximized`/`Fullscreen` configure guards, `zxdg_decoration_manager_v1`, `wp_viewporter`, `wp_fractional_scale_manager_v1`, `wp_cursor_shape_manager_v1`, non-blocking `zwp_primary_selection_device_manager_v1`, `zwp_relative_pointer_manager_v1`, `zwp_pointer_constraints_v1`, `xdg_activation_v1`, `zwp_linux_dmabuf_v1`, `StartDrag` cancellation), automatic `present.sock` reconnect on disconnected mapped surfaces, XWayland support (`xwayland.rs`), per-app quirk profiles (`quirks.rs`, incl. Qt6 LibreOffice), `CARACAL_XKB_LAYOUT` / `CARACAL_XKB_VARIANT` compilation via `setxkbmap` + `xkbcomp` with US QWERTY fallback (`keymap.rs`), bidirectional clipboard (`clipboard.rs`), IME (`ime.rs`), shared session D-Bus (`/run/user/1000/bus`), pure-Rust `caracal-xdg-portal` (`org.freedesktop.portal.Desktop` D-Bus 1.0 daemon bridging `Settings`, `OpenURI`, `Notification`, `FileChooser`, `Print`, and `ScreenCast` with `caracal-theme` color-scheme sync and activation-queue preservation), and `caracal-audio-fwd`.
- **Display scaling:** `CtrlDisplayMetrics` pushes live width, height, fractional scale, DPI, and refresh rate over `ctrl.sock`, and `CTRL_WINDOW_ACTIVATE` synchronizes focus.
- **Input and IME:** Separate `input.sock` carries fixed 36-byte `InputMsg` records driven by `InputEventMapper.kt` (evdev keys with `INPUT_KEY_HAS_MODS` and XKB modifiers, pointer motion/hover leave `INPUT_PTR_LEAVE`, buttons incl. `INPUT_BTN_TAP`, fixed-256 scroll axes `INPUT_AXIS_FIXED256`, touch, tablet stylus, relative pointer motion, and pinch gestures). `CaracalSurfaceView` forwards full CJK composing preedit (`CTRL_IME_PREEDIT` with UTF-8 cursor byte offset) and `CTRL_IME_DELETE_SURROUNDING` over `ctrl.sock` to Wayland `zwp_text_input_v3`.
- **Adaptive UI, themes, migration, MDM & localization:** Material 3 Adaptive UI (`targetSdk 37`, Kotlin `2.4.21`, R8-shrunk `arm64-v8a`, `x86_64` & `universal` APK splits with monotonic `deriveVersionCode` across `alpha`/`beta`/`rc`/stable tags; unused `:bridge-template` dependency removed from `:app`) supports system/light/dark themes, `<plurals>`-aware 5-locale localization (`en`, `zh`, `zh-CN`, `zh-HK`, `zh-TW`), locale-derived `CARACAL_XKB_LAYOUT` (`GuestLocaleEnv.kt`), compact touch quick-keys (`WindowQuickKeysBar.kt` + `StickyModifierController` for `Esc`/`Tab`/`Ctrl`/`Alt`), throttled `UiProgressCoalescer`/`UiLogBatcher` + 100 ms `ResumableChunkedDownloader` callbacks and off-main shortcut/preflight/URI I/O to prevent installation ANRs, externalized home resolution in DnD/`OpenWithLinuxActivity`, configuration-change guarding in `ElevationPromptActivity`, exclusive `.migration.lock` + `runtimeDigest` + compositor ABI verification in `SubsystemMigrator`, `ProcessExitDiagnostics` (`diagnostics/process-exits.txt` + dismissible `AbnormalExitRecoveryCard` in Settings), `StoragePreflight` / `RootfsStoragePreflight` free-space checks, `SubsystemRepairHelper` (`dpkg --configure -a` + `apt-get install -f` + battery optimization guidance), `AppUpdateChecker` download/install button in `SoftwareUpdatesCard`, `EnterprisePolicyManager` (`res/xml/app_restrictions.xml`), `DiagnosticsActivity` backend routing through `BackendSelector` (with `AVF`/`ROOT_NS` labeled as experimental Diagnostics tiers), configurable HTTPS-upgraded Debian APT & rootfs mirrors (`MirrorSettingsActivity`), and Settings cards for Permissions & Capabilities (`CapabilityPreferences`), Shared Android Folders, and Runtime Backend selection (including `Auto` / `Venus` / `Turnip` GPU driver priority chips in `RuntimeBackendCard`).

## 6. System bridges and open catalog

| Bridge | Android host | Guest side | Notes |
| --- | --- | --- | --- |
| Files | `CaracalDocumentsProvider`, `SafMountManager` (`SharedFolderMount`), `PortalFileChooserActivity` (optional `MANAGE_EXTERNAL_STORAGE`) | Late bind mounts (`CRLB`), `caracal-open-file`, `caracal-save-file` | Exposes `/home/caracal` as **Caracal Files** in the Android Files app (never `/root`), reports quota via `StorageManager.getAllocatableBytes` (`StatFs` fallback), keeps temp/clip files owner-only `0600`, mounts user-selected SAF folders (`:ro`/`:rw`) under `/mnt/android/<name>`, and handles `PORTAL_OP_OPEN_FILE`/`SAVE_FILE`. |
| Audio and mic | `crates/caracal-host/src/audio_aaudio.rs` (`AAudio`) | PulseAudio (`guest-overlay/etc/pulse/caracal.pa`) + `caracal-audio-fwd` | Unframed `s16le` 48 kHz stereo PCM (64 KiB ring buffer); suspends idle mic/sink. |
| Camera | `Camera2` (`CameraBridgeCapture`) + `CaracalBridgeManager` | `crates/caracal-tracebox/src/v4l2.rs` | Opt-in `camera.sock` toggle and runtime `CAMERA` permission check; unlinked FIFO + pump thread with only 6 `VIDIOC_*` seccomp traps (zero `read`/`close` traps); `YUV_420_888` -> `YUYV`/`NV12`/`I420` up to `1920x1080@30fps`; `CameraSessionGuard` invokes `on_camera_close` before decrementing active clients on EOF. |
| Screen share | `ScreencastService` (`MediaProjection` FGS) | `portal.sock` (`PORTAL_OP_SCREENCAST_START`/`STOP`) | Implements screencast lifecycle cleanly behind foreground service and `MediaProjection` consent guard. |
| USB | `UsbManager` + `UsbBridgeHelper` (`onUsbRequest`) | `usb.sock` (`CRUS` / `CRBK`) | Opt-in `usb.sock` toggle; no root required; device listing, open/close, control/bulk I/O, and block RPC up to 1 MiB. |
| Printing | `CaracalBridgeManager` + `PortalPrintHelper` (`PrintManager` / `PrintDocumentAdapter`) | `guest-overlay/usr/local/bin/caracal-print` | Routes guest PDF print jobs to Android host print sheet. |
| Notifications & secrets | `NotificationManager`, `SecretStore` (`AndroidKeyStore` AES-256-GCM) | `caracal-notify`, `caracal-secret` | No plaintext secrets stored on disk (`filesDir/secrets.enc`). |
| XDG Desktop Portal | `CaracalBridgeManager` + `PortalFileChooserActivity` + `PortalPrintHelper` + `ScreencastService` | `caracal-xdg-portal` (`org.freedesktop.portal.Desktop`) | Pure-Rust D-Bus 1.0 portal daemon bridging `Settings` (`caracal-theme` color-scheme sync), `OpenURI`, `Notification`, `FileChooser`, `Print`, and `ScreenCast` to `caps/portal.sock` with activation-queue preservation. |
| URLs and OAuth | `CaracalBridgeManager.parseAllowedWebUri` | `caracal-open-url` | Restricts opened links strictly to `http://` and `https://`. |
| Telemetry & fonts | `ProcTelemetryUpdater` | `64-caracal-cjk.conf`, `kdeglobals` | Schedules live `/proc/{uptime,loadavg,stat}` updates via `scheduleWithFixedDelay` into `files/run/proc` (explicit `Os.chmod` `0644` inside the `0700` app dir), bound read-only at `/run/caracal-host/proc:ro` so atomic updates survive Landlock; CJK/symbol/emoji fontconfig fallbacks and BreezeDark KDE palette. |
| Catalog, npm, archives and `.deb` | `CatalogManager`, `AptPackagesResolver`, `ArchiveUrlResolver`, `DebInstallerActivity`, `DebianMirrorConfig`, `RootfsManifest`, `ResumableChunkedDownloader`, `RootfsSlotManager` | `caracal-apt` / `dpkg` / `npm` wrappers + `caracal-sudo` (`elevate.sock`) | Ed25519-verified 243-app `catalog/catalog.json` (APT, `#apt:` vendor APT index resolution, `npmPackage` global installs with `--foreground-scripts`, and `archiveUrl` + `#jb:` JetBrains release resolution), signed `prebuilts/rootfs-manifest.json` + throttled resumable chunked downloads, side-by-side OS slots with externalized `files/home/caracal` and rollback, mirror presets, and confirmation dialog for local `.deb` installs. |

## 7. Security model summary

See [docs/security.md](security.md) for the complete threat model, trust boundaries, socket permissions (`0700`/`0600`), `SO_PEERCRED` enforcement, execution confinement (`seccomp-BPF`, Landlock ABI probing, `--anon-exec`, `x86_64` `SIGSYS` rewriting, `BIND_FLAG_READONLY` `-EROFS`), cryptography, privacy controls, and optional permission handling.

## 8. Repository layout

```text
caracal/
├── Cargo.toml                  # Pure-Rust workspace (Apache-2.0, edition 2021)
├── crates/
│   ├── caracal-proto/          # Shared wire protocol, CR3D validator, layout asserts, RW-lock, SO_PEERCRED, SCM_RIGHTS, 25-mode fuzzer
│   ├── caracal-loader/         # #![no_std] static-PIE ELF loader (zero DT_NEEDED, x86_64 + aarch64)
│   ├── caracal-tracebox/       # ptrace + seccomp-BPF + Landlock + SIGSYS + --anon-exec + CRLB + V4L2 + SysV IPC + SCM_CREDENTIALS
│   ├── caracal-shim/           # Optional host-side #![no_std] MIT OR Apache-2.0 cdylib (zero libgcc_s.so.1)
│   ├── caracal-host/           # Android JNI cdylib (broker, GLES/SurfaceControl, AAudio, camera/USB/portal/elevate bridges)
│   ├── caracal-gpu/            # Isolated :gpu CRGS/CR3D pure-Rust Vulkan 3D executor, Venus vtest supervisor, zero-copy AHB server + guest probe
│   ├── caracal-compositor/     # Pure-Rust Wayland compositor + extensions, XWayland, quirks, IME, clipboard, caracal-xdg-portal, caracal-audio-fwd, caracal-sudo
│   └── caracal-avf-agent/      # Static musl AVF vsock guest agent for Tier 2 backend-avf
├── android/                    # Gradle + Kotlin (src/main/kotlin), Spotless + zero-baseline Detekt
│   ├── core-protocol/          # JNI/Kotlin bindings for caracal-proto + shared Ed25519SignatureVerifier
│   ├── backend-api/            # RuntimeBackend interface + capability probing
│   ├── backend-tracebox/       # Tier 0 TraceboxBackend, RootfsProvisioner, RootfsManifest, ResumableChunkedDownloader, RootfsSlotManager
│   ├── backend-shizuku/        # Tier 1 optional Shizuku / Wireless ADB backend
│   ├── backend-avf/            # Tier 2 optional AVF Linux Terminal vsock backend
│   ├── backend-root/           # Tier 3 optional root clone-namespace backend
│   ├── gpu-host/               # :gpu isolated CaracalGpuService + JNI bindings
│   ├── bridge-template/        # Optional Bridge APK builder, EC v2 signer, constant-time verifier
│   └── app/                    # Compose/Android UI, :slot_0..15, bridges, catalog
├── catalog/                    # Ed25519-signed catalog.json, catalog.sig, pubkey.ed25519, schema.json, verify-catalog.sh
├── prebuilts/                  # build-mesa.sh, build-virglrenderer.sh (AHB DMA-BUF shim), stage-apk-gpu-packs.sh, build-rootfs.sh, generate-rootfs-manifest.py, verify-rootfs-manifest.sh
├── guest-overlay/              # Debian 13 scripts (apt/dpkg/sudo/notify/open-url/print/open-file/save-file/secret/kde-session), org.freedesktop.portal.Desktop.service, fonts, BreezeDark kdeglobals, PulseAudio, policy-rc.d
├── scripts/                    # build-native.sh, build-guest-arm64.sh, test-local.sh, test-device.sh, test-gpu-venus-device.sh, test-catalog-render.sh, run-showcase.sh, prune-split-apk-assets.py, check-commit-msg.sh, check-licenses.sh, generate-release-notes.sh, generate-signing-key.sh
└── docs/                       # app-ui-prototype.html, linux-subsystem-update-and-users.md, architecture.md, protocol.md, security.md, commercial-readiness.md, security-audit-scope.md
```
