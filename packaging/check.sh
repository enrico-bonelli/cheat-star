#!/usr/bin/env bash
# Run from a checkout or the source archive, without a display or an external game.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo fmt --check
deps=$(cargo tree --locked --no-default-features --prefix none)
if grep -Eq '^(eframe|egui|x11|glutin|wayland|winit|rfd)' <<< "$deps"; then
    echo "CLI build depends on desktop libraries" >&2
    exit 1
fi
cargo clippy --locked --no-default-features --features gui --all-targets -- -D warnings
cargo test --locked --no-default-features --features gui --bin cheat-star
for mode in --no-default-features --all-features; do
    cargo clippy --locked "$mode" --all-targets -- -D warnings
    cargo test --locked "$mode" --all-targets
done
cargo clippy --locked -p cheat-star-ptrace --all-targets -- -D warnings
cargo test --locked -p cheat-star-ptrace --all-targets
# Check that the child's published fields stay visible under optimization.
cargo test --locked --release --no-default-features --test linux_child
