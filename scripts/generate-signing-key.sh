#!/usr/bin/env bash
set -euo pipefail

# Generates a PKCS12 RSA-4096 Android release signing keystore outside the
# repository and prepares (or uploads via gh) the four GitHub Actions release
# environment secrets used by .github/workflows/release.yml.
#
# Usage:
#   ./scripts/generate-signing-key.sh [options]
#
# Options:
#   --keystore <path>   Output PKCS12 keystore path
#                       (default: ~/.caracal-keys/caracal-release.p12)
#   --alias <name>      Key alias (default: caracal-release)
#   --dname <dn>        Certificate subject DN (default: CN=Caracal,O=Caracal,C=US)
#   --env <name>        GitHub Actions environment name (default: release)
#   --repo <owner/repo> Optional repository override for gh secret set
#   --upload-gh         Upload secrets directly via gh CLI (skips writing .b64)
#   --force             Overwrite an existing keystore file
#   -h, --help          Show this help message

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
KEYSTORE="${HOME}/.caracal-keys/caracal-release.p12"
ALIAS="caracal-release"
DNAME="CN=Caracal,O=Caracal,C=US"
GH_ENV="release"
GH_REPO=""
UPLOAD_GH=0
FORCE=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --keystore)
      KEYSTORE="$2"
      shift 2
      ;;
    --alias)
      ALIAS="$2"
      shift 2
      ;;
    --dname)
      DNAME="$2"
      shift 2
      ;;
    --env)
      GH_ENV="$2"
      shift 2
      ;;
    --repo)
      GH_REPO="$2"
      shift 2
      ;;
    --upload-gh)
      UPLOAD_GH=1
      shift
      ;;
    --force)
      FORCE=1
      shift
      ;;
    -h|--help)
      sed -n '3,20p' "$0"
      exit 0
      ;;
    *)
      echo "error: unknown option '$1' (use --help for usage)" >&2
      exit 2
      ;;
  esac
done

for tool in keytool openssl base64 python3; do
  if ! command -v "${tool}" >/dev/null 2>&1; then
    echo "error: required command '${tool}' not found" >&2
    exit 1
  fi
done

if [[ "${UPLOAD_GH}" -eq 1 ]]; then
  if ! command -v gh >/dev/null 2>&1; then
    echo "error: --upload-gh requires GitHub CLI ('gh') to be installed" >&2
    exit 1
  fi
  if ! gh auth status >/dev/null 2>&1; then
    echo "error: 'gh' is not authenticated (run 'gh auth login' first)" >&2
    exit 1
  fi
fi

canonical_path() {
  python3 -c 'import os, sys; print(os.path.realpath(os.path.expanduser(sys.argv[1])))' "$1"
}

# Resolve canonical paths and refuse writing inside the repository.
ROOT_REAL="$(canonical_path "${ROOT}")"
KEYSTORE_REAL="$(canonical_path "${KEYSTORE}")"
if [[ "${KEYSTORE_REAL}" == "${ROOT_REAL}" || "${KEYSTORE_REAL}" == "${ROOT_REAL}/"* ]]; then
  echo "error: refusing to write signing keystore inside the repository: ${KEYSTORE_REAL}" >&2
  echo "       choose a path outside '${ROOT_REAL}' (default: ~/.caracal-keys/caracal-release.p12)" >&2
  exit 1
fi

if [[ -e "${KEYSTORE_REAL}" && "${FORCE}" -ne 1 ]]; then
  echo "error: keystore already exists at ${KEYSTORE_REAL} (pass --force to overwrite)" >&2
  exit 1
fi

umask 077
KEYSTORE_DIR="$(dirname "${KEYSTORE_REAL}")"
mkdir -p "${KEYSTORE_DIR}"
chmod 700 "${KEYSTORE_DIR}"

if [[ -e "${KEYSTORE_REAL}" && "${FORCE}" -eq 1 ]]; then
  rm -f "${KEYSTORE_REAL}"
fi

CARACAL_KS_PASS="$(openssl rand -base64 24)"
export CARACAL_KS_PASS
trap 'unset CARACAL_KS_PASS' EXIT

