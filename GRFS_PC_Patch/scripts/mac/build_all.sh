#!/usr/bin/env bash
# Cross-builds the patch's Windows binaries on macOS (no Windows or Visual Studio needed):
#   rust   -> ubiorbitapi_r2_loader.dll + uplay_r1_loader.dll (i686) and crosscom-server.exe (x86_64)
#   asi    -> plugins\FutureSoldierFix.asi (x86, CMake + clang-cl)
#   bridge -> grfsfix_steam_bridge.exe (x64, clang-cl, Steamworks headers in _MacDev/steamworks_sdk)
#
# Usage:  GRFS_PC_Patch/scripts/mac/build_all.sh [--deploy] [--drop] [rust] [asi] [bridge]
#         (no part named = all three; --deploy copies the results into the game folder, keeping a
#          one-time copy of the previously deployed binaries in _MacDev/backup_deployed/;
#          --drop makes the green overwrite patch for the Windows test PC: GRFS_PC_Patch/dist/
#          GRFS-PC-Fix-TestDrop/GameFolder (all five binaries, laid out like the game folder) +
#          templates/ + README.txt, and the same zipped as GRFS-PC-Fix-TestDrop.zip)
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=env.sh
source "$here/env.sh"

deploy=0
drop=0
parts=()
for arg in "$@"; do
    case "$arg" in
        --deploy) deploy=1 ;;
        --drop) drop=1 ;;
        rust|asi|bridge) parts+=("$arg") ;;
        *) echo "usage: $0 [--deploy] [--drop] [rust] [asi] [bridge]" >&2; exit 2 ;;
    esac
