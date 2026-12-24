#!/usr/bin/env bash
# Build our own tiny PE program. Never reuse a Steam game's compatibility prefix.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d "$PWD/target/windows.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
printf 'LIBRARY KERNEL32.dll\nEXPORTS\nGetStdHandle\nReadFile\nWriteFile\nExitProcess\n' >"$work/kernel.def"
llvm-dlltool -m i386:x86-64 -d "$work/kernel.def" -l "$work/kernel.lib"
clang --target=x86_64-windows-msvc -ffreestanding -O1 -c tests/fixtures/score.c -o "$work/score.obj"
export SCORE_EXE="$work/cs-score.exe"
lld-link /entry:start /subsystem:console /nodefaultlib /out:"$SCORE_EXE" "$work/score.obj" "$work/kernel.lib"
export WINEDEBUG=-all WINEDLLOVERRIDES='mscoree,mshtml='
export STEAM_COMPAT_CLIENT_INSTALL_PATH="${STEAM_COMPAT_CLIENT_INSTALL_PATH:-$HOME/.local/share/Steam}"
export PROTON="${PROTON:-$STEAM_COMPAT_CLIENT_INSTALL_PATH/steamapps/common/Proton - Experimental/proton}"
export STEAM_COMPAT_DATA_PATH="$work/proton"
mkdir -p "$STEAM_COMPAT_DATA_PATH"
unset DISPLAY WAYLAND_DISPLAY
case "${1:-both}" in
    wine|proton|both) ;;
    *) echo "Usage: $0 [wine|proton|both]" >&2; exit 2 ;;
esac
cargo test --locked --no-default-features --test windows_child --no-run
if [[ ${1:-both} != proton ]]; then
    wine --version
    WINEPREFIX="$work/wine" timeout 90s cargo test --locked --no-default-features --test windows_child wine_score -- --ignored --nocapture
    WINEPREFIX="$work/wine" wineserver -w
fi
if [[ ${1:-both} != wine ]]; then
    cat "$(dirname "$PROTON")/version"
    timeout 90s "$PROTON" getcompatpath "$SCORE_EXE" >/dev/null
    timeout 90s cargo test --locked --no-default-features --test windows_child proton_score -- --ignored --nocapture
    WINEPREFIX="$STEAM_COMPAT_DATA_PATH/pfx" "$(dirname "$PROTON")/files/bin/wineserver" -w
fi
