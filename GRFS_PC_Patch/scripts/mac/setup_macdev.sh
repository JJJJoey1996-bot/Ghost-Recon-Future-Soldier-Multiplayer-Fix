#!/usr/bin/env bash
# One-time setup of the macOS (Apple Silicon) dev + test environment, all inside <game>/_MacDev
# (about 3.5 GB; delete the folder to remove everything). Re-running skips what is already there.
#
#   GRFS_PC_Patch/scripts/mac/setup_macdev.sh            # everything below
#   GRFS_PC_Patch/scripts/mac/setup_macdev.sh rust llvm  # only some steps
#
# Steps:
#   rust        Rust nightly-2025-10-15 + i686/x86_64-pc-windows-msvc targets (RUSTUP_HOME=_MacDev/rustup)
#   llvm        clang-cl, lld-link, llvm-lib, llvm-rc, llvm-dlltool, llvm-readobj (official LLVM release)
#   msvc        MSVC CRT + Windows SDK for x86/x64 via xwin. THIS ACCEPTS MICROSOFT'S VISUAL STUDIO
#               LICENSE TERMS (https://go.microsoft.com/fwlink/?LinkId=2086102) on your behalf.
#   steamworks  Steamworks SDK headers (from the steamworks-sys crate) for grfsfix_steam_bridge.exe
#   wine        Wine Staging (Gcenx macOS build, runs 32-bit games via WoW64) + prefix in _MacDev/wineprefix
#   dxvk        DXVK-macOS (D3D11 -> Vulkan -> Metal) for the DX11 build; the DX9 build needs nothing
# Needs: Rosetta 2 (for Wine), curl, python3; zstd is used when present (else the larger .tar.xz).
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=env.sh
source "$here/env.sh"

TOOLCHAIN="nightly-2025-10-15"
LLVM_VER="23.1.5"
XWIN_VER="0.10.0"
STEAMWORKS_SYS_VER="0.13.0"
WINE_VER="11.21"
DXVK_TAG="v1.10.3-20230507"
DXVK_ASSET="dxvk-macOS-async-v1.10.3-20230507.tar.gz"

dl="$GRFS_MACDEV/downloads"
mkdir -p "$dl" "$GRFS_MACDEV/logs" "$GRFS_MACDEV/tools/bin"

fetch() { # url file
    [ -s "$2" ] && return 0
    curl -fL --retry 3 -o "$2.part" "$1"
    mv "$2.part" "$2"
}

step_rust() {
    if [ -x "$RUSTUP_HOME/toolchains/$TOOLCHAIN-aarch64-apple-darwin/bin/rustc" ]; then
        echo "rust: ok"; return
    fi
    if ! command -v rustup >/dev/null 2>&1; then
        # rustup itself, installed into _MacDev/cargo/bin (no shell profile changes).
        curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --no-modify-path --default-toolchain none
        export PATH="$CARGO_HOME/bin:$PATH"
    fi
    rustup toolchain install "$TOOLCHAIN" --profile minimal -c rustfmt \
        -t i686-pc-windows-msvc -t x86_64-pc-windows-msvc
}

step_llvm() {
    if [ -x "$GRFS_MACDEV/llvm/bin/lld" ] && [ -x "$GRFS_MACDEV/llvm/bin/clang-cl" ]; then
        echo "llvm: ok"; return
    fi
    local p="LLVM-$LLVM_VER-macOS-ARM64" base="https://github.com/llvm/llvm-project/releases/download/llvmorg-$LLVM_VER"
    local want=("$p/bin/clang" "$p/bin/clang-[0-9]*" "$p/bin/clang-cl" "$p/bin/clang++" "$p/bin/lld" "$p/bin/lld-link"
        "$p/bin/ld.lld" "$p/bin/llvm-ar" "$p/bin/llvm-lib" "$p/bin/llvm-ranlib" "$p/bin/llvm-rc" "$p/bin/llvm-cvtres"
        "$p/bin/llvm-dlltool" "$p/bin/llvm-objdump" "$p/bin/llvm-readobj" "$p/bin/llvm-nm" "$p/bin/llvm-mt"
        "$p/bin/llvm-strip" "$p/bin/llvm-objcopy" "$p/bin/llvm-pdbutil" "$p/lib/clang")
    mkdir -p "$GRFS_MACDEV/llvm"
    if command -v zstd >/dev/null 2>&1; then
        fetch "$base/$p.tar.zst" "$dl/$p.tar.zst"
        zstd -dc --long=31 "$dl/$p.tar.zst" | tar -x -C "$GRFS_MACDEV/llvm" --strip-components 1 "${want[@]}"
        rm -f "$dl/$p.tar.zst"
    else
        fetch "$base/$p.tar.xz" "$dl/$p.tar.xz"
        tar -xJf "$dl/$p.tar.xz" -C "$GRFS_MACDEV/llvm" --strip-components 1 "${want[@]}"
        rm -f "$dl/$p.tar.xz"
    fi
}

