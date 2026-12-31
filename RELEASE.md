# Building and releasing

[README](README.md) · [Changelog](CHANGELOG.md) · [Compatibility](COMPATIBILITY.md)

This page is for people who build, test or publish Cheat Star packages. To install the program see the [README](README.md#install).

## Packages

A release consists of three files in `dist/`: the AppImage, the source archive and `SHA256SUMS`. The checksums detect damaged downloads. They are not signed.

The AppImage targets the glibc 2.36 of Debian 12. A graphical session needs Wayland or X11, OpenGL, `libgcc_s` and a file chooser portal. Graphics drivers come from the host, so a successful command-line check does not prove that the window opens on another distribution. Without FUSE, `--appimage-extract-and-run` extracts to a temporary directory that must allow execution.

## Building the release

Use a current stable Rust toolchain for x86_64-unknown-linux-gnu, a C compiler and linker, Bash, GNU coreutils, binutils, GNU tar, gzip, xz, curl, Python 3 and desktop-file-utils. Run from the project root.

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
cargo run --locked --example check -- examples/tour.CT
packaging/build.sh --fetch
packaging/verify.sh
```

The first build downloads locked Cargo dependencies and verifies the files listed in `packaging/inputs.txt` under `target/appimage-tools`. Later builds use `packaging/build.sh` offline. The Debian packages supply a temporary linker sysroot and loader for the headless check. They are never installed or shipped. The build rejects glibc symbol versions above 2.36.

The AppImage tool and runtime come from moving upstream continuous releases. The pinned builds correspond to [appimagetool 11d54c9](https://github.com/AppImage/appimagetool/commit/11d54c9acc7f246df1398050a4b880314ac76862) and [type2-runtime fedfad5](https://github.com/AppImage/type2-runtime/commit/fedfad51acc2860b2916a1eef32ba4a500ff31ef). If files change or disappear, recover the matching cached inputs or review new upstream release digests, license notices and Debian package metadata before updating the pins. Keep the checksum checks enabled.

To refresh the application icon after editing the SVG, run `rsvg-convert packaging/cheat-star.svg -o packaging/cheat-star.png`.

## Tests

`bash packaging/check.sh` runs formatting, Clippy and the tests for the desktop, command-line and `ptrace` parts. It needs no display and no game, and `packaging/build.sh` runs it first. The tests below need more.

| Command | Checks | Needs |
| --- | --- | --- |
| `bash packaging/desktop-check.sh` | The whole workflow by keyboard, in Italian and English | Wayland session with XWayland |
| `bash packaging/x11-check.sh` | The same with real key events | Xvfb, xvfb-run, xauth |
| `bash packaging/portal-check.sh` | Open and Save dialogs | Xvfb, D-Bus, GTK portal, xfwm4, KWin, PyGObject with GTK 3, libXtst |
| `bash packaging/windows-check.sh all` | Windows programs in 64 and 32 bit. Also `wine`, `proton`, `both` (64-bit), `wine32`, `proton32` | Wine, Proton, clang, lld-link, llvm-dlltool |
| `cargo test --locked --test mono_live` | Mono classes. Skipped without its tools | `mono`, `mcs` |
| `cargo test --locked --no-default-features --test linux_child sparse_unknown -- --ignored` | Scans of very large, mostly empty memory | Python 3, 5 GiB of address space |

For one area only:

| Command | Checks |
| --- | --- |
| `cargo test --locked --no-default-features --test linux_child` | Scanner, scripts, allocations and watchpoints on a small Linux program |
| `cargo test --locked -p cheat-star-ptrace --all-targets` | The `ptrace` crate |
| `cargo test --locked --no-default-features --test lua_persistent` | The live Lua engine, timers and dialogs |
| `cargo test --locked --test mcp` | An AI agent on its own |
| `cargo test --locked --bin cheat-star agent` | An AI agent in the window |
| `cargo test --locked --bin cheat-star injection_templates` | Injection templates in the window |
| `cargo run --locked --example check -- TABLE.CT` | That a table is saved without loss |

The Windows test program needs clang, lld-link and llvm-dlltool. Wine and Proton use temporary prefixes. For a different Proton installation set `PROTON` to its proton script and `STEAM_COMPAT_CLIENT_INSTALL_PATH` to the Steam directory. The test requires the x86_64 loader layout used by Proton Experimental 11. The programs under test are part of the repository. No game or Steam launch is involved.

### Checking the demo

The source archive contains the demo table and a matching memory image.

```sh
cheat-star --check-lua examples/tour.CT
cheat-star --audit-lua examples/tour.CT
cheat-star --run-lua examples/tour.CT
cheat-star --run-lua examples/tour.CT --memory examples/tour.json
cheat-star --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 250
cheat-star --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 500
cheat-star --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 750
cheat-star --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 1000 --simulate-writes
cheat-star --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 1250
cheat-star --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 1500
cheat-star --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 1750
cheat-star --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 1750 --simulate-writes
```

Expect one table script and no compiler errors. The audit should report 34 direct calls and zero unresolved calls. Pass multiple files to rank unresolved names without running their Lua scripts. Without an image the initializer prints nothing. With the bundled fictional image the JSON output shows Energy 100 and Movement speed 1.5. The latter follows two pointers. Advancing the virtual clock by 250 ms adds one timer callback and an Energy sample of 100. At 500 ms the second callback starts at the second pointer and rebuilds the final offset. Movement speed should read 3FC00000 in hexadecimal and 1.5 as a number. At 750 ms the third callback reads Nova from UTF-16LE data and looks up the label Full for energy 100. At 1,000 ms with simulation enabled, the final callback reads 64 00 00 00 and changes five bits to obtain 676. The report shows one write spanning two bytes. A new run starts at 100. At 1,250 ms a temporary group is duplicated. The callback deletes the original, reads Nova from its copy and deletes the copy. The final count should be five. At 1,500 ms the byte pattern and UTF-16 scans agree on address 00001400 for Nova. Expect five callbacks at 1,500 ms without simulation. At 1,750 ms the demo scans for the Single value 1.5, the Double value 12 and a five-bit field starting at bit 6. The last output ends in 00001 for a read-only run or 01010 with simulated writes. All record and list changes stay in Lua. Use `--run-lua` only with trusted scripts. To permit an additional script dependency append `--allow-record ID` after the selected record’s decimal ID. The package checks exercise a two-record table with a synthetic memory image. They verify denial without the extra ID, then activation, context restoration and automatic cleanup with it. See the [reference](REFERENCE.md#offline-lua-53-engine) for the offline API subset and limits.

### Comparing the AppImage with the source

The build runs [integration tests](tests/lua_matrix.rs) before moving the packages into `dist/`. The Rust library, local CLI and AppImage replay the same [synthetic XML table](tests/fixtures/lifecycle.xml) at three virtual deadlines. Each deadline runs twice. The test compares complete JSON reports or full Lua errors, including the traceback. The CLI must exit with status 1 and write no partial JSON on failure.

```sh
CHEAT_STAR_TEST_APPIMAGE="$PWD/dist/Cheat_Star-0.9.4-x86_64.AppImage" \
  cargo test --locked --offline --test lua_matrix
```

`packaging/matrix.py` and `packaging/roadmap.py` collect the static reports of several tables, for example to compare two versions of Cheat Star on the same files. They never run scripts of the tables.

## Before publishing

1. Update the version in Cargo.toml, Cargo.lock and the example commands. Build from a clean source tree.
2. Run the tests and packaging commands above. Verification runs without a display or FUSE in a temporary user profile. It checks loading, error handling, launcher installation, updates, removal and checksums.
3. Launch on representative Wayland and X11 systems. Check the icon, demo, file chooser, saving a copy and reopening it. The optional live tests require a separate suitable session.
4. Inspect the source archive and the AppImage's `usr/share/doc/cheat-star` directory. Run `--appimage-extract` in an empty directory to inspect the contents. Review LICENSE, the generated THIRD-PARTY.txt inventory, embedded fonts and the runtime's linked library notices and source obligations before redistribution.
5. The three release files in `dist/` are the AppImage, source tarball and SHA256SUMS. The build neither signs nor uploads them. Keep third-party tables, game data and local settings out of releases.
6. Add the version to [CHANGELOG.md](CHANGELOG.md). Tag the commit (`git tag -a v0.9.4 -m "Cheat Star 0.9.4"`), push the tag and create a GitHub release for it with the three files.

## Rust library

The crate is not published on crates.io. Existing `Record { description, address }` literals and `Record::direct(description, address)` create direct entries. `PointerPath::to_record` returns a `TableRecord` with the base expression and offsets in Cheat Engine XML order. `Table::append` accepts a vector of either type. Convert direct entries with `.into()` when mixing both types in one transaction. Give an empty vector an explicit type, such as `Vec::<Record>::new()`, so Rust can infer the input type.
