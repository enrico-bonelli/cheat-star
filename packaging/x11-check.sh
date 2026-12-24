#!/usr/bin/env bash
# Separate X server on a private display, with no Wayland fallback.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --locked --bin cheat-star-fixture
export CHEAT_STAR_FIXTURE="${CARGO_TARGET_DIR:-$PWD/target}/debug/cheat-star-fixture"
unset WAYLAND_DISPLAY
export LIBGL_ALWAYS_SOFTWARE=1 CHEAT_STAR_TEST_X11=1
for CHEAT_STAR_LANG in it en; do
    export CHEAT_STAR_LANG
    echo "Xvfb $CHEAT_STAR_LANG"
    timeout 90s xvfb-run -a -s '-screen 0 1366x900x24 -nolisten tcp' cargo test --locked --bin cheat-star desktop::scanner::flow::native_keyboard -- --exact --ignored --nocapture
done
