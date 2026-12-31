# Cheat Star

**A Cheat Engine alternative for Linux.** Cheat Star is a native memory scanner, debugger and `.CT` table editor for single-player games. It works with native Linux games and with Windows games under Wine and Proton.

[![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE)
![Platform: Linux x86_64](https://img.shields.io/badge/Platform-Linux%20x86__64-informational)
![Rust 1.95+](https://img.shields.io/badge/Rust-1.95%2B-orange)

[User guide](GUIDE.md) · [Guida in italiano](GUIDA.md) · [Command line and scripting](REFERENCE.md) · [Compatibility](COMPATIBILITY.md) · [Changelog](CHANGELOG.md)

![Cheat Star connected to a Windows game: scan results, a table with active scripts, and the instructions that access a value](docs/images/cheat-star.png)

> **Status:** 0.9.4 is a preview. Use it only with single-player games, never with online or competitive ones, and save your game before you change anything.

## What it does

- **Finds values** such as health or money, even if the game shows only a bar. It searches numbers, text, byte patterns and groups of values.
- **Changes and freezes values**, also behind chains of pointers. The pointer scanner finds addresses that still work after a restart.
- **Opens Cheat Engine tables** (`.CT`), runs their Auto Assembler and Lua scripts, and saves them without touching what you did not change.
- **Repairs tables after a game update** by searching for the code and pointers that have moved.
- **Shows the code of the game:** memory viewer, disassembler, structure dissector, "find what writes to this address" and a step-by-step debugger.
- **Reads the classes of Unity games** (Mono and IL2CPP) with their fields and methods.
- **Changes the speed** of Windows games under Wine and Proton.
- **Works with AI agents:** a built-in [MCP server](GUIDE.md#let-an-ai-agent-build-a-table) lets an agent such as Claude Code examine the game and write a table while you play.
- **Runs without a desktop:** [command-line reports and a JSON session](REFERENCE.md) for automation.

The app is in English and Italian.

## Install

You need Linux on x86_64 and a Wayland or X11 desktop with OpenGL.

### AppImage

Look on the [Releases page](https://github.com/enrico-bonelli/cheat-star/releases) for `Cheat_Star-*-x86_64.AppImage` and `SHA256SUMS`. If no release is listed yet, build from source as described below. In the folder with the downloaded files:

```sh
sha256sum -c --ignore-missing SHA256SUMS
chmod +x Cheat_Star-*-x86_64.AppImage
./Cheat_Star-*-x86_64.AppImage
```

If it reports a FUSE error, add `--appimage-extract-and-run` as the first argument. `--install-desktop` adds Cheat Star to the application menu and `--uninstall-desktop` removes it. The AppImage needs glibc 2.36 or later, as in Debian 12.

### Build from source

You need Git, Rust 1.95 or later and a C compiler.

```sh
git clone https://github.com/enrico-bonelli/cheat-star.git
cd cheat-star
cargo run --release --locked -- examples/tour.CT
```

This opens a demo table that needs no game. The program is then at `target/release/cheat-star`. For a build without the desktop app, use `cargo build --release --locked --no-default-features`.

## First steps

1. Start the game and load a saved game.
2. In Cheat Star press **Ctrl+K** and choose the game. The connection is read-only.
3. Type the number that you see in the game and press **Enter**.
4. Change the number in the game, enter the new one and press **Enter** again. Repeat until few results remain.
5. Double-click a result to add it to the table, then double-click its value to change or freeze it.

The [user guide](GUIDE.md#your-first-scan) explains each step and goes on to pointers, scripts and the debugger.

**Permission denied?** Many distributions do not let one program read another. `sudo sysctl kernel.yama.ptrace_scope=0` allows it until you restart the computer, for all your programs. See [Troubleshooting](GUIDE.md#troubleshooting).

## What works where

| | Native Linux, 64-bit | Wine and Proton, 64-bit | Wine and Proton, 32-bit |
| --- | :---: | :---: | :---: |
| Scan, change, freeze, pointers | ✅ | ✅ | ✅ |
| Disassembler, watchpoints, debugger | ✅ | ✅ | ✅ |
| Auto Assembler scripts with `alloc` | ✅ | ✅ (Linux 6.4+) | ✅ |
| Classes of Mono and IL2CPP games | ✅ | ✅ | ✅ |
| Game speed | — | ✅ | ✅ |

Tested with Wine 11.23 and Proton Experimental 11.0. The [compatibility matrix](COMPATIBILITY.md) lists each test, the games that were tried by hand and the known limits.

**Not supported:** encrypted or binary tables (`.CETRAINER`), programs on Microsoft's .NET (CoreCLR and .NET Framework), and Lua functions that read or write files or start programs. Not every Cheat Engine table works. **Ctrl+I** shows what a table needs before you run it.

## Safety

- Opening a table never runs its scripts. Cheat Star connects in read-only mode and asks before it writes to a game or runs a script.
- **Run only scripts that you trust.** Lua has no access to files or programs and is limited in time and memory, but a script can still crash the game, and these limits are no protection against a hostile one.
- Saving always creates a new file.
- Cheat Star respects the permissions of Linux. It sees only programs of your own user.
- The core and the app contain no `unsafe` Rust. The calls to `ptrace` are kept in one small crate.

## Documentation

| Document | Contents |
| --- | --- |
| [GUIDE.md](GUIDE.md), [GUIDA.md](GUIDA.md) | How to use the app, in English and Italian |
| [REFERENCE.md](REFERENCE.md), [RIFERIMENTO.md](RIFERIMENTO.md) | Command line, JSON sessions, Lua and Auto Assembler, in English and Italian |
| [COMPATIBILITY.md](COMPATIBILITY.md), [COMPATIBILITY-IT.md](COMPATIBILITY-IT.md) | What was tested, and how |
| [CHANGELOG.md](CHANGELOG.md) | Changes in each version |
| [RELEASE.md](RELEASE.md) | Building, testing and publishing packages |

## Development

```text
crates/cheat-star-ptrace/  ptrace calls: debugger, watchpoints, remote memory
src/lib.rs                 .CT tables, without loss on saving
src/scan/                  scanner, pointers, modules, disassembler, freezing, speed, Mono
src/compat/                Auto Assembler, table repair, compatibility reports
src/lua/                   Lua 5.3 engine and Cheat Engine functions
src/desktop/, src/scanner/, src/memory/, src/settings/   desktop app
src/terminal/              JSON sessions and MCP server
tests/, examples/          tests, demo table and small programs that stand in for games
packaging/                 checks, AppImage and source archive
```

`bash packaging/check.sh` runs formatting, Clippy and all tests that need neither a display nor a game. [RELEASE.md](RELEASE.md#tests) lists the tests with Wine, Proton and a desktop.

Found a bug? [Open an issue](https://github.com/enrico-bonelli/cheat-star/issues) with the version, your distribution, whether the game runs natively or under Wine or Proton, and the error text (**Copy error** in the inspector). Do not attach files of the game.

## License

[MIT](LICENSE). Libraries, fonts and the AppImage runtime have their own licenses, listed in `THIRD-PARTY.txt` inside the AppImage. The repository contains only an invented demo table and no tables for real games.

Cheat Star is an independent project and is not affiliated with Cheat Engine.