echo "Generating PKCS12 RSA-4096 release keystore at ${KEYSTORE_REAL}..."
keytool -genkeypair \
  -storetype PKCS12 \
  -keystore "${KEYSTORE_REAL}" \
  -storepass:env CARACAL_KS_PASS \
  -keypass:env CARACAL_KS_PASS \
  -alias "${ALIAS}" \
  -keyalg RSA \
  -keysize 4096 \
  -sigalg SHA256withRSA \
  -validity 10000 \
  -dname "${DNAME}"

chmod 600 "${KEYSTORE_REAL}"

echo ""
echo "Certificate fingerprint:"
keytool -list -v -keystore "${KEYSTORE_REAL}" -storepass:env CARACAL_KS_PASS -alias "${ALIAS}" \
  | grep -E "^\s*(Alias name|Owner|Valid from|SHA256):" || true

encode_base64_single_line() {
  if base64 --help 2>&1 | grep -q -- "-w"; then
    base64 -w 0 "$1"
  else
    base64 "$1" | tr -d '\n'
  fi
}

echo ""
if [[ "${UPLOAD_GH}" -eq 1 ]]; then
  GH_ARGS=(--env "${GH_ENV}")
  if [[ -n "${GH_REPO}" ]]; then
    GH_ARGS+=(-R "${GH_REPO}")
  fi

  echo "Uploading secrets to GitHub Actions environment '${GH_ENV}'..."
  encode_base64_single_line "${KEYSTORE_REAL}" | gh secret set ANDROID_KEYSTORE_BASE64 "${GH_ARGS[@]}"
  printf '%s' "${CARACAL_KS_PASS}" | gh secret set ANDROID_KEYSTORE_PASSWORD "${GH_ARGS[@]}"
  printf '%s' "${ALIAS}" | gh secret set ANDROID_KEY_ALIAS "${GH_ARGS[@]}"
  printf '%s' "${CARACAL_KS_PASS}" | gh secret set ANDROID_KEY_PASSWORD "${GH_ARGS[@]}"

  echo ""
  echo "Done. All 4 secrets uploaded to environment '${GH_ENV}'."
  echo "Save this password in your password manager along with an offline backup of the keystore:"
  echo "  Keystore path : ${KEYSTORE_REAL}"
  echo "  Key alias     : ${ALIAS}"
  echo "  Password      : ${CARACAL_KS_PASS}"
else
  B64_FILE="${KEYSTORE_REAL}.b64"
  encode_base64_single_line "${KEYSTORE_REAL}" > "${B64_FILE}"
  chmod 600 "${B64_FILE}"

  REPO_FLAG=""
  if [[ -n "${GH_REPO}" ]]; then
    REPO_FLAG=" -R ${GH_REPO}"
  fi

  echo "GitHub Actions environment '${GH_ENV}' secrets:"
  echo "  ANDROID_KEYSTORE_BASE64   : contents of ${B64_FILE}"
  echo "  ANDROID_KEYSTORE_PASSWORD : ${CARACAL_KS_PASS}"
  echo "  ANDROID_KEY_ALIAS         : ${ALIAS}"
  echo "  ANDROID_KEY_PASSWORD      : ${CARACAL_KS_PASS}"
  echo ""
  echo "Optional upload via GitHub CLI:"
  echo "  gh secret set ANDROID_KEYSTORE_BASE64 --env ${GH_ENV}${REPO_FLAG} < \"${B64_FILE}\""
  echo "  printf '%s' '<password>' | gh secret set ANDROID_KEYSTORE_PASSWORD --env ${GH_ENV}${REPO_FLAG}"
  echo "  printf '%s' '${ALIAS}' | gh secret set ANDROID_KEY_ALIAS --env ${GH_ENV}${REPO_FLAG}"
  echo "  printf '%s' '<password>' | gh secret set ANDROID_KEY_PASSWORD --env ${GH_ENV}${REPO_FLAG}"
  echo ""
  echo "Next steps:"
  echo "  1. Add the 4 secrets under Settings -> Environments -> ${GH_ENV} -> Environment secrets."
  echo "  2. Delete the temporary Base64 file: rm -f \"${B64_FILE}\""
  echo "  3. Back up '${KEYSTORE_REAL}' and the password offline (never commit either)."
fi
