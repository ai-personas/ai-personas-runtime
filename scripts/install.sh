#!/bin/sh
# One-command installer for AI Personas / Persona Studio on Linux and macOS.
# Downloads the latest verified prebuilt bundle from GitHub Releases, checks
# SHA256SUMS, and registers the desktop launcher icon so Persona Studio can be
# opened with one click from your Applications menu (no browser warning).
#
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/ai-personas/ai-personas-runtime/main/scripts/install.sh | sh
#   curl -fsSL https://raw.githubusercontent.com/ai-personas/ai-personas-runtime/main/scripts/install.sh | AI_PERSONAS_RELEASE=v0.3.0 sh
set -eu

REPO=${AI_PERSONAS_REPO:-ai-personas/ai-personas-runtime}
TAG=${AI_PERSONAS_RELEASE:-latest-build}

os=$(uname -s)
arch=$(uname -m)
case "$os-$arch" in
    Linux-x86_64)  platform=linux-x86_64 ;;
    Linux-aarch64|Linux-arm64) platform=linux-aarch64 ;;
    Darwin-arm64)  platform=macos-arm64 ;;
    Darwin-x86_64) platform=macos-x86_64 ;;
    *)
        printf 'Unsupported platform: %s-%s\n' "$os" "$arch" >&2
        exit 1
        ;;
esac

archive="ai-personas-${platform}.tar.gz"
base_url="https://github.com/${REPO}/releases/download/${TAG}"

stage=$(mktemp -d "${TMPDIR:-/tmp}/ai-personas-install.XXXXXX")
trap 'rm -rf "$stage"' EXIT
trap 'exit 1' HUP INT TERM

printf 'Downloading %s (%s)...\n' "$archive" "$TAG"
curl -fsSL --retry 2 "${base_url}/${archive}" -o "${stage}/${archive}"
curl -fsSL --retry 2 "${base_url}/SHA256SUMS" -o "${stage}/SHA256SUMS"

expected=$(awk -v f="$archive" '$2 == f { print $1 }' "${stage}/SHA256SUMS")
[ -n "$expected" ] || { printf 'Could not find %s in SHA256SUMS.\n' "$archive" >&2; exit 1; }
if command -v sha256sum >/dev/null 2>&1; then
    actual=$(sha256sum "${stage}/${archive}" | awk '{print $1}')
else
    actual=$(shasum -a 256 "${stage}/${archive}" | awk '{print $1}')
fi
[ "$actual" = "$expected" ] || {
    printf 'SHA-256 mismatch for %s (expected %s, got %s)\n' "$archive" "$expected" "$actual" >&2
    exit 1
}

tar -xzf "${stage}/${archive}" -C "$stage"
extracted="${stage}/ai-personas-${platform}"

if [ "$os" = "Linux" ]; then
    install_dir="${XDG_DATA_HOME:-$HOME/.local/share}/ai-personas"
    bin_dir="$HOME/.local/bin"
    apps_dir="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
    icons_dir="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/scalable/apps"

    mkdir -p "$bin_dir" "$apps_dir" "$icons_dir" "$(dirname "$install_dir")"
    rm -rf "${install_dir}.next"
    mv "$extracted" "${install_dir}.next"
    rm -rf "$install_dir"
    mv "${install_dir}.next" "$install_dir"

    ln -sf "$install_dir/bin/personas-desktop" "$bin_dir/personas-desktop"
    ln -sf "$install_dir/bin/ai-personas" "$bin_dir/ai-personas"
    ln -sf "$install_dir/bin/personas" "$bin_dir/personas"

    cat > "$apps_dir/org.ai-personas.desktop.desktop" <<DESKTOP
[Desktop Entry]
Version=1.0
Type=Application
Name=Persona Studio
Comment=Create personas, work together, and follow their results
Exec=${install_dir}/bin/personas-desktop %F
Icon=org.ai-personas.desktop
Terminal=false
Categories=Office;Utility;Development;
StartupWMClass=org.ai-personas.desktop
DESKTOP
    chmod 644 "$apps_dir/org.ai-personas.desktop.desktop"
    cp "$install_dir/share/icons/hicolor/scalable/apps/org.ai-personas.desktop.svg" \
        "$icons_dir/org.ai-personas.desktop.svg"

    if command -v update-desktop-database >/dev/null 2>&1; then
        update-desktop-database -q "$apps_dir" || true
    fi
    if command -v gtk-update-icon-cache >/dev/null 2>&1; then
        gtk-update-icon-cache -q -t -f "${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor" || true
    fi

    printf '\nInstalled Persona Studio to %s\n' "$install_dir"
    printf 'Open "Persona Studio" from your Applications menu, or run:\n  %s/personas-desktop\n' "$bin_dir"
else
    app_dest="/Applications/Personas.app"
    if [ ! -w "/Applications" ]; then
        app_dest="$HOME/Applications/Personas.app"
        mkdir -p "$HOME/Applications"
    fi
    rm -rf "$app_dest"
    mv "$extracted/Personas.app" "$app_dest"
    printf '\nInstalled Persona Studio to %s\n' "$app_dest"
    printf 'Launch with: open "%s"\n' "$app_dest"
fi
