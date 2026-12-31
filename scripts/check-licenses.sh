#!/usr/bin/env bash
set -euo pipefail

# Permissive-only license and binary-dependency gate for Caracal.
# Usage:
#   ./scripts/check-licenses.sh [--rust] [--elf] [--android-elf] [--guest <amd64|arm64>] [--all]

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
CHECK_RUST=0
CHECK_ELF=0
CHECK_ANDROID_ELF=0
GUEST_ARCHES=()

if [[ "$#" -eq 0 ]]; then
  CHECK_RUST=1
else
  while [[ "$#" -gt 0 ]]; do
    case "$1" in
      --rust) CHECK_RUST=1 ;;
      --elf) CHECK_ELF=1 ;;
      --android-elf) CHECK_ANDROID_ELF=1 ;;
      --guest)
        shift
        if [[ "$#" -eq 0 || ( "$1" != "amd64" && "$1" != "arm64" ) ]]; then
          echo "usage: $0 [--rust] [--elf] [--android-elf] [--guest <amd64|arm64>] [--all]" >&2
          exit 2
        fi
        GUEST_ARCHES+=("$1")
        ;;
      --all) CHECK_RUST=1; CHECK_ELF=1; CHECK_ANDROID_ELF=1 ;;
      -h|--help)
        sed -n '4,6p' "$0"
        exit 0
        ;;
      *)
        echo "usage: $0 [--rust] [--elf] [--android-elf] [--guest <amd64|arm64>] [--all]" >&2
        exit 2
        ;;
    esac
    shift
  done
fi

pick_readelf() {
  local arch="${1:-}"
  if [[ "${arch}" == "arm64" ]] && command -v aarch64-linux-gnu-readelf >/dev/null 2>&1; then
    echo "aarch64-linux-gnu-readelf"
  elif command -v readelf >/dev/null 2>&1; then
    echo "readelf"
  elif command -v llvm-readelf >/dev/null 2>&1; then
    echo "llvm-readelf"
  else
    echo "error: no readelf/llvm-readelf found" >&2
    exit 1
  fi
}

check_guest_dir() {
  local arch="$1"
  local dir="$2"
  local reader
  reader="$(pick_readelf "${arch}")"
  if [[ ! -d "${dir}" ]]; then
    echo "error: guest staging dir not found: ${dir}" >&2
    exit 1
  fi
  local b path
  for b in \
    caracal-compositor \
    caracal-audio-fwd \
    caracal-xdg-portal \
    caracal-sudo \
    caracal-gpu-probe \
    caracal-avf-agent; do
    path="${dir}/usr/local/bin/${b}"
    if [[ ! -f "${path}" ]]; then
      echo "error: missing ${path}" >&2
      exit 1
    fi
    if "${reader}" -d "${path}" | grep -q NEEDED; then
      echo "error: ${path} has unexpected DT_NEEDED entries!" >&2
      "${reader}" -d "${path}" >&2
      exit 1
    fi
  done
  for b in test_wl_client test_v4l2_bridge; do
    path="${dir}/usr/local/bin/${b}"
    if [[ -f "${path}" ]] && "${reader}" -d "${path}" | grep -q NEEDED; then
      echo "error: ${path} has unexpected DT_NEEDED entries!" >&2
      "${reader}" -d "${path}" >&2
      exit 1
    fi
  done
  local shim="${dir}/usr/local/lib/libcaracal_shim.so"
  if [[ -e "${shim}" ]]; then
    echo "error: ${shim} should not be staged inside guest/${arch} (SysV IPC now runs in tracebox)!" >&2
    exit 1
  fi
  echo "  -> OK guest/${arch} (zero DT_NEEDED on static musl helpers; no libcaracal_shim.so staged)"
}

