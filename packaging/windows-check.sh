#!/usr/bin/env bash
# Build our own tiny PE program. Never reuse a Steam game's compatibility prefix.
set -euo pipefail
cd "$(dirname "$0")/.."
work=$(mktemp -d "$PWD/target/windows.XXXXXXXX")
cleanup() {
    if [[ -d "$work/wine" ]]; then WINEPREFIX="$work/wine" wineserver -w || true; fi
    if [[ -d "$work/proton/pfx" ]]; then WINEPREFIX="$work/proton/pfx" "$(dirname "$PROTON")/files/bin/wineserver" -w || true; fi
    rm -rf -- "$work"
}
trap cleanup EXIT
printf 'LIBRARY KERNEL32.dll\nEXPORTS\nGetStdHandle\nReadFile\nWriteFile\nExitProcess\nSleep\nGetCurrentThreadId\nCreateThread\nQueryPerformanceCounter\nGetTickCount\nGetTickCount64\nVirtualAlloc\nVirtualFree\n' >"$work/kernel.def"
llvm-dlltool -m i386:x86-64 -d "$work/kernel.def" -l "$work/kernel.lib"
printf 'LIBRARY WINMM.dll\nEXPORTS\ntimeGetTime\n' >"$work/winmm.def"
llvm-dlltool -m i386:x86-64 -d "$work/winmm.def" -l "$work/winmm.lib"
clang --target=x86_64-windows-msvc -ffreestanding -O1 -c tests/fixtures/score.c -o "$work/score.obj"
export SCORE_EXE="$work/cs-score.exe"
lld-link /entry:start /subsystem:console /nodefaultlib /out:"$SCORE_EXE" "$work/score.obj" "$work/kernel.lib" "$work/winmm.lib"
printf 'LIBRARY KERNEL32.dll\nEXPORTS\nGetStdHandle@4\nReadFile@20\nWriteFile@20\nExitProcess@4\nSleep@4\nGetCurrentThreadId@0\nCreateThread@24\nQueryPerformanceCounter@4\nGetTickCount@0\nGetTickCount64@0\nVirtualAlloc@16\nVirtualFree@12\n' >"$work/kernel32.def"
llvm-dlltool -m i386 -k -d "$work/kernel32.def" -l "$work/kernel32.lib"
printf 'LIBRARY WINMM.dll\nEXPORTS\ntimeGetTime@0\n' >"$work/winmm32.def"
llvm-dlltool -m i386 -k -d "$work/winmm32.def" -l "$work/winmm32.lib"
clang --target=i686-windows-msvc -ffreestanding -O1 -c tests/fixtures/score.c -o "$work/score32.obj"
lld-link /largeaddressaware /entry:start /subsystem:console /nodefaultlib /out:"$work/cs-score32.exe" "$work/score32.obj" "$work/kernel32.lib" "$work/winmm32.lib"
export WINEDEBUG=-all WINEDLLOVERRIDES='mscoree,mshtml='
export STEAM_COMPAT_CLIENT_INSTALL_PATH="${STEAM_COMPAT_CLIENT_INSTALL_PATH:-$HOME/.local/share/Steam}"
export PROTON="${PROTON:-$STEAM_COMPAT_CLIENT_INSTALL_PATH/steamapps/common/Proton - Experimental/proton}"
export STEAM_COMPAT_DATA_PATH="$work/proton"
mkdir -p "$STEAM_COMPAT_DATA_PATH"
unset DISPLAY WAYLAND_DISPLAY
mode="${1:-both}"
case "$mode" in
    wine|proton|both|wine32|proton32|all) ;;
    *) echo "Usage: $0 [wine|proton|both|wine32|proton32|all]" >&2; exit 2 ;;
esac
cargo test --locked --no-default-features --lib scan::resolve::tests::compiled_pe_headers -- --exact --ignored
cargo test --locked --no-default-features --test windows_child --no-run
run_wine() {
    local exe="$1"
    wine --version
    SCORE_EXE="$exe" WINEPREFIX="$work/wine" timeout 90s cargo test --locked --no-default-features --test windows_child wine_score -- --ignored --nocapture
    WINEPREFIX="$work/wine" wineserver -w
}
run_proton() {
    local exe="$1"
    cat "$(dirname "$PROTON")/version"
    timeout 90s "$PROTON" getcompatpath "$exe" >/dev/null
    SCORE_EXE="$exe" timeout 90s cargo test --locked --no-default-features --test windows_child proton_score -- --ignored --nocapture
    WINEPREFIX="$STEAM_COMPAT_DATA_PATH/pfx" "$(dirname "$PROTON")/files/bin/wineserver" -w
}
case "$mode" in
    wine) run_wine "$work/cs-score.exe" ;;
    wine32) run_wine "$work/cs-score32.exe" ;;
    proton) run_proton "$work/cs-score.exe" ;;
    proton32) run_proton "$work/cs-score32.exe" ;;
    both)
        run_wine "$work/cs-score.exe"
        run_proton "$work/cs-score.exe"
        ;;
    all)
        run_wine "$work/cs-score.exe"
        run_wine "$work/cs-score32.exe"
        run_proton "$work/cs-score.exe"
        run_proton "$work/cs-score32.exe"
        ;;
esac
