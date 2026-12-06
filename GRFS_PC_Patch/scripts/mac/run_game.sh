#!/usr/bin/env bash
# Starts the game on this Mac under the portable Wine in _MacDev (prefix: _MacDev/wineprefix).
#
#   GRFS_PC_Patch/scripts/mac/run_game.sh          # DX9 build (Wine's own Direct3D 9; the one to test with)
#   GRFS_PC_Patch/scripts/mac/run_game.sh dx11     # DX11 build through DXVK-macOS (setup_macdev.sh dxvk; experimental: on
#                                                   # an M-series Mac DXVK can't create the D3D11 device, the game crashes)
#   GRFS_PC_Patch/scripts/mac/run_game.sh --stop   # ends the game and every Wine process it started
#
# Both modes start the game's launcher, Future Soldier.exe, the way Windows does. Started on its own,
# either game exe hands over to that launcher, which picks DX11 on Windows 7 or later (its only test is
# GetVersionEx) unless the game's settings say dx9. For DX9, Wine tells the launcher alone that this
# is Windows XP, so it starts "Future Soldier DX9.exe -no_dx11"; the game itself still sees Windows 10.
#
# The game's own folder is used as is: the ASI loader (winmm.dll), FutureSoldierFix.asi and the
# Cross-Com DLLs load exactly as on Windows. Logs: plugins/FutureSoldierFix.log, crosscom.log in the
# game folder; Wine's own output goes to _MacDev/logs/wine-game.log.
# On a Mac keyboard F5 (the overlay key) is fn+F5 unless the F-keys are set as standard keys.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
# shellcheck source=env.sh
source "$here/env.sh"

launcher_key='HKCU\Software\Wine\AppDefaults\Future Soldier.exe'
mode="${1:-dx9}"
case "$mode" in
    --stop)
        # -w: wait until it's gone. A game started while the old wineserver is still exiting
        # joins that one and dies with it a second later.
        wineserver -k 2>/dev/null || true
        wineserver -w 2>/dev/null || true
        echo "Wine stopped."
        exit 0
        ;;
    dx9) overrides="winmm=n,b" ;;
    dx11)
        if [ ! -f "$WINEPREFIX/drive_c/windows/syswow64/dxvk_d3d11.marker" ]; then
            echo "DXVK is not installed in the prefix: run $here/setup_macdev.sh dxvk" >&2
            exit 1
        fi
        overrides="winmm=n,b;d3d11,dxgi=n,b"
        ;;
    *) echo "usage: $0 [dx9|dx11|--stop]" >&2; exit 2 ;;
esac

[ -d "$WINEPREFIX/drive_c" ] || { echo "No Wine prefix yet: run $here/setup_macdev.sh wine" >&2; exit 1; }

# A game still running (or hung) in this prefix is ended first: one game per prefix.
wineserver -k 2>/dev/null || true
wineserver -w 2>/dev/null || true

if [ "$mode" = dx9 ]; then
    wine reg add "$launcher_key" /v Version /d winxp /f >/dev/null 2>&1
    # wined3d's command-stream thread off: on Apple Silicon a native memmove (Rosetta) faults in
    # Wine's OpenGL calls now and then ("nested exception on signal stack"); with CSMT on, the dead
    # thread held the wined3d_cs lock and the game hung before its menu in about half the starts.
    wine reg add 'HKCU\Software\Wine\Direct3D' /v csmt /t REG_DWORD /d 0 /f >/dev/null 2>&1
else
    wine reg delete "$launcher_key" /v Version /f >/dev/null 2>&1 || true
fi

cd "$GRFS_GAME"
export WINEDLLOVERRIDES="$overrides;mscoree,mshtml=${WINEDLLOVERRIDES:+;$WINEDLLOVERRIDES}"
# Wine-side synchronisation on macOS (faster, fewer stutters) when the build supports it.
export WINEMSYNC="${WINEMSYNC:-1}"
mkdir -p "$GRFS_MACDEV/logs"
echo "Starting the $mode build under $(wine --version) (log: _MacDev/logs/wine-game.log)"
nohup wine "Future Soldier.exe" > "$GRFS_MACDEV/logs/wine-game.log" 2>&1 &
echo "pid $!"
