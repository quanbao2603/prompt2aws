#!/usr/bin/env sh
# Cross-platform POSIX installer for prompt2aws (CLI, Local Web Server, MCP Server).
# Always verifies SHA256SUMS.txt before extracting or installing binaries.
set -eu

REPO="${PROMPT2AWS_REPO:-quanbao2603/prompt2aws}"
VERSION="${PROMPT2AWS_VERSION:-latest}"
INSTALL_DIR="${PROMPT2AWS_INSTALL_DIR:-$HOME/.local/bin}"
VERIFY_COSIGN="${PROMPT2AWS_VERIFY_COSIGN:-0}"

need_cmd() {
  if ! command -v "$1" >/dev/null 2>&1; then
    echo "error: required command '$1' not found" >&2
    exit 1
  fi
}

need_cmd uname
need_cmd tar
need_cmd mktemp

if command -v curl >/dev/null 2>&1; then
  fetch() { curl -fsSL --proto '=https' --tlsv1.2 "$1" -o "$2"; }
elif command -v wget >/dev/null 2>&1; then
  fetch() { wget -qO "$2" "$1"; }
else
  echo "error: neither curl nor wget is installed" >&2
  exit 1
fi

sha256_check() {
  sum_file="$1"
  target_file="$2"
  if command -v sha256sum >/dev/null 2>&1; then
    (cd "$(dirname "$target_file")" && grep " $(basename "$target_file")\$" "$sum_file" | sha256sum -c -)
  elif command -v shasum >/dev/null 2>&1; then
    (cd "$(dirname "$target_file")" && grep " $(basename "$target_file")\$" "$sum_file" | shasum -a 256 -c -)
  else
    echo "error: sha256sum or shasum is required for checksum verification" >&2
    exit 1
  fi
}

os="$(uname -s)"
arch="$(uname -m)"
case "$os:$arch" in
  Linux:x86_64|Linux:amd64)
    target="x86_64-unknown-linux-gnu"
    ;;
  Linux:aarch64|Linux:arm64)
    target="aarch64-unknown-linux-gnu"
    ;;
  Darwin:arm64|Darwin:aarch64)
    target="aarch64-apple-darwin"
    ;;
  Darwin:x86_64)
    target="x86_64-apple-darwin"
    ;;
  *)
    echo "error: unsupported platform '$os/$arch'; install via 'cargo install prompt2aws-cli'" >&2
    exit 1
    ;;
esac

if [ "$VERSION" = "latest" ]; then
  base_url="https://github.com/${REPO}/releases/latest/download"
else
  case "$VERSION" in
    v*) tag="$VERSION" ;;
    *) tag="v${VERSION}" ;;
  esac
  base_url="https://github.com/${REPO}/releases/download/${tag}"
fi

archive="prompt2aws-${target}.tar.gz"
tmp_dir="$(mktemp -d)"
trap 'rm -rf "$tmp_dir"' EXIT INT TERM

echo "Downloading ${archive} and SHA256SUMS.txt..."
fetch "${base_url}/${archive}" "${tmp_dir}/${archive}"
fetch "${base_url}/SHA256SUMS.txt" "${tmp_dir}/SHA256SUMS.txt"

echo "Verifying SHA-256 digest..."
sha256_check "${tmp_dir}/SHA256SUMS.txt" "${tmp_dir}/${archive}"

if [ "$VERIFY_COSIGN" = "1" ] && command -v gh >/dev/null 2>&1; then
  echo "Verifying GitHub artifact attestation..."
  gh attestation verify "${tmp_dir}/${archive}" --repo "${REPO}"
fi

tar -xzf "${tmp_dir}/${archive}" -C "${tmp_dir}"
mkdir -p "${INSTALL_DIR}"

stage="${tmp_dir}/prompt2aws-${target}"
for bin in prompt2aws prompt2aws-server prompt2aws-mcp; do
  if [ -f "${stage}/${bin}" ]; then
    install -m 0755 "${stage}/${bin}" "${INSTALL_DIR}/${bin}"
  fi
done

echo "Installed prompt2aws, prompt2aws-server, and prompt2aws-mcp into ${INSTALL_DIR}."
case ":${PATH}:" in
  *:"${INSTALL_DIR}":*) ;;
  *) echo "Note: add '${INSTALL_DIR}' to PATH before running 'prompt2aws'." ;;
esac
