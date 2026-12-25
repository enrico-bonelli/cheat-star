# Cheat Star

[Guida italiana](GUIDA.md) · [English guide](GUIDE.md) · [Compatibility](COMPATIBILITY.md) · [Roadmap](ROADMAP.md) · [Pianificazione](pianificazione.md) · [Linux releases](RELEASE.md)

Cheat Star is a native Rust editor for Cheat Engine XML tables on Linux. It scans values and monitors addresses in a same-user process in read-only mode by default, with explicit opt-in live writes, value freezing, and `.CT` script execution (`[ENABLE]`/`[DISABLE]` and group options with rollback) via the desktop **Enable writes** / **Allow scripts** controls or CLI `--allow-write` (with `--pid` or `--launch`), restricted by default to private non-executable `rw-p` mappings. Opening a table always keeps scripts inactive until explicitly enabled. The command line can compile Lua 5.3, inspect Auto Assembler declarations, and run trusted Lua scripts offline with synthetic data or live against an authorized process (including Step 9 CE Lua API parity—14/17 corpus tables at 0 unresolved, 50 → 18 unresolved calls—and multi-slot `DR0–DR3` hardware watchpoints).

## Try it

Use the [AppImage instructions](RELEASE.md) or build from source with stable Rust and a C linker. The bundled demo is fictional and requires no game.

```sh
cargo run --locked -- examples/tour.CT
```

For the CLI alone, omit the graphical dependencies. The command below inspects a table without executing scripts.

```sh
cargo run --locked --no-default-features -- --check-table examples/tour.CT
```

For a keyboard walkthrough and the JSON terminal protocol, see [Keyboard and terminal sessions](GUIDE.md#keyboard-and-terminal-sessions). Try `cargo run --locked -- --capabilities tests/fixtures/bytes.xml` for a per-entry assessment without running the table.

Run `cargo build --locked --no-default-features --features gui` for the desktop without a game profile. The minimal build excludes both the desktop and the Dominions profile. Add `--features dom6` to a CLI-only build to include the optional profile. The [0.8.0 checks](RELEASE.md#checking-the-080-changes) cover recovery after process exit, the system file chooser, read-only and live Windows/Wine fixtures, and offline packaging verification.

## Compatibility

The editor keeps the source XML in memory. It escapes changes to field contents and reuses the original XML of each moved entry. Comments and extension nodes between entries keep their positions in the original container. New groups use the Cheat Engine `GroupHeader` format. The result is parsed again before writing. Unknown tags, hotkeys, embedded data and scripts outside the edited fields keep their original bytes. Fields containing nested markup or attributes are read-only.

Lua and Auto Assembler previews display up to 8 KiB. Opening a table in the desktop app never executes scripts automatically; desktop `.CT` script activation (`[ENABLE]`/`[DISABLE]`, `moActivateChildrenAsWell`/`moDeactivateChildrenAsWell`/`moHideChildren`/`moAlwaysHideChildren` with rollback) requires an attached writable session plus explicit per-session opt-in, and runs Lua/mixed entries on a persistent live Lua 5.3 VM (`PersistentLiveLua`) that preserves globals, `<LuaScript>` state, real-time `createTimer` timers, interactive `inputQuery`/`messageDialog`/`showSelectionList` modals, and clipboard bridging across toggles. An explicit `--run-lua` command or JSONL `run_lua` session request evaluates Lua (with Step 9 CE Lua API parity, `AOBScanUnique`, `AOBScanModuleUnique`, `bit32`, multi-slot `DR0–DR3` hardware watchpoints via `debug_setBreakpoint` / `Session::watch_access_multi`, and live Auto Assembler code caves + `allocateMemory`/`deAlloc` on Linux native, Wine x64, and Proton x64 via `CS == 0x33` + `SudGuard` + `MAP_FIXED_NOREPLACE`, while 32-bit WoW64 `Wine32`/`Proton32` cleanly returns `AccessError::Unsupported` for remote `mmap` and retains `guarded_code_patch`/`patchCode`). Encrypted and binary tables are outside the current scope. Input limits are 64 MiB, one million XML nodes and 128 nested entry levels. DTDs are disabled.

## Development

```sh
bash packaging/check.sh
cargo run --locked --example check -- examples/tour.CT
```

To run the [Linux scanner tests](tests/linux_child.rs) without a game or desktop, use `cargo test --locked --no-default-features --test linux_child`. Each live case starts a private [test process](tests/fixtures/scan_target.rs). The host must allow the parent to read its own child's memory. See the [fixture protocol](GUIDE.md#testing-the-scanner-without-a-game).

Pass additional local table paths to `check` to test import, byte-identical unmodified export and a temporary edit on disk, including refusal to overwrite an existing file. It also adds a UTF-16 record in memory, reopens the XML and verifies the existing entries. It verifies the compatibility categories and symbol references, duplicates and reopens every subtree, edits the type and offsets of one eligible record per table, counts parsed address expressions and fixed-point records, checks a grouped export and verifies that undo restores the original bytes. This offline count does not establish that symbols exist in a running game. Only temporary copies are written and removed when the check ends. Keep third-party tables outside source control.

- `src/scan.rs` and `src/scanner.rs` implement value searches and their GUI.
- `src/scan/memory.rs` and `src/memory.rs` implement bounded reads and the hex viewer.
- `src/record.rs` and `src/watch.rs` handle direct addresses, XML additions and watch state.
- `src/scan/resolve/expression.rs` compiles address expressions and `src/scan/resolve.rs` samples resolved locations.
- `src/compat/lua.rs` recognizes literal Lua calls. `src/compat/graph.rs` connects these to the CT report, and `src/report/graph.rs` draws the interactive graph.
- `src/compat/assembler.rs` indexes literal Auto Assembler declarations. `src/compat/assembler/plan.rs` computes static data layouts and diagnostics.
- `src/compat.rs` builds the compatibility and symbol report displayed by `src/report.rs`.
- `src/edit.rs` and `src/value_editor.rs` handle duplication, value settings and the pointer editor.
- `src/tree.rs` and `src/organize.rs` handle hierarchy changes, multi-selection and table undo.
- `src/lib.rs` contains the XML model, search and file operations.
- `src/dom6.rs` and `src/live.rs` implement the read-only game profile and monitor.
- `src/compare.rs` matches saved entries and produces the comparison report. `src/settings/library/comparison.rs` displays it in the library.
- `src/settings.rs` handles local preferences and recent files. `src/settings/projects.rs` stores game projects and manages the project dialog. Its `home.rs` module provides the start screen. `src/settings/library.rs` handles imports and background analysis. `src/i18n.rs` provides Italian and English UI text.
- `src/main.rs` selects the build mode. `src/cli.rs` dispatches commands in both modes.
- `src/desktop.rs`, `src/desktop/` (including `src/desktop/scripts.rs` for opt-in `.CT` script execution) and `src/workspace.rs` contain the egui/eframe application, resizable panes and headless GUI tests.
- `tests/tables.rs` exercises the document model and save behavior.

## Release status

Cheat Star 0.8.0 is a development preview under the [MIT license](LICENSE). See [Linux releases](RELEASE.md) for the AppImage, desktop integration, offline table checks and build instructions. Dependencies, fonts and the AppImage runtime have their own licenses. The source archive includes a fictional demo table and synthetic test data. No permission to redistribute third-party tables is implied.
