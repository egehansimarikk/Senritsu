#!/usr/bin/env bash
set -euo pipefail

VERSION="0.1.0"
ARCH="${ARCH:-amd64}"
PKG_NAME="senritsu_${VERSION}_${ARCH}"
STAGE_DIR="target/packaging/deb/${PKG_NAME}"

echo "[Senritsu] Building release binaries (main native app + isolated one-shot auth helper)..."
cargo build --release

rm -rf "${STAGE_DIR}"
mkdir -p "${STAGE_DIR}/DEBIAN"
mkdir -p "${STAGE_DIR}/usr/bin"
mkdir -p "${STAGE_DIR}/usr/share/applications"
mkdir -p "${STAGE_DIR}/usr/share/icons/hicolor/scalable/apps"

cp target/release/senritsu "${STAGE_DIR}/usr/bin/senritsu"
cp target/release/senritsu-auth "${STAGE_DIR}/usr/bin/senritsu-auth"
cp packaging/linux/senritsu.desktop "${STAGE_DIR}/usr/share/applications/senritsu.desktop"
cp assets/brand/senritsu-logo.svg "${STAGE_DIR}/usr/share/icons/hicolor/scalable/apps/senritsu.svg"

cat > "${STAGE_DIR}/DEBIAN/control" <<EOF
Package: senritsu
Version: ${VERSION}
Section: sound
Priority: optional
Architecture: ${ARCH}
Depends: libasound2 | libasound2t64, libdbus-1-3, libwebkit2gtk-4.1-0
Maintainer: Senritsu Contributors <maintainers@senritsu.io>
Description: Senritsu (旋律) — Native Rust YouTube Music desktop client
 Pure native Rust GPU-accelerated YouTube Music client with anime themes,
 10-band parametric EQ, MPRIS2 D-Bus integration, and isolated one-shot login helper.
EOF

dpkg-deb --build "${STAGE_DIR}"
echo "[Senritsu] Package created: ${STAGE_DIR}.deb"

TAR_OUT="target/packaging/${PKG_NAME}.tar.gz"
tar -czf "${TAR_OUT}" -C "${STAGE_DIR}/usr" bin share
echo "[Senritsu] Archive created: ${TAR_OUT}"
