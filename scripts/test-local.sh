#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="${ROOT}/build/host"
DEBIAN_URL="https://raw.githubusercontent.com/debuerreotype/docker-debian-artifacts/69faaf492e77aff83e4c7fc401017c9d25ecde24/trixie/slim/oci/blobs/rootfs.tar.gz"
DEBIAN_TAR="/tmp/caracal-debian13-amd64.tar.gz"
DEBIAN_SHA256="6fc242d221a673263eabd14a9ad9584d3177c96e5cb504c891497338e2f912f5"
ROOTFS="/tmp/caracal-test-rootfs"
BUNDLE_TAR="/tmp/caracal-test-rootfs-bundle.tar.gz"

verify_sha256() {
  local expected="$1"
  local file="$2"
  if command -v sha256sum >/dev/null 2>&1; then
    echo "${expected}  ${file}" | sha256sum --check --strict
  elif command -v shasum >/dev/null 2>&1; then
    echo "${expected}  ${file}" | shasum -a 256 -c -
  else
    echo "error: neither sha256sum nor shasum found" >&2
    exit 1
  fi
}

if [[ "$(uname -s)" == "Darwin" ]]; then
  echo "=== macOS host detected: running cross-platform checks ==="
  (cd "${ROOT}" && cargo fmt --all -- --check)
  bash -n "${ROOT}"/scripts/*.sh "${ROOT}"/prebuilts/*.sh
  sh -n "${ROOT}"/guest-overlay/usr/local/bin/caracal-*
  "${ROOT}/catalog/verify-catalog.sh"
"${ROOT}/prebuilts/verify-rootfs-manifest.sh"
  if command -v docker >/dev/null 2>&1 && docker info >/dev/null 2>&1; then
    echo "=== Running Linux host runtime suite in Docker ==="
    docker run --rm --cap-add=SYS_PTRACE --security-opt seccomp=unconfined \
      -v "${ROOT}:/src" -w /src \
      "${CARACAL_HOST_DOCKER_IMAGE:-rust:1-bookworm}" \
      bash -lc './scripts/test-local.sh'
    exit 0
  fi
  echo "note: Linux ptrace/LD_PRELOAD host tests require Linux or Docker." >&2
  echo "      Start Docker Desktop and re-run ./scripts/test-local.sh for full runtime checks." >&2
  exit 0
fi

chmod +x "${ROOT}/guest-overlay/usr/sbin/policy-rc.d" \
  "${ROOT}/guest-overlay/usr/local/bin/caracal-apt"

echo "=== 0. Rust fmt, clippy, and unit tests ==="
(
  cd "${ROOT}"
  cargo fmt --all -- --check
  cargo clippy --workspace --exclude caracal-host --exclude caracal-loader --all-targets -- -D warnings
  cargo clippy --release -p caracal-loader -- -D warnings
  cargo clippy -p caracal-host --all-targets -- -D warnings
  cargo test -p caracal-proto -p caracal-tracebox -p caracal-shim -p caracal-host -p caracal-gpu -p caracal-compositor
)

"${ROOT}/scripts/build-native.sh" --host

echo "=== 1. Protocol standalone fuzz test (200k iterations) ==="
"${OUT}/caracal-fuzz-proto" 200000

echo "=== 2. SysV IPC LD_PRELOAD shim test ==="
LD_PRELOAD="${OUT}/libcaracal_shim.so" "${OUT}/test_shim"
rm -f /dev/shm/caracal_shm_* /dev/shm/caracal_sem_*

echo "=== 3. Tracebox capability probe ==="
"${OUT}/libcaracal_tracebox.so" --probe

echo "=== 4. Static-PIE loader direct check ==="
"${OUT}/libcaracal_loader.so" /bin/sh /lib64/ld-linux-x86-64.so.2 sh -c 'echo loader-direct-ok'

echo "=== 5. Verify static musl guest helpers (zero DT_NEEDED) and no_std shim ==="
for b in caracal-compositor caracal-audio-fwd caracal-xdg-portal caracal-sudo test_wl_client caracal-gpu-probe caracal-avf-agent test_v4l2_bridge; do
  if readelf -d "${OUT}/${b}" | grep -q NEEDED; then
    echo "error: ${b} has unexpected DT_NEEDED entries!" >&2
    readelf -d "${OUT}/${b}" >&2
    exit 1
  fi
done
if readelf -d "${OUT}/libcaracal_shim.so" | grep -q 'libgcc_s\.so'; then
  echo "error: libcaracal_shim.so unexpectedly links libgcc_s!" >&2
  exit 1
fi
shim_bytes="$(wc -c < "${OUT}/libcaracal_shim.so" | tr -d ' ')"
if [[ "${shim_bytes}" -ge 131072 ]]; then
  echo "error: libcaracal_shim.so is ${shim_bytes} bytes (expected < 131072)!" >&2
  exit 1
fi
echo "  -> zero DT_NEEDED on static musl helpers; libcaracal_shim.so=${shim_bytes}B with zero libgcc_s"

echo "=== 6. Prepare Debian 13 (trixie/slim amd64) test rootfs ==="
if [[ ! -f "${ROOTFS}/etc/debian_version" ]]; then
  if [[ ! -f "${DEBIAN_TAR}" ]]; then
    echo "Downloading pinned Debian 13 rootfs tarball..."
    curl -fsSL -o "${DEBIAN_TAR}" "${DEBIAN_URL}"
  fi
  verify_sha256 "${DEBIAN_SHA256}" "${DEBIAN_TAR}"
  mkdir -p "${ROOTFS}"
  tar_extract_args=()
  if tar --version 2>/dev/null | grep -qi gnu; then
    tar_extract_args+=(--no-same-owner)
  fi
  tar -xzf "${DEBIAN_TAR}" -C "${ROOTFS}" "${tar_extract_args[@]}" --exclude='dev/*'
  mkdir -p "${ROOTFS}/proc" "${ROOTFS}/dev" "${ROOTFS}/sys" "${ROOTFS}/tmp"
fi

# Clean any old Ubuntu Wayland/pixman/ffi libs from earlier C builds.
rm -f "${ROOTFS}"/usr/local/lib/lib{wayland-server,wayland-client,pixman-1,ffi}.so*

# Install guest overlay, Rust shim, pure-Rust compositor/clients, and test binaries.
cp -a "${ROOT}/guest-overlay/." "${ROOTFS}/"
ln -sf caracal-apt "${ROOTFS}/usr/local/bin/apt"
ln -sf caracal-apt "${ROOTFS}/usr/local/bin/apt-get"
ln -sf caracal-apt "${ROOTFS}/usr/local/bin/dpkg"
ln -sf caracal-apt "${ROOTFS}/usr/local/bin/apt-cache"
mkdir -p "${ROOTFS}/usr/local/lib" "${ROOTFS}/usr/local/bin"
cp "${OUT}/libcaracal_shim.so" "${ROOTFS}/usr/local/lib/libcaracal_shim.so"
cp "${OUT}/test_shim" "${ROOTFS}/usr/local/bin/test_shim"
cp "${OUT}/test_compat" "${ROOTFS}/usr/local/bin/test_compat"
cp "${OUT}/test_v4l2_bridge" "${ROOTFS}/usr/local/bin/test_v4l2_bridge"
cp "${OUT}/caracal-compositor" "${ROOTFS}/usr/local/bin/caracal-compositor"
cp "${OUT}/caracal-audio-fwd" "${ROOTFS}/usr/local/bin/caracal-audio-fwd"
cp "${OUT}/caracal-sudo" "${ROOTFS}/usr/local/bin/caracal-sudo"
ln -sf caracal-sudo "${ROOTFS}/usr/local/bin/sudo"
cp "${OUT}/test_wl_client" "${ROOTFS}/usr/local/bin/test_wl_client"
cp "${OUT}/caracal-gpu-probe" "${ROOTFS}/usr/local/bin/caracal-gpu-probe"

TRACEBOX=("${OUT}/libcaracal_tracebox.so" -r "${ROOTFS}" -l "${OUT}/libcaracal_loader.so" -0 --anon-exec)

echo "=== 7. Debian 13: /bin/echo ==="
out_echo="$("${TRACEBOX[@]}" -- /bin/echo hello-caracal)"
echo "  -> ${out_echo}"
[[ "${out_echo}" == "hello-caracal" ]]

echo "=== 8. Debian 13: shell, id -u == 0, /etc/debian_version ==="
out_info="$("${TRACEBOX[@]}" -- /bin/sh -c 'uname -m && id -u && cat /etc/debian_version')"
echo "${out_info}" | sed 's/^/  -> /'
echo "${out_info}" | grep -q '^0$'
echo "${out_info}" | grep -q '^13'

echo "=== 9. Debian 13: dpkg, apt-get wrappers, policy-rc.d, sudo ==="
"${TRACEBOX[@]}" -- /usr/local/bin/dpkg --version | head -n 1 | sed 's/^/  -> /'
"${TRACEBOX[@]}" -- /usr/local/bin/apt-get --version | head -n 1 | sed 's/^/  -> /'
set +e
"${TRACEBOX[@]}" -- /usr/sbin/policy-rc.d
prc=$?
set -e
echo "  -> policy-rc.d exit=${prc}"
[[ "${prc}" -eq 101 ]]
out_sudo="$("${TRACEBOX[@]}" -- /usr/local/bin/sudo /usr/bin/id -u)"
echo "  -> sudo id -u=${out_sudo}"
[[ "${out_sudo}" == "0" ]]

echo "=== 10. Debian 13: fork/exec pipeline ==="
out_pipe="$("${TRACEBOX[@]}" -- /bin/sh -c '/bin/echo caracal | /usr/bin/tr a A')"
echo "  -> ${out_pipe}"
[[ "${out_pipe}" == "cArAcAl" ]]

echo "=== 11. Debian 13: tracebox SysV IPC (zero LD_PRELOAD) ==="
out_ipc="$("${TRACEBOX[@]}" -- /usr/bin/env \
  CARACAL_IPC_DIR=/tmp \
  /usr/local/bin/test_shim)"
echo "  -> ${out_ipc}"
[[ "${out_ipc}" == "shim SysV IPC test PASS" ]]

echo "=== 11b. Debian 13: tracebox SCM_CREDENTIALS + SysV IPC (uid=1000, zero LD_PRELOAD) ==="
out_ipc_user="$("${OUT}/libcaracal_tracebox.so" -r "${ROOTFS}" -l "${OUT}/libcaracal_loader.so" --uid 1000 --gid 1000 --anon-exec -- /usr/bin/env \
  CARACAL_IPC_DIR=/tmp \
  /usr/local/bin/test_shim)"
echo "  -> ${out_ipc_user}"
[[ "${out_ipc_user}" == "shim SysV IPC test PASS" ]]

echo "=== 12. Debian 13: pthread + dlopen + SysV shm compat (zero LD_PRELOAD) ==="
out_compat="$("${TRACEBOX[@]}" -- /usr/bin/env \
  CARACAL_IPC_DIR=/tmp \
  /usr/local/bin/test_compat)"
echo "  -> ${out_compat}"
[[ "${out_compat}" == "compat pthread+dlopen+shm PASS" ]]

echo "=== 13. Compositor + audio forwarder host test ==="
"${OUT}/test_compositor_host"

echo "=== 14. GPU host 14-opcode test + prebuilts syntax check ==="
"${OUT}/test_gpu_host"
bash -n "${ROOT}"/prebuilts/*.sh
echo "  -> prebuilts shell syntax OK"

echo "=== 15. V4L2 virtual camera bridge (via tracebox) + signed catalog verification ==="
v4l2_dir="$(mktemp -d)"
CARACAL_CAPS_DIR="${v4l2_dir}" "${OUT}/libcaracal_tracebox.so" -r / -l "${OUT}/libcaracal_loader.so" -- "${OUT}/test_v4l2_bridge"
rm -rf "${v4l2_dir}"
"${TRACEBOX[@]}" -- /usr/bin/env CARACAL_CAPS_DIR=/tmp /usr/local/bin/test_v4l2_bridge
sh -n "${ROOT}"/guest-overlay/usr/local/bin/caracal-*
"${ROOT}/catalog/verify-catalog.sh"
"${ROOT}/prebuilts/verify-rootfs-manifest.sh"

echo "=== 16. Pack emulator bundle tarball ==="
tar -czf "${BUNDLE_TAR}" -C "${ROOTFS}" .
ls -lh "${BUNDLE_TAR}"

echo "=== ALL LOCAL TESTS PASSED ==="