if [[ "${CHECK_RUST}" -eq 1 ]]; then
  echo "=== Checking Cargo dependency licenses (permissive allowlist) ==="
  (
    cd "${ROOT}"
    cargo metadata --format-version 1 | python3 -c '
import json, re, sys

ALLOWED = {
    "Apache-2.0",
    "Apache-2.0 WITH LLVM-exception",
    "MIT",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "ISC",
    "Unlicense",
    "Unicode-3.0",
    "Zlib",
}

def tokenize(expr):
    expr = expr.replace("/", " OR ")
    tokens = []
    i = 0
    n = len(expr)
    while i < n:
        if expr[i].isspace():
            i += 1
        elif expr[i] in "()":
            tokens.append(expr[i])
            i += 1
        else:
            j = i
            while j < n and expr[j] not in "()" and not expr[j].isspace():
                j += 1
            tokens.append(expr[i:j])
            i = j
    # Merge "<ID> WITH <EXC>" into a single license token.
    merged = []
    k = 0
    while k < len(tokens):
        if k + 2 < len(tokens) and tokens[k + 1] == "WITH":
            merged.append(f"{tokens[k]} WITH {tokens[k + 2]}")
            k += 3
        else:
            merged.append(tokens[k])
            k += 1
    return merged

def parse_ok(tokens):
    pos = [0]
    def peek():
        return tokens[pos[0]] if pos[0] < len(tokens) else None
    def parse_or():
        val = parse_and()
        while peek() == "OR":
            pos[0] += 1
            rhs = parse_and()
            val = val or rhs
        return val
    def parse_and():
        val = parse_atom()
        while peek() == "AND":
            pos[0] += 1
            rhs = parse_atom()
            val = val and rhs
        return val
    def parse_atom():
        tok = peek()
        if tok == "(":
            pos[0] += 1
            val = parse_or()
            if peek() != ")":
                raise ValueError("unclosed parenthesis")
            pos[0] += 1
            return val
        if tok is None or tok in ("AND", "OR", ")"):
            raise ValueError(f"unexpected token: {tok!r}")
        pos[0] += 1
        return tok in ALLOWED
    res = parse_or()
    if pos[0] != len(tokens):
        raise ValueError(f"trailing tokens: {tokens[pos[0]:]!r}")
    return res

meta = json.load(sys.stdin)
ws_ids = set(meta.get("workspace_members", []))
failures = []
for pkg in sorted(meta["packages"], key=lambda p: (p["name"], p["version"])):
    name = pkg["name"]
    ver = pkg["version"]
    lic = pkg.get("license")
    if pkg["id"] in ws_ids:
        expected = "MIT OR Apache-2.0" if name == "caracal-shim" else "Apache-2.0"
        if lic != expected:
            failures.append(f"workspace crate {name} {ver} has license {lic!r} (expected {expected})")
        continue
    if not lic:
        failures.append(f"{name} {ver}: missing SPDX license field")
        continue
    try:
        ok = parse_ok(tokenize(lic))
    except Exception as e:
        failures.append(f"{name} {ver}: invalid SPDX expression {lic!r} ({e})")
        continue
    if not ok:
        failures.append(f"{name} {ver}: disallowed license {lic!r}")

if failures:
    print("FAIL: disallowed or missing Rust crate licenses:", file=sys.stderr)
    for f in failures:
        print(f"  - {f}", file=sys.stderr)
    sys.exit(1)

import pathlib
notice_text = pathlib.Path("NOTICE").read_text(encoding="utf-8")
missing_notice = sorted({
    p["name"] for p in meta["packages"]
    if p["id"] not in ws_ids and p["name"] not in notice_text
})
if missing_notice:
    print(f"FAIL: external crate(s) missing from NOTICE: {missing_notice}", file=sys.stderr)
    sys.exit(1)

missing_gfx = [g for g in ("Mesa", "virglrenderer", "libdrm", "libepoxy") if g not in notice_text]
if missing_gfx:
    print(f"FAIL: bundled graphics component(s) missing from NOTICE: {missing_gfx}", file=sys.stderr)
    sys.exit(1)

count = len(meta["packages"])
print(f"  -> OK ({count} crate(s) verified against permissive allowlist and NOTICE)")
'
  )

  if [[ ! -f "${ROOT}/crates/caracal-shim/LICENSE-MIT" ]]; then
    echo "error: missing ${ROOT}/crates/caracal-shim/LICENSE-MIT" >&2
    exit 1
  fi

  echo "=== Checking guest-overlay scripts use POSIX /bin/sh ==="
  for f in "${ROOT}"/guest-overlay/usr/local/bin/*; do
    [[ -f "${f}" && ! -L "${f}" ]] || continue
    first="$(head -n 1 "${f}")"
    if [[ "${first}" != "#!/bin/sh" ]]; then
      echo "error: ${f} must start with #!/bin/sh (got: ${first})" >&2
      exit 1
    fi
    sh -n "${f}"
  done
  echo "  -> OK (all guest-overlay/usr/local/bin scripts are POSIX #!/bin/sh)"
fi

if [[ "${CHECK_ELF}" -eq 1 ]]; then
  echo "=== Checking ELF runtime dependencies in build/host ==="
  HOST_OUT="${ROOT}/build/host"
  if [[ ! -d "${HOST_OUT}" ]]; then
    echo "error: ${HOST_OUT} not found; run ./scripts/build-native.sh --host first" >&2
    exit 1
  fi
  for b in \
    libcaracal_loader.so \
    caracal-compositor \
    caracal-audio-fwd \
    caracal-xdg-portal \
    caracal-sudo \
    test_wl_client \
    caracal-gpu-probe \
    caracal-avf-agent \
    test_v4l2_bridge; do
    path="${HOST_OUT}/${b}"
    if [[ ! -f "${path}" ]]; then
      echo "error: missing ${path}" >&2
      exit 1
    fi
    if readelf -d "${path}" | grep -q NEEDED; then
      echo "error: ${path} has unexpected DT_NEEDED entries!" >&2
      readelf -d "${path}" >&2
      exit 1
    fi
  done
  shim="${HOST_OUT}/libcaracal_shim.so"
  if [[ ! -f "${shim}" ]]; then
    echo "error: missing ${shim}" >&2
    exit 1
  fi
  if readelf -d "${shim}" | grep -q 'libgcc_s\.so'; then
    echo "error: ${shim} unexpectedly links libgcc_s!" >&2
    exit 1
  fi
  shim_bytes="$(wc -c < "${shim}" | tr -d ' ')"
  if [[ "${shim_bytes}" -ge 131072 ]]; then
    echo "error: ${shim} is ${shim_bytes} bytes (expected < 131072)!" >&2
    exit 1
  fi
  echo "  -> OK (zero DT_NEEDED on loader + 8 static musl helpers; libcaracal_shim.so=${shim_bytes}B, zero libgcc_s)"
  if [[ -d "${ROOT}/build/guest/amd64" ]]; then
    check_guest_dir "amd64" "${ROOT}/build/guest/amd64"
  fi
fi

if [[ "${CHECK_ANDROID_ELF}" -eq 1 ]]; then
  echo "=== Checking Android jniLibs 16 KB PT_LOAD alignment ==="
  for abi in arm64-v8a x86_64; do
    reader="$(pick_readelf "$([[ "${abi}" == "arm64-v8a" ]] && echo arm64 || echo amd64)")"
    abi_dir="${ROOT}/android/app/src/main/jniLibs/${abi}"
    for so in libcaracal_host.so libcaracal_gpu.so libcaracal_tracebox.so libcaracal_loader.so; do
      path="${abi_dir}/${so}"
      if [[ ! -f "${path}" ]]; then
        echo "error: missing Android native library ${path}" >&2
        exit 1
      fi
      bad_aligns="$("${reader}" -W -l "${path}" | awk '/^[[:space:]]*LOAD[[:space:]]/{print $NF}' | while read -r al; do
        dec="$(printf '%d' "${al}" 2>/dev/null || echo 0)"
        if [[ "${dec}" -lt 16384 ]]; then
          echo "${al}"
        fi
      done)"
      if [[ -n "${bad_aligns}" ]]; then
        echo "error: ${path} has PT_LOAD alignment < 0x4000 (16 KB): ${bad_aligns}" >&2
        exit 1
      fi
    done
    for opt_so in libcaracal_virgl_server.so libcaracal_virgl_render_server.so; do
      virgl_so="${abi_dir}/${opt_so}"
      if [[ -f "${virgl_so}" ]]; then
        if "${reader}" -d "${virgl_so}" 2>/dev/null | grep -qi 'libLLVM'; then
          echo "error: ${virgl_so} unexpectedly links libLLVM (violates MIT-only policy)" >&2
          exit 1
        fi
        bad_aligns="$("${reader}" -W -l "${virgl_so}" | awk '/^[[:space:]]*LOAD[[:space:]]/{print $NF}' | while read -r al; do
          dec="$(printf '%d' "${al}" 2>/dev/null || echo 0)"
          if [[ "${dec}" -lt 16384 ]]; then
            echo "${al}"
          fi
        done)"
        if [[ -n "${bad_aligns}" ]]; then
          echo "error: ${virgl_so} has PT_LOAD alignment < 0x4000 (16 KB): ${bad_aligns}" >&2
          exit 1
        fi
        echo "  -> OK android/jniLibs/${abi}/${opt_so} (>= 16 KB aligned, zero libLLVM)"
      fi
    done
    echo "  -> OK android/jniLibs/${abi} (all 4 .so files >= 16 KB PT_LOAD aligned)"
  done
fi

if [[ "${#GUEST_ARCHES[@]}" -gt 0 ]]; then
  echo "=== Checking staged guest binary ELF dependencies ==="
  for arch in "${GUEST_ARCHES[@]}"; do
    check_guest_dir "${arch}" "${ROOT}/build/guest/${arch}"
  done
fi

echo "=== LICENSE CHECK PASS ==="
