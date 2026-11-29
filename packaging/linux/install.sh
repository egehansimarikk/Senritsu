#!/usr/bin/env bash
set -euo pipefail

# Senritsu (旋律) — Smart Linux Installer & Clean Upgrader
# Preserves user config & session data (~/.config/senritsu) while cleanly removing
# older binaries, symlinks, icons, and desktop entries before installing.

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
APP_BIN="${SCRIPT_DIR}/senritsu"
AUTH_BIN="${SCRIPT_DIR}/senritsu-auth"
ICON_FILE="${SCRIPT_DIR}/senritsu.png"

if [[ ! -f "${APP_BIN}" ]]; then
    echo "Error: 'senritsu' binary not found in ${SCRIPT_DIR}" >&2
    exit 1
fi

echo "==> Stopping any running Senritsu instances..."
pkill -x senritsu 2>/dev/null || true
pkill -x senritsu-auth 2>/dev/null || true
sleep 0.3

# Determine real user home even when invoked via sudo / pkexec
if [[ -n "${SUDO_USER:-}" && "${SUDO_USER}" != "root" ]]; then
    TARGET_HOME="$(getent passwd "${SUDO_USER}" | cut -d: -f6 || echo "${HOME}")"
elif [[ -n "${PKEXEC_UID:-}" ]]; then
    TARGET_HOME="$(getent passwd "${PKEXEC_UID}" | cut -d: -f6 || echo "${HOME}")"
else
    TARGET_HOME="${HOME}"
fi

echo "==> Cleaning up previous installations (preserving ${TARGET_HOME}/.config/senritsu)..."
if [[ "${EUID}" -eq 0 ]]; then
    rm -rf /opt/senritsu
    rm -f /usr/local/bin/senritsu /usr/local/bin/senritsu-auth
    rm -f /usr/share/applications/senritsu.desktop
    rm -f /usr/share/icons/hicolor/256x256/apps/senritsu.png
fi

if [[ -n "${TARGET_HOME}" && -d "${TARGET_HOME}" ]]; then
    rm -rf "${TARGET_HOME}/.local/share/senritsu"
    rm -f "${TARGET_HOME}/.local/bin/senritsu" "${TARGET_HOME}/.local/bin/senritsu-auth"
    rm -f "${TARGET_HOME}/.local/share/applications/senritsu.desktop"
    rm -f "${TARGET_HOME}/.local/share/icons/hicolor/256x256/apps/senritsu.png"
fi

if [[ "${EUID}" -eq 0 ]]; then
    INSTALL_DIR="/opt/senritsu"
    BIN_DIR="/usr/local/bin"
    APP_DIR="/usr/share/applications"
    ICON_DIR="/usr/share/icons/hicolor/256x256/apps"
    ICON_THEME_DIR="/usr/share/icons/hicolor"
else
    INSTALL_DIR="${TARGET_HOME}/.local/share/senritsu"
    BIN_DIR="${TARGET_HOME}/.local/bin"
    APP_DIR="${TARGET_HOME}/.local/share/applications"
    ICON_DIR="${TARGET_HOME}/.local/share/icons/hicolor/256x256/apps"
    ICON_THEME_DIR="${TARGET_HOME}/.local/share/icons/hicolor"
fi

echo "==> Installing Senritsu to ${INSTALL_DIR}..."
mkdir -p "${INSTALL_DIR}" "${BIN_DIR}" "${APP_DIR}" "${ICON_DIR}"

install -m 755 "${APP_BIN}" "${INSTALL_DIR}/senritsu"
ln -sf "${INSTALL_DIR}/senritsu" "${BIN_DIR}/senritsu"

if [[ -f "${AUTH_BIN}" ]]; then
    install -m 755 "${AUTH_BIN}" "${INSTALL_DIR}/senritsu-auth"
    ln -sf "${INSTALL_DIR}/senritsu-auth" "${BIN_DIR}/senritsu-auth"
fi

if [[ -f "${ICON_FILE}" ]]; then
    install -m 644 "${ICON_FILE}" "${ICON_DIR}/senritsu.png"
fi

if [[ -f "${SCRIPT_DIR}/uninstall.sh" ]]; then
    install -m 755 "${SCRIPT_DIR}/uninstall.sh" "${INSTALL_DIR}/uninstall.sh"
fi

cat > "${APP_DIR}/senritsu.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Senritsu
GenericName=YouTube Music Player
Comment=Native Rust YouTube Music desktop client (旋律)
Exec=${BIN_DIR}/senritsu
Icon=senritsu
Terminal=false
Categories=AudioVideo;Audio;Player;Music;
Keywords=music;youtube;ytmusic;audio;senritsu;
StartupWMClass=senritsu
EOF
chmod 644 "${APP_DIR}/senritsu.desktop"

if command -v update-desktop-database >/dev/null 2>&1; then
    update-desktop-database "${APP_DIR}" 2>/dev/null || true
fi
if command -v gtk-update-icon-cache >/dev/null 2>&1; then
    gtk-update-icon-cache -f -t "${ICON_THEME_DIR}" 2>/dev/null || true
fi

echo "==> Senritsu installed successfully! Run '${BIN_DIR}/senritsu' or launch from your app menu."
