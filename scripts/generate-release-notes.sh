#!/usr/bin/env bash
set -euo pipefail

# Generates Markdown release notes for a Caracal tag by comparing against the
# previous stable release tag (strictly matching ^v[0-9]+\.[0-9]+\.[0-9]+$).
#
# Usage:
#   ./scripts/generate-release-notes.sh [--tag <tag>] [--repo <owner/repo>] [--out <file>]

CURRENT_TAG=""
REPO="${GITHUB_REPOSITORY:-}"
OUT_FILE=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --tag)
      CURRENT_TAG="$2"
      shift 2
      ;;
    --repo)
      REPO="$2"
      shift 2
      ;;
    --out)
      OUT_FILE="$2"
      shift 2
      ;;
    -h|--help)
      sed -n '3,9p' "$0"
      exit 0
      ;;
    *)
      echo "usage: $0 [--tag <tag>] [--repo <owner/repo>] [--out <file>]" >&2
      exit 2
      ;;
  esac
done

if [[ -z "${CURRENT_TAG}" ]]; then
  if [[ -n "${GITHUB_REF_NAME:-}" ]]; then
    CURRENT_TAG="${GITHUB_REF_NAME}"
  else
    CURRENT_TAG="$(git describe --tags --exact-match HEAD 2>/dev/null || echo "HEAD")"
  fi
fi

# Resolve the target ref used for git log (falls back to HEAD if tag is not created yet locally).
TARGET_REF="${CURRENT_TAG}"
if ! git rev-parse --verify "${TARGET_REF}^{commit}" >/dev/null 2>&1; then
  TARGET_REF="HEAD"
fi

# Find the previous stable release tag strictly matching vMAJOR.MINOR.PATCH.
PREV_STABLE=""
TAG_CANDIDATES="$(git tag --merged "${TARGET_REF}" --list 'v*' --sort=-v:refname 2>/dev/null || true)"
if [[ -z "${TAG_CANDIDATES}" ]]; then
  TAG_CANDIDATES="$(git tag --list 'v*' --sort=-v:refname 2>/dev/null || true)"
fi

while IFS= read -r t; do
  [[ -z "${t}" ]] && continue
  [[ "${t}" == "${CURRENT_TAG}" ]] && continue
  if [[ "${t}" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
    PREV_STABLE="${t}"
    break
  fi
done <<<"${TAG_CANDIDATES}"

if [[ -n "${PREV_STABLE}" ]]; then
  RANGE="${PREV_STABLE}..${TARGET_REF}"
else
  RANGE="${TARGET_REF}"
fi

COMMIT_LINES="$(git log --no-merges --pretty=format:'%h%x1f%s' "${RANGE}")"

declare -a APP_CHANGES=()
declare -a RUNTIME_CHANGES=()
declare -a CATALOG_CHANGES=()
declare -a CI_CHANGES=()
declare -a DOC_CHANGES=()
declare -a OTHER_CHANGES=()

while IFS=$'\x1f' read -r sha subject; do
  [[ -z "${sha}" ]] && continue
  entry="- ${subject} (${sha})"
  case "${subject}" in
    app:*|bridge-template:*)
      APP_CHANGES+=("${entry}")
      ;;
    compositor:*|tracebox:*|gpu:*|host:*|loader:*|proto:*|shim:*|backend-*:*|runtime:*)
      RUNTIME_CHANGES+=("${entry}")
      ;;
    catalog:*|guest-overlay:*|prebuilts:*)
      CATALOG_CHANGES+=("${entry}")
      ;;
    ci:*|scripts:*)
      CI_CHANGES+=("${entry}")
      ;;
    docs:*)
      DOC_CHANGES+=("${entry}")
      ;;
    *)
      OTHER_CHANGES+=("${entry}")
      ;;
  esac
done <<<"${COMMIT_LINES}"

VERSION_CLEAN="${CURRENT_TAG#v}"

emit_section() {
  local title="$1"
  shift
  if [[ $# -gt 0 ]]; then
    echo ""
    echo "### ${title}"
    printf '%s\n' "$@"
  fi
}

render() {
  echo "## Caracal ${CURRENT_TAG}"
  if [[ "${CURRENT_TAG}" == *-* ]]; then
    echo ""
    echo "> Pre-release build — changes are compared against the previous stable release."
  fi
  echo ""
  if [[ -n "${PREV_STABLE}" ]]; then
    echo "Changes since previous stable release \`${PREV_STABLE}\`."
  else
    echo "Initial release."
  fi

  emit_section "Android App & UI" "${APP_CHANGES[@]+"${APP_CHANGES[@]}"}"
  emit_section "Runtime, Compositor & GPU" "${RUNTIME_CHANGES[@]+"${RUNTIME_CHANGES[@]}"}"
  emit_section "App Catalog & Guest Environment" "${CATALOG_CHANGES[@]+"${CATALOG_CHANGES[@]}"}"
  emit_section "CI, Build & Scripts" "${CI_CHANGES[@]+"${CI_CHANGES[@]}"}"
  emit_section "Documentation" "${DOC_CHANGES[@]+"${DOC_CHANGES[@]}"}"
  emit_section "Other Changes" "${OTHER_CHANGES[@]+"${OTHER_CHANGES[@]}"}"

  echo ""
  echo "### Downloads"
  echo ""
  echo "| File | Description |"
  echo "| :--- | :--- |"
  echo "| \`caracal-${VERSION_CLEAN}-foss-release.apk\` | Signed universal FOSS release APK (arm64-v8a + x86_64, includes Bridge APK support) |"
  echo "| \`caracal-${VERSION_CLEAN}-play-release.apk\` | Signed universal Play-flavor release APK (arm64-v8a + x86_64) |"
  echo "| \`caracal-${VERSION_CLEAN}-play-release.aab\` | Signed Play-flavor Android App Bundle (arm64-v8a + x86_64) |"
  echo "| \`SHA256SUMS.txt\` | SHA-256 checksums for all release artifacts |"

  if [[ -n "${PREV_STABLE}" && -n "${REPO}" ]]; then
    echo ""
    echo "**Full Changelog**: https://github.com/${REPO}/compare/${PREV_STABLE}...${CURRENT_TAG}"
  fi
}

if [[ -n "${OUT_FILE}" ]]; then
  render > "${OUT_FILE}"
else
  render
fi
