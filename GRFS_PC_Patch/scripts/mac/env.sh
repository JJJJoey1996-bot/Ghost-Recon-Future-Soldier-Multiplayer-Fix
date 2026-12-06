# GRFS PC Patch — macOS cross-build + Wine environment.
#
# Usage (bash or zsh):   source "GRFS_PC_Patch/scripts/mac/env.sh"
#
# Everything lives in <game>/_MacDev (made by setup_macdev.sh): its own Rust toolchain
# (RUSTUP_HOME/CARGO_HOME), LLVM (clang-cl, lld-link, llvm-lib, llvm-rc), the MSVC CRT + Windows SDK
# laid out by xwin, and a portable Wine with its prefix. Nothing is installed system-wide.
#
# The game folder's name has spaces and an apostrophe, and cc-rs / RUSTFLAGS split their flags on
# spaces, so every flag below goes through a space-free symlink to _MacDev ($GRFS_MD).

if [ -n "${BASH_SOURCE[0]:-}" ]; then
    _grfs_env_src="${BASH_SOURCE[0]}"
elif [ -n "${ZSH_VERSION:-}" ]; then
    eval '_grfs_env_src="${(%):-%x}"'
else
    _grfs_env_src="$0"
fi
GRFS_REPO="$(cd "$(dirname "$_grfs_env_src")/../.." && pwd)"
GRFS_GAME="$(cd "$GRFS_REPO/.." && pwd)"
GRFS_MACDEV="$GRFS_GAME/_MacDev"
GRFS_FSF="$GRFS_REPO/src/futuresoldierfix"
GRFS_CROSSCOM="$GRFS_GAME/cross-com-enhanced"
unset _grfs_env_src
export GRFS_REPO GRFS_GAME GRFS_MACDEV GRFS_FSF GRFS_CROSSCOM

# Space-free alias of _MacDev (recreated on every source; costs nothing).
_grfs_tmp="${TMPDIR:-/tmp}"
GRFS_MD="${_grfs_tmp%/}/grfs_macdev"
unset _grfs_tmp
ln -sfn "$GRFS_MACDEV" "$GRFS_MD" 2>/dev/null || true
export GRFS_MD

# Rust (separate from ~/.rustup; rust-toolchain.toml pins nightly-2025-10-15).
export RUSTUP_HOME="$GRFS_MACDEV/rustup"
export CARGO_HOME="$GRFS_MACDEV/cargo"
# Build outputs stay in _MacDev too (cross-com-enhanced/ and the repo keep sources only).
export CARGO_TARGET_DIR="$GRFS_MACDEV/target"
export GRFS_BUILD="$GRFS_MACDEV/build"
export PATH="$GRFS_MACDEV/llvm/bin:$GRFS_MACDEV/tools/bin:$CARGO_HOME/bin:$HOME/.cargo/bin:$PATH"

# MSVC targets through clang-cl / lld-link / llvm-lib and xwin's CRT + SDK.
_grfs_x="$GRFS_MD/xwin"
for _grfs_pair in "i686-pc-windows-msvc:x86" "x86_64-pc-windows-msvc:x86_64"; do
    _grfs_t="${_grfs_pair%%:*}"
    _grfs_a="${_grfs_pair##*:}"
    _grfs_e="$(printf '%s' "$_grfs_t" | tr '-' '_')"
    _grfs_E="$(printf '%s' "$_grfs_e" | tr '[:lower:]' '[:upper:]')"
    _grfs_cl="--target=$_grfs_t -Wno-unused-command-line-argument -fuse-ld=lld-link /imsvc$_grfs_x/crt/include /imsvc$_grfs_x/sdk/include/ucrt /imsvc$_grfs_x/sdk/include/um /imsvc$_grfs_x/sdk/include/shared"
    export "CC_$_grfs_e=clang-cl" "CXX_$_grfs_e=clang-cl" "AR_$_grfs_e=llvm-lib"
    export "CFLAGS_$_grfs_e=$_grfs_cl" "CXXFLAGS_$_grfs_e=$_grfs_cl /EHsc"
    export "CARGO_TARGET_${_grfs_E}_LINKER=lld-link"
    export "CARGO_TARGET_${_grfs_E}_RUSTFLAGS=-C target-feature=+crt-static -Lnative=$_grfs_x/crt/lib/$_grfs_a -Lnative=$_grfs_x/sdk/lib/um/$_grfs_a -Lnative=$_grfs_x/sdk/lib/ucrt/$_grfs_a"
done
unset _grfs_x _grfs_pair _grfs_t _grfs_a _grfs_e _grfs_E _grfs_cl
export RC=llvm-rc

# Wine (portable, in _MacDev/wine) and its prefix (the C: drive) in _MacDev/wineprefix.
GRFS_WINE_ROOT="$GRFS_MACDEV/wine/Wine Staging.app/Contents/Resources/wine"
export GRFS_WINE_ROOT
export WINEPREFIX="$GRFS_MACDEV/wineprefix"
export WINEARCH=win64
export PATH="$GRFS_WINE_ROOT/bin:$PATH"
: "${WINEDEBUG:=-all}"
export WINEDEBUG
# Run Windows unit tests / tools of the cross builds under Wine.
export CARGO_TARGET_I686_PC_WINDOWS_MSVC_RUNNER=wine
export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUNNER=wine
