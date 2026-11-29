#!/usr/bin/env bash
set -euo pipefail

# Senritsu (旋律) — Clean Uninstaller
# Usage: ./uninstall.sh [--purge]

PURGE=0
for arg in "$@"; do
    case "${arg}" in
        --purge)
            PURGE=1
            ;;
        -h|--help)
            echo "Usage: $0 [--purge]"
            echo "  --purge   Also remove ~/.config/senritsu and ~/.cache/senritsu"
            exit 0
            ;;
    esac
done

echo "==> Stopping running Senritsu instances..."
pkill -x senritsu 2>/dev/null || true
pkill -x senritsu-auth 2>/dev/null || true
sleep 0.2

if [[ -n "${SUDO_USER:-}" && "${SUDO_USER}" != "root" ]]; then
    TARGET_HOME="$(getent passwd "${SUDO_USER}" | cut -d: -f6 || echo "${HOME}")"
elif [[ -n "${PKEXEC_UID:-}" ]]; then
    TARGET_HOME="$(getent passwd "${PKEXEC_UID}" | cut -d: -f6 || echo "${HOME}")"
else
    TARGET_HOME="${HOME}"
fi

if [[ "${EUID}" -eq 0 ]]; then
    echo "==> Removing system-wide Senritsu files..."
    rm -rf /opt/senritsu
    rm -f /usr/local/bin/senritsu /usr/local/bin/senritsu-auth
    rm -f /usr/share/applications/senritsu.desktop
    rm -f /usr/share/icons/hicolor/256x256/apps/senritsu.png
    if command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database /usr/share/applications 2>/dev/null || true
    fi
    if command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -f -t /usr/share/icons/hicolor 2>/dev/null || true
    fi
fi

if [[ -n "${TARGET_HOME}" && -d "${TARGET_HOME}" ]]; then
    echo "==> Removing user-local Senritsu files..."
    rm -rf "${TARGET_HOME}/.local/share/senritsu"
    rm -f "${TARGET_HOME}/.local/bin/senritsu" "${TARGET_HOME}/.local/bin/senritsu-auth"
    rm -f "${TARGET_HOME}/.local/share/applications/senritsu.desktop"
    rm -f "${TARGET_HOME}/.local/share/icons/hicolor/256x256/apps/senritsu.png"
    if command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database "${TARGET_HOME}/.local/share/applications" 2>/dev/null || true
    fi
    if command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -f -t "${TARGET_HOME}/.local/share/icons/hicolor" 2>/dev/null || true
    fi

    if [[ "${PURGE}" -eq 1 ]]; then
        echo "==> Purging user configuration and cache..."
        rm -rf "${TARGET_HOME}/.config/senritsu" "${TARGET_HOME}/.cache/senritsu"
    fi
fi

echo "==> Senritsu uninstalled cleanly."