done
[ ${#parts[@]} -eq 0 ] && parts=(rust asi bridge)

want() { local p; for p in "${parts[@]}"; do [ "$p" = "$1" ] && return 0; done; return 1; }

rel_orbit="$CARGO_TARGET_DIR/i686-pc-windows-msvc/release"
rel_server="$CARGO_TARGET_DIR/x86_64-pc-windows-msvc/release"
asi_dir="$GRFS_BUILD/asi_x86"
asi_out="$asi_dir/FutureSoldierFix.asi"
bridge_dir="$GRFS_BUILD/bridge_x64"
bridge_out="$bridge_dir/grfsfix_steam_bridge.exe"

if want rust; then
    echo "== Rust: client DLLs (i686) + crosscom-server (x86_64)"
    (cd "$GRFS_CROSSCOM" &&
        cargo build --locked --release --target i686-pc-windows-msvc -p crosscom-orbit -p crosscom-uplay &&
        cargo build --locked --release --target x86_64-pc-windows-msvc -p crosscom-server &&
        python3 scripts/check-exports.py "$rel_orbit/ubiorbitapi_r2_loader.dll")
fi

if want asi; then
    echo "== C++: FutureSoldierFix.asi (x86)"
    if [ ! -f "$asi_dir/CMakeCache.txt" ]; then
        cmake -S "$GRFS_FSF" -B "$asi_dir" -G "Unix Makefiles" \
            -DCMAKE_TOOLCHAIN_FILE="$here/clang-cl-x86.cmake" -DCMAKE_BUILD_TYPE=Release
    fi
    cmake --build "$asi_dir" -j "$(sysctl -n hw.ncpu 2>/dev/null || echo 8)"
fi

if want bridge; then
    echo "== C++: grfsfix_steam_bridge.exe (x64)"
    sdk="$GRFS_MD/steamworks_sdk"
    [ -f "$sdk/public/steam/steam_api.h" ] || { echo "missing $sdk (run setup_macdev.sh)" >&2; exit 1; }
    mkdir -p "$bridge_dir"
    # Import library made from the steam_api64.dll the game ships (exact export set of that DLL).
    implib="$bridge_dir/steam_api64.lib"
    if [ ! -f "$implib" ] || [ "$GRFS_GAME/steam_api64.dll" -nt "$implib" ]; then
        {
            echo "LIBRARY steam_api64.dll"
            echo "EXPORTS"
            llvm-readobj --coff-exports "$GRFS_GAME/steam_api64.dll" | sed -n 's/^ *Name: \(.*\)$/    \1/p'
        } > "$bridge_dir/steam_api64.def"
        llvm-dlltool -m i386:x86-64 -d "$bridge_dir/steam_api64.def" -l "$implib"
    fi
    x="$GRFS_MD/xwin"
    clang-cl --target=x86_64-pc-windows-msvc /nologo /O2 /EHsc /std:c++20 /MT /utf-8 \
        -Wno-unused-command-line-argument -fuse-ld=lld-link \
        /imsvc "$x/crt/include" /imsvc "$x/sdk/include/ucrt" /imsvc "$x/sdk/include/um" /imsvc "$x/sdk/include/shared" \
        /I "$sdk/public" \
        "$GRFS_FSF/src/steam_bridge/steam_bridge.cpp" \
        /Fo"$bridge_dir/steam_bridge.obj" /Fe"$bridge_out" \
        /link /libpath:"$x/crt/lib/x86_64" /libpath:"$x/sdk/lib/um/x86_64" /libpath:"$x/sdk/lib/ucrt/x86_64" \
        "$implib" ws2_32.lib winmm.lib advapi32.lib
fi

if [ "$deploy" = 1 ]; then
    echo "== Deploy into $GRFS_GAME"
    backup="$GRFS_MACDEV/backup_deployed"
    keep() { # one-time copy of what was deployed before the first Mac build
        local rel="$1"
        if [ -f "$GRFS_GAME/$rel" ] && [ ! -f "$backup/$rel" ]; then
            mkdir -p "$(dirname "$backup/$rel")"
            cp -p "$GRFS_GAME/$rel" "$backup/$rel"
        fi
    }
    put() { keep "$2"; cp "$1" "$GRFS_GAME/$2"; echo "   $2"; }
    if want rust; then
        put "$rel_orbit/ubiorbitapi_r2_loader.dll" "ubiorbitapi_r2_loader.dll"
        put "$rel_orbit/uplay_r1_loader.dll" "uplay_r1_loader.dll"
        put "$rel_server/crosscom-server.exe" "GRFSFIX_Server/crosscom-server.exe"
    fi
    want asi && put "$asi_out" "plugins/FutureSoldierFix.asi"
    want bridge && put "$bridge_out" "grfsfix_steam_bridge.exe"
fi
if [ "$drop" = 1 ]; then
    # The green overwrite patch for the Windows test PC: GameFolder\ mirrors the game folder, so
    # its contents are copied over the install (replace all); nothing else in the install changes.
    out="$GRFS_REPO/dist/GRFS-PC-Fix-TestDrop"
    zip_out="$out.zip"
    echo "== Test drop -> $out (+ .zip)"
    for f in "$rel_orbit/ubiorbitapi_r2_loader.dll" "$rel_orbit/uplay_r1_loader.dll" \
        "$rel_server/crosscom-server.exe" "$asi_out" "$bridge_out"; do
        [ -f "$f" ] || { echo "missing $f: build all three parts first" >&2; exit 1; }
    done
    rm -rf "$out" "$zip_out"
    game="$out/GameFolder"
    mkdir -p "$game/plugins" "$game/GRFSFIX_Server" "$out/templates"
    cp "$rel_orbit/ubiorbitapi_r2_loader.dll" "$rel_orbit/uplay_r1_loader.dll" "$bridge_out" "$game/"
    cp "$rel_server/crosscom-server.exe" "$game/GRFSFIX_Server/"
    cp "$asi_out" "$game/plugins/"
    # Templates only: copying them over would reset the tester's own name and settings.
    cp "$GRFS_REPO/configs/crosscom.toml" "$GRFS_REPO/configs/FutureSoldierFix.ini" "$out/templates/"
    {
        printf '\xef\xbb\xbf'
        printf 'GRFS PC 修复 测试覆盖补丁（在 Mac 上编译于 %s）\r\n' "$(date '+%Y-%m-%d %H:%M')"
        printf '\r\n'
        printf '安装：先退出游戏，把 GameFolder 文件夹里的全部内容复制到游戏根目录\r\n'
        printf '（Future Soldier DX11.exe 所在的文件夹），提示重名时选择“替换”。\r\n'
        printf '只替换下列 5 个文件，你的 crosscom.toml、FutureSoldierFix.ini、存档都不会被改动。\r\n'
        printf 'templates 文件夹里是当前默认配置，仅供对照，不要覆盖。\r\n'
        printf '\r\n'
        printf 'SHA-256（前 16 位）  文件\r\n'
        (cd "$game" && find . -type f | sort | while read -r f; do
            printf '%s  %s\r\n' "$(shasum -a 256 "$f" | cut -c1-16)" "$(printf '%s' "${f#./}" | tr '/' '\\')"
        done)
    } > "$out/README.txt"
    # Python's zipfile: no __MACOSX entries, and UTF-8-flagged names.
    (cd "$GRFS_REPO/dist" && python3 -I -c 'import pathlib, sys, zipfile
root = pathlib.Path(sys.argv[1])
with zipfile.ZipFile(sys.argv[2], "w", zipfile.ZIP_DEFLATED) as z:
    for p in sorted(root.rglob("*")):
        if p.is_file() and p.name != ".DS_Store":
            z.write(p, p.as_posix())' "$(basename "$out")" "$(basename "$zip_out")")
    find "$out" -type f ! -name .DS_Store | sed "s|^$GRFS_REPO/||"
    echo "   $(basename "$zip_out"): $(du -h "$zip_out" | cut -f1)"
fi
echo "done."
