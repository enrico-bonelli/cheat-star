# Cheat Star

**A native Linux alternative to Cheat Engine and a lossless `.CT` XML table editor, written in Rust.**

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
![Platform: Linux x86_64](https://img.shields.io/badge/Platform-Linux%20x86__64-informational)
![Rust: Edition 2024](https://img.shields.io/badge/Rust-Edition%202024-orange)
![Core Safety: forbid(unsafe_code)](https://img.shields.io/badge/Core-forbid(unsafe__code)-brightgreen)

[English Guide](GUIDE.md) · [Guida Italiana](GUIDA.md) · [Compatibility Matrix](COMPATIBILITY.md) ([italiano](COMPATIBILITY-IT.md)) · [Linux Releases & AppImage](RELEASE.md)

---

Cheat Star lets you inspect, edit, and run Cheat Engine XML tables (`.CT`) natively on Linux—against native Linux processes as well as Windows games running under **Wine** and **Proton**—without giving up safety or file fidelity.

- **Safe by default:** Opening a `.CT` table never runs scripts automatically. Attaching to a process always starts in read-only mode, with explicit 1-click consent before enabling live writes or script execution.
- **Lossless `.CT` editing:** Preserves original XML formatting, unknown tags, comments, hotkeys, and untouched scripts byte-for-byte on save.
- **Memory-safe core:** Both the core library (`src/lib.rs`) and the desktop/CLI binary (`src/main.rs`) enforce `#![forbid(unsafe_code)]`. All Linux `ptrace` FFI calls are isolated in a small workspace crate (`crates/cheat-star-ptrace`) with `#![deny(unsafe_op_in_unsafe_fn)]` and `#![deny(clippy::undocumented_unsafe_blocks)]`.
- **Headless CLI build:** Compiles cleanly without `eframe`, Wayland, or X11 (`cargo build --locked --no-default-features`).

---

## Key Features

### Memory & Pointer Scanning
- **Streaming multi-region scanner:** Scans across all readable mappings (no 4 MiB chunk cap) with Linux `pagemap` support for >4 GiB virtual address spaces.
- **Broad type & filter support:** Signed/unsigned integers (`I8`–`I64`, `U8`–`U64`), floats (`F32`/`F64`), fixed-point scales, UTF-8/UTF-16 text, bitfields, wildcard AOB patterns, and module-scoped `aob_scan_module` on **ELF32/64** and **PE32/64** images.
- **Pointer Scanner:** Live and offline multi-level pointer scans with non-zero offsets, static ELF/PE module roots, cross-restart ASLR rescanning, and direct `.CT` `<Offsets>` export.

### Live Editing, Freezing & Memory Browser
- **Opt-in live writes & Freezer:** Explicit `ReadWrite` mode with conservative `WritePolicy::PrivateData` (`rw-p`) by default, `WritePolicy::CodePatch` opt-in for executable code, and a concurrent `Freezer` engine with synchronization barriers on both fixed addresses and moving pointer chains.
- **Resizable Memory Browser (Hex + Disassembly):** Pure-Rust x86/x86-64 disassembly and inline assembly powered by `iced-x86` (`Follow target`, `Back`, `NOP`, inline instruction replacement, `F2` live byte/value editing, remembered data type on right-click `Add address…`).
- **Step-by-step Debugger:** Pause a game at an instruction, look at the code, registers and stack, change registers, and step into, over or out of functions. Up to three hardware breakpoints that leave the game’s code unchanged.
- **Hardware Watchpoints (`DR0–DR3` — "Find what writes / accesses"):** Up to 4 simultaneous hardware watchpoints across all threads (`PTRACE_SEIZE` + `PTRACE_O_TRACECLONE` + `PTRACE_O_TRACEEXEC` + `PTRACE_LISTEN`), per-hit `CS` 32/64-bit trap-RIP decoding, register inspector, and 1-click jump to Disassembly.
- **Shared-code tools:** Find every address an instruction accesses, compare two groups of structures to find the field that tells them apart, and generate AOB or Code Injection scripts ([guide](GUIDE.md#memory-viewer)).

### Auto Assembler, Code Caves & Persistent Lua 5.3
- **Tables for other game versions:** Warns before a script overwrites code it was not written for, and finds the new addresses from the original instructions kept in the table ([guide](GUIDE.md#tables-for-another-game-version)).
- **AI agents (MCP):** `cheat-star --mcp` lets an AI agent examine a game and write a table while you play. It only reads the game unless you add `--allow-write` ([guide](GUIDE.md#let-an-ai-agent-build-a-table)). Switch on **AI** in the window to let it work there on the open game and table, where you can watch, undo and stop it.
- **Group scan and speedhack:** Finds several neighbouring values with Cheat Engine's group syntax. Changes the game speed under Wine and Proton, 32-bit and 64-bit.
- **Unity games (Mono and IL2CPP):** Browses the classes, fields and methods of the running game, and runs scripts that use Cheat Engine's `mono_*` functions or `Class:Method` names ([guide](GUIDE.md#classes-of-mono-and-il2cpp-games)).
- **Windows of Lua tables:** Forms that a table creates with `createForm` open as real windows.
- **Multi-pass Auto Assembler engine:** Supports `define`, `aobscan`/`aobscanmodule`/`aobscanregion`, `assert`, `readmem`, `reassemble`, `label`, `registersymbol`/`unregistersymbol`, embedded `{$lua}`→AA splicing, and `alloc`/`globalalloc`/`dealloc` code caves (±2 GiB near-allocation via `MAP_FIXED_NOREPLACE`) with side-effect-free dry runs (`autoAssembleCheck`), RIP-guarded patching, and automatic rollback on failure.
- **Persistent live Lua 5.3 VM:** Desktop `.CT` script toggles (`[ENABLE]`/`[DISABLE]`, `moActivateChildrenAsWell`, `moDeactivateChildrenAsWell`, `moHideChildren`, `moAlwaysHideChildren` with reverse-order rollback) run on a persistent sandboxed Lua 5.3 VM (`64 MiB` cap, configurable timeout, built-in native API profiler) preserving globals, `<LuaScript>` state, real-time `createTimer` callbacks, interactive `inputQuery`/`messageDialog`/`showSelectionList` modals, and clipboard bridging across toggles.
- **Broad CE Lua API compatibility:** Includes `*ByteTable*` conversions, global bitwise helpers (`bAnd`–`bNot`), `patchCode`, `compareExchangeInteger`, `fullAccess`, `allocateMemory`/`deAlloc`, `pause`/`unpause`, `getPreviousOpcode`, `registerCustomTypeAutoAssembler` (static `iced-x86` validation + safe emulation without native host code execution), and `debug_setBreakpoint` (`DR0–DR3`).

---

## Platform & Runtime Support

| Target Environment | Scan / Watch / Write / Freeze | ELF/PE Modules & Pointer Scan | Hex / Disasm / `patchCode` | Remote `alloc` / Code Caves (±2 GiB) | HW Watchpoints (`DR0–DR3`) |
|---|:---:|:---:|:---:|:---:|:---:|
| **Native Linux x86_64** | ✅ | ✅ | ✅ | ✅ | ✅ |
| **Wine x64** (`wine-11.x`) | ✅ | ✅ | ✅ | ✅ *(1)* | ✅ |
| **Proton x64** (`Experimental`) | ✅ | ✅ | ✅ | ✅ *(1)* | ✅ |
| **Wine32 WoW64** (`x86`) | ✅ *(2)* | ✅ *(2)* | ✅ | ✅ *(3)* | ✅ *(4)* |
| **Proton32 WoW64** (`x86`) | ✅ *(2)* | ✅ *(2)* | ✅ | ✅ *(3)* | ✅ *(4)* |

1. Uses 64-bit thread selection (`CS == 0x33`), Linux 6.4+ Syscall User Dispatch save/restore (`PTRACE_GET_SUD`/`PTRACE_SET_SUD`), and `MAP_FIXED_NOREPLACE` over free `/proc/<pid>/maps` gaps.
2. Under `kernel.yama.ptrace_scope = 1`, launching via `--launch` enables Linux `PR_SET_CHILD_SUBREAPER` (safe `rustix`, zero `unsafe`) so WoW64 re-parented descendants remain under Cheat Star's process subtree.
3. In 32-bit games every `jmp` reaches every address, but some games may use all 4 GiB (`LARGEADDRESSAWARE`, and every game under Proton). Some Wine versions reserve that space and give the game an address there without checking that it is still free, which would overwrite the cave. A game thread therefore allocates the cave itself with `NtAllocateVirtualMemory`. `dealloc` empties the cave and keeps it for the next `alloc`; the memory returns to the system when the game ends. If the game is paused or does not answer within a second, the cave comes from unused space above 2 GiB instead, without Wine knowing. Proton32 threads (`CS == 0x23`) are served through `int 0x80`.
4. Per-hit `CS` register inspection (`0x23` vs `0x33`) selects 32-bit or 64-bit `iced-x86` decoding automatically.

---

## Quick Start

### Option 1: Portable AppImage (Linux x86_64)
Download the latest `Cheat_Star-*-x86_64.AppImage` (linked against Debian 12 `GLIBC_2.36` ceiling) and run:

```sh
chmod +x Cheat_Star-0.9.4-x86_64.AppImage
./Cheat_Star-0.9.4-x86_64.AppImage
```

Optional desktop menu integration:

```sh
./Cheat_Star-0.9.4-x86_64.AppImage --install-desktop
./Cheat_Star-0.9.4-x86_64.AppImage --uninstall-desktop
```

See [RELEASE.md](RELEASE.md) for checksum verification and clean-room build details.

### Option 2: Build from Source
Requires stable Rust (edition 2024) and a C linker:

```sh
# Desktop GUI + CLI (loads the bundled fictional demo table)
cargo run --release --locked -- examples/tour.CT

# Headless CLI only (no GUI / Wayland / X11 dependencies)
cargo build --release --locked --no-default-features
```

---

## CLI & Automation Examples

Cheat Star includes a full non-interactive CLI and a line-delimited JSON (`--session`) protocol:

```sh
# Inspect a .CT file without running any script
cheat-star --check-table examples/tour.CT

# Per-entry compatibility report & Lua API audit (static, never executes scripts)
cheat-star --capabilities tests/fixtures/bytes.xml
cheat-star --audit-lua examples/tour.CT

# Run Lua offline against a synthetic memory image
cheat-star --run-lua examples/tour.CT --memory examples/tour.json

# Launch a target under Cheat Star's subreaper subtree (works under yama.ptrace_scope=1)
cheat-star --session --launch -- /path/to/game

# Same with explicit live write opt-in
cheat-star --session --launch --allow-write -- /path/to/game
```

See [GUIDE.md](GUIDE.md) (or [GUIDA.md](GUIDA.md) in Italian) for the full desktop walkthrough, keyboard shortcuts, and JSONL protocol reference.

---

## Architecture

```text
cheat-star/
├── crates/cheat-star-ptrace/   # Isolated Linux x86_64 ptrace crate (all unsafe blocks in sys.rs)
│   └── src/{sys,remote,debug,lock,error}.rs
├── src/
│   ├── lib.rs                  # Lossless .CT XML model (#![forbid(unsafe_code)])
│   ├── main.rs                 # Entry point (#![forbid(unsafe_code)])
│   ├── scan/                   # Streaming scanner, ELF/PE modules, pointer scanner,
│   │                           # iced-x86 disasm/asm, Freezer, remote/watchpoint wrappers
│   ├── compat/                 # Multi-pass Auto Assembler engine, static analyzers, CT graph
│   ├── lua/                    # Sandboxed Lua 5.3 VM, CE API parity, persistent live runtime
│   ├── desktop/                # egui/eframe UI, opt-in script runner, dialogs, profiler
│   ├── memory/                 # Hex, Disassembly, Watchpoint, Accessed addresses & Commonality windows
│   ├── terminal.rs             # JSONL interactive session protocol
│   └── terminal/mcp.rs         # MCP server for AI agents
├── tests/                      # Linux child fixture, Windows Wine/Proton, Lua/AA/GUI suites
└── packaging/                  # Offline check.sh, AppImage build.sh, verify.sh, windows-check.sh
```

---

## Testing & Verification

Run the full offline verification suite (formatting, zero GUI deps in CLI, Clippy `-D warnings` across feature modes, unit/GUI/integration/ptrace tests, and optimized Linux child tests—no external game or display required):

```sh
bash packaging/check.sh
```

Additional targeted checks:

```sh
# Live Linux scanner, Auto Assembler, code caves, and watchpoints against the private test fixture
cargo test --locked --no-default-features --test linux_child

# Isolated ptrace crate unit + live multi-thread stress tests
cargo test --locked -p cheat-star-ptrace --all-targets

# Persistent live Lua VM, real-time timers, and dialog bridge tests
cargo test --locked --no-default-features --test lua_persistent

# Optional live Wine / Proton x64 & WoW64 verification (requires wine / Proton + clang/lld)
bash packaging/windows-check.sh all

# Lossless .CT round-trip check on examples/tour.CT (or local tables outside git)
cargo run --locked --example check -- examples/tour.CT
```

---

## Security Model & Current Scope

- **Explicit opt-in:** Opening a `.CT` file never executes Lua or Auto Assembler. Live sessions default to `ReadOnly`; memory writes default to `WritePolicy::PrivateData` (`rw-p`). The desktop also writes to private memory that is both writable and executable (`rwxp`), which is where old games keep their data under Wine. Code patching/allocation requires `WritePolicy::CodePatch`.
- **Sandboxed Lua 5.3:** Arbitrary OS/filesystem/code-execution APIs (`io`, `os.execute`, `loadfile`/`dofile`, `shellExecute`, `getFileList`, `writeRegionToFile`, `executeCodeEx`) are intentionally excluded. `load()` is restricted to text chunks inside the sandboxed `_ENV`, and memory/instruction/wall-clock limits are enforced.
- **No Yama bypass:** Cheat Star respects Linux `kernel.yama.ptrace_scope` and same-user ownership; `PR_SET_CHILD_SUBREAPER` only keeps descendants spawned via `--launch` within Cheat Star's own process tree.
- **Out of scope for 0.9.x:** Binary/encrypted `.CETRAINER` tables, and games on Microsoft's .NET (CoreCLR and .NET Framework), which use neither Mono nor IL2CPP.

---

## License

Cheat Star is open-source software released under the [MIT License](LICENSE).
Bundled third-party Rust crates, default fonts, and the AppImage runtime carry their own licenses (documented in `THIRD-PARTY.txt` inside every release AppImage). The repository includes only a fictional demo table (`examples/tour.CT`) and synthetic test fixtures; no third-party game tables are distributed.
