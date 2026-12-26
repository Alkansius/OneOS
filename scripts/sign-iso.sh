#!/usr/bin/env bash
# Sign the built OneOS Live ISO with the EON OS / OneOS GPG release key.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"

ISO_PATH="${1:-${PROJECT_DIR}/out/OneOS.iso}"
GPG_KEY="${GPG_KEY:-414C1CED1AFD8F22A46A5F4844112BC76C978871}"

if [ "$(id -u)" -eq 0 ]; then
    echo "[sign-iso] ERROR: Do not run with sudo — run as your normal user so GPG can access ~/.gnupg." >&2
    exit 1
fi

if [ ! -f "$ISO_PATH" ]; then
    echo "[sign-iso] ERROR: ISO file not found: ${ISO_PATH}" >&2
    exit 1
fi

OUT_DIR="$(cd "$(dirname "$ISO_PATH")" && pwd)"
ISO_NAME="$(basename "$ISO_PATH")"

if [ ! -w "$OUT_DIR" ]; then
    echo "[sign-iso] ERROR: Output directory is not writable by ${USER}: ${OUT_DIR}" >&2
    echo "[sign-iso] Run first: sudo chown -R \"${USER}:${USER}\" \"${OUT_DIR}\"" >&2
    exit 1
fi

if ! command -v gpg >/dev/null 2>&1; then
    echo "[sign-iso] ERROR: 'gpg' is not installed." >&2
    exit 1
fi

if ! gpg --list-secret-keys "$GPG_KEY" >/dev/null 2>&1; then
    echo "[sign-iso] ERROR: GPG secret key not found: ${GPG_KEY}" >&2
    exit 1
fi

echo "[sign-iso] Generating SHA256SUMS for ${ISO_NAME}..."
(
    cd "$OUT_DIR"
    sha256sum "$ISO_NAME" > SHA256SUMS
    cp -f SHA256SUMS "${ISO_NAME}.sha256"

    echo "[sign-iso] Signing SHA256SUMS with key ${GPG_KEY}..."
    gpg --yes --armor --detach-sign --local-user "$GPG_KEY" --output SHA256SUMS.asc SHA256SUMS

    echo "[sign-iso] Exporting public key oneos-release.asc..."
    gpg --armor --export "$GPG_KEY" > oneos-release.asc

    echo "[sign-iso] Verifying signature and checksum..."
    gpg --verify SHA256SUMS.asc SHA256SUMS
    sha256sum -c SHA256SUMS --ignore-missing
)

echo "[sign-iso] Done. Signed artifacts in ${OUT_DIR}:"
echo "  - ${OUT_DIR}/${ISO_NAME}"
echo "  - ${OUT_DIR}/SHA256SUMS"
echo "  - ${OUT_DIR}/SHA256SUMS.asc"
echo "  - ${OUT_DIR}/oneos-release.asc"
echo "  - Fingerprint: 414C 1CED 1AFD 8F22 A46A  5F48 4411 2BC7 6C97 8871"
