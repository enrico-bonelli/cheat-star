#!/usr/bin/env bash
# Four isolated eframe event loops. Native backends, synthetic keys, temporary files.
set -euo pipefail
cd "$(dirname "$0")/.."
: "${WAYLAND_DISPLAY:?Wayland session required}" "${DISPLAY:?X11 or XWayland required}"
cargo build --locked --bin cheat-star-fixture
export CHEAT_STAR_FIXTURE="${CARGO_TARGET_DIR:-$PWD/target}/debug/cheat-star-fixture"
for CHEAT_STAR_LANG in it en; do
    export CHEAT_STAR_LANG
    for unset_var in DISPLAY WAYLAND_DISPLAY; do
        echo "Keyboard $CHEAT_STAR_LANG without $unset_var"
        timeout 60s env -u "$unset_var" cargo test --locked --bin cheat-star desktop::scanner::flow::native_keyboard -- --exact --ignored --nocapture
    done
done
