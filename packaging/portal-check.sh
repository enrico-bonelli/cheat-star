#!/usr/bin/env bash
# Automated chooser check on a private display and bus. Only the test GTK
# dialogs receive XTest events. No keys are sent to the user's desktop.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --locked --bin cheat-star-fixture
cargo test --locked --bin cheat-star --no-run
export CHEAT_STAR_FIXTURE="${CARGO_TARGET_DIR:-$PWD/target}/debug/cheat-star-fixture"
export NO_AT_BRIDGE=1 LIBGL_ALWAYS_SOFTWARE=1 GDK_BACKEND=x11 XDG_CURRENT_DESKTOP=XFCE LC_ALL=C.UTF-8
unset DISPLAY WAYLAND_DISPLAY SESSION_MANAGER
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
root=$(mktemp -d "$PWD/target/chooser.XXXXXX")
trap 'rm -rf -- "$root"' EXIT
for backend in x11 wayland; do
    for CHEAT_STAR_LANG in it en; do
        export backend CHEAT_STAR_LANG
        echo "Chooser $backend $CHEAT_STAR_LANG"
        export XDG_RUNTIME_DIR="$root/$backend-$CHEAT_STAR_LANG"
        mkdir -m700 "$XDG_RUNTIME_DIR"
        export HOME="$XDG_RUNTIME_DIR" XDG_DATA_HOME="$XDG_RUNTIME_DIR/data" XDG_CONFIG_HOME="$XDG_RUNTIME_DIR/config" XDG_CACHE_HOME="$XDG_RUNTIME_DIR/cache"
        export CHEAT_STAR_TEST_CHOOSER="$XDG_RUNTIME_DIR/paths"
        mkdir -p "$XDG_CONFIG_HOME/xdg-desktop-portal"
        printf '[preferred]\ndefault=gtk\n' >"$XDG_CONFIG_HOME/xdg-desktop-portal/portals.conf"
        timeout 65s xvfb-run -a -s '-screen 0 1366x900x24 -nolisten tcp' dbus-run-session -- bash -ec '
            xfwm4 --compositor=off >/dev/null 2>&1 &
            sleep .4
            dbus-monitor --session "interface=org.freedesktop.portal.FileChooser" >"$XDG_RUNTIME_DIR/calls" 2>/dev/null &
            python3 packaging/chooser.py &
            driver=$!
            if [[ $backend == wayland ]]; then
                printf "#!/bin/bash\nunset DISPLAY\ncargo test --locked --bin cheat-star desktop::scanner::flow::native_keyboard -- --exact --ignored --nocapture && touch \"\$XDG_RUNTIME_DIR/passed\"\n" >"$XDG_RUNTIME_DIR/test"
                chmod +x "$XDG_RUNTIME_DIR/test"
                env -u DISPLAY kwin_wayland --virtual --width 1366 --height 900 --no-lockscreen --no-kactivities --no-global-shortcuts --exit-with-session "$XDG_RUNTIME_DIR/test"
                test -f "$XDG_RUNTIME_DIR/passed"
            else
                cargo test --locked --bin cheat-star desktop::scanner::flow::native_keyboard -- --exact --ignored --nocapture
            fi
            wait "$driver"
            test "$(grep -c member=OpenFile "$XDG_RUNTIME_DIR/calls")" = 3
            test "$(grep -c member=SaveFile "$XDG_RUNTIME_DIR/calls")" = 2'
    done
done