step_msvc() {
    if [ -f "$GRFS_MACDEV/xwin/crt/lib/x86/libcmt.lib" ] && [ -d "$GRFS_MACDEV/xwin/sdk/lib/um/x86_64" ]; then
        echo "msvc: ok"; return
    fi
    if [ ! -x "$GRFS_MACDEV/tools/bin/xwin" ]; then
        (cd "$GRFS_MACDEV" && CARGO_TARGET_DIR="$GRFS_MACDEV/xwin-build" \
            cargo "+$TOOLCHAIN" install --locked xwin --version "$XWIN_VER" --root "$GRFS_MACDEV/tools")
        rm -rf "$GRFS_MACDEV/xwin-build"
    fi
    echo "msvc: downloading the MSVC CRT + Windows SDK (accepting Microsoft's license terms)"
    "$GRFS_MACDEV/tools/bin/xwin" --accept-license --arch x86,x86_64 --cache-dir "$GRFS_MACDEV/xwin-cache" \
        splat --output "$GRFS_MACDEV/xwin"
    rm -rf "$GRFS_MACDEV/xwin-cache"
}

step_steamworks() {
    if [ -f "$GRFS_MACDEV/steamworks_sdk/public/steam/steam_api.h" ]; then
        echo "steamworks: ok"; return
    fi
    local crate="$dl/steamworks-sys-$STEAMWORKS_SYS_VER.crate" tmp="$dl/steamworks-sys"
    fetch "https://static.crates.io/crates/steamworks-sys/steamworks-sys-$STEAMWORKS_SYS_VER.crate" "$crate"
    rm -rf "$tmp" && mkdir -p "$tmp" && tar -xzf "$crate" -C "$tmp"
    mkdir -p "$GRFS_MACDEV/steamworks_sdk"
    cp -R "$tmp/steamworks-sys-$STEAMWORKS_SYS_VER/lib/steam/public" "$GRFS_MACDEV/steamworks_sdk/"
    rm -rf "$tmp" "$crate"
}

step_wine() {
    if [ ! -x "$GRFS_WINE_ROOT/bin/wine" ]; then
        local f="wine-staging-$WINE_VER-macos-x64.tar.xz"
        fetch "https://github.com/Gcenx/macOS_Wine_builds/releases/download/$WINE_VER/$f" "$dl/$f"
        mkdir -p "$GRFS_MACDEV/wine"
        tar -xf "$dl/$f" -C "$GRFS_MACDEV/wine"
        rm -f "$dl/$f"
    fi
    if [ ! -f "$WINEPREFIX/system.reg" ]; then
        # No Mono/Gecko prompts: the game needs neither.
        WINEDLLOVERRIDES="mscoree,mshtml=" wineboot --init
        wineserver -w
    fi
    echo "wine: $(wine --version), prefix $WINEPREFIX"
}

step_dxvk() {
    local sys="$WINEPREFIX/drive_c/windows/syswow64"
    [ -d "$sys" ] || { echo "dxvk: run the wine step first" >&2; return 1; }
    if [ -f "$sys/dxvk_d3d11.marker" ]; then echo "dxvk: ok"; return; fi
    local tmp="$dl/dxvk"
    fetch "https://github.com/Gcenx/DXVK-macOS/releases/download/$DXVK_TAG/$DXVK_ASSET" "$dl/$DXVK_ASSET"
    rm -rf "$tmp" && mkdir -p "$tmp" && tar -xzf "$dl/$DXVK_ASSET" -C "$tmp"
    local x32
    x32="$(find "$tmp" -type d -name x32 | head -n 1)"
    [ -n "$x32" ] || { echo "dxvk: no x32 folder in $DXVK_ASSET" >&2; return 1; }
    # 32-bit d3d11/dxgi only (the game is 32-bit); d3d9 stays Wine's own. Used only when
    # run_game.sh dx11 sets WINEDLLOVERRIDES=d3d11,dxgi=n,b.
    for dll in d3d11.dll dxgi.dll d3d10core.dll; do
        [ -f "$x32/$dll" ] && cp "$x32/$dll" "$sys/$dll"
    done
    echo "$DXVK_ASSET" > "$sys/dxvk_d3d11.marker"
    rm -rf "$tmp" "$dl/$DXVK_ASSET"
}

steps=("$@")
[ ${#steps[@]} -eq 0 ] && steps=(rust llvm msvc steamworks wine dxvk)
for s in "${steps[@]}"; do
    case "$s" in
        rust|llvm|msvc|steamworks|wine|dxvk) "step_$s" ;;
        *) echo "unknown step: $s" >&2; exit 2 ;;
    esac
done
echo "_MacDev: $(du -sh "$GRFS_MACDEV" | cut -f1)"
