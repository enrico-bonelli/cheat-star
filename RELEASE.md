# Linux releases

Cheat Star 0.9.4 is a preview for x86_64 Linux. The build targets a Debian 12 glibc 2.36 baseline. A graphical session needs Wayland or X11, OpenGL, libgcc_s and a file chooser portal. Desktop drivers come from the host. A successful command-line check alone does not establish graphical compatibility on another distribution.

## Rust API compatibility for pointer records

Existing `Record { description, address }` literals and `Record::direct(description, address)` create direct entries. `PointerPath::to_record` returns a `TableRecord` with the base expression and offsets in Cheat Engine XML order. `Table::append` accepts a vector of either type. Convert direct entries with `.into()` when mixing both types in one transaction. Give an empty vector an explicit type, such as `Vec::<Record>::new()`, so Rust can infer the input type.

## Using the AppImage

Run these commands from the directory containing both artifacts and SHA256SUMS. The checksums detect damaged downloads. They are unsigned.

```sh
sha256sum -c SHA256SUMS
chmod +x Cheat_Star-0.9.4-x86_64.AppImage
./Cheat_Star-0.9.4-x86_64.AppImage --appimage-extract-and-run
```

With a working FUSE mount you can omit `--appimage-extract-and-run`. Without FUSE the runtime extracts to a temporary directory that must allow execution. Pass a table path to open it. Use `--` before a filename beginning with a dash.

```sh
./Cheat_Star-0.9.4-x86_64.AppImage --appimage-extract-and-run --install-desktop
./Cheat_Star-0.9.4-x86_64.AppImage --appimage-extract-and-run --uninstall-desktop
```

The first command adds or updates an independent copy in `$XDG_DATA_HOME/cheat-star` and a launcher in `$XDG_DATA_HOME/applications`. The default base is `~/.local/share`. The second removes the managed files. Neither command changes file associations, preferences or tables. Run as your desktop user. The installer refuses unmanaged destinations and paths containing control characters, double quotes, backslashes, dollar signs, backticks or percent signs.

## Checking projects on the desktop

Press **Ctrl+P** to create a game project. Link the bundled `examples/tour.CT` using **Browse…**. Open it, change the snapshot limit and quit. Relaunch without a file argument. Check that the start screen previews the project. Open the linked demo and verify the restored limit. Relaunch with the demo as a command-line argument and verify that it opens directly outside the project. Relaunch without arguments and open the project again. Clear the recent list and check that the link still opens the demo. Delete the test project and verify that the demo file is unchanged. For an isolated test, set `XDG_CONFIG_HOME` to the same temporary directory for both launches.

## Checking the table library

With a temporary configuration directory, copy `examples/tour.CT` twice under different names in a test folder. Press **Ctrl+B**, import the folder and wait for both files to appear. **Duplicates** should list both paths. Search for `energy` and check for row #11 and five total entries in the preview. Mark a favorite, restart and verify that the favorite returns. Remove its import and confirm that both files still match the original.

## Comparing versions

In **Library**, select the demo, click **Compare…** and choose a saved copy. An identical copy should show five unchanged entries. Change one description in the copy and save under another name. Compare again and verify the before and after values. **Swap** reverses the two sides. The command below produces the same data in JSON without starting the desktop app.

```sh
./Cheat_Star-0.9.4-x86_64.AppImage --appimage-extract-and-run --compare-tables before.CT after.CT
```

A completed comparison exits with code 0 even if the files differ. A file or output error returns 1 and invalid arguments return 2. Reports can include addresses and excerpts of scripts. Review them before sharing.

## Checking a table without a desktop

```sh
./Cheat_Star-0.9.4-x86_64.AppImage --appimage-extract-and-run --check-table examples/tour.CT
```

Use `--check-aa TABLE.CT` for Auto Assembler declarations, data offsets, symbol dependencies and cleanup. Add `--memory IMAGE.json` to validate `assert` patterns and `readmem` spans against an immutable snapshot. The checker never runs scripts. The fictional tour contains no AA scripts. Package tests use separate tables to verify scoped aliases, alignment, mixed scripts, allocation overflow and snapshot checks. A mismatch, missing span or unresolved check with an explicit image returns 1 after writing the JSON report. Unsupported lines alone allow status 0. Review `coverage` by phase and `lifecycle_warnings` for possible cleanup issues. The package checks exercise cleanup lists, duplicate symbol releases and negative relative offsets. Lifecycle warnings alone allow status 0.

The release checks exercise numeric base expressions, lookup failure modes and name resolution. Module and region queries use only the supplied JSON image. The test verifies that modifying a Lua result leaves the underlying metadata unchanged.

The package checks include a synthetic Lua converter, a private memory stream and an authorized dependency with automatic cleanup. Inspect `record_references` in a single-table audit for literal record IDs. The runtime reports actual dependency transitions separately. The source archive includes the fictional demo and a synthetic XML test fixture.

## Checking the 0.9.4 changes

Cheat Star 0.9.4 adds a step-by-step debugger and makes working with AI agents safer ([guide](GUIDE.md#let-an-ai-agent-build-a-table)):

- **Debugger:** Pause a game at up to three instructions, look at code, registers and stack, change registers, and step into, over or out of functions. The code of the game stays unchanged. See [Memory viewer](GUIDE.md#memory-viewer).
- **Debugger for agents:** With the permission to change the game, an agent can use it too. A game that it has paused goes on after 2 minutes without a call, and when the agent leaves or loses the permission.
- **Stop and permissions:** Taking a permission back also counts for calls that are still waiting. Agents can cancel a running call.
- **Leaving the game as it was:** `cheat-star --mcp` also restores the game when it is ended by a signal. The window removes the watches of agents before it closes.
- **Your table stays yours:** What an agent saves from the window is a copy. Your table keeps its undo history and stays unsaved until you save it.
- **Scripts for another version of the game** are explained to the agent, and running one anyway counts only for that time.
- **Fixes** for output of scripts that got lost between calls, for timers that went on after another table was opened, and for malformed or very long messages.

`cargo test --locked --test mcp` runs an agent against a small program, including signals and cancelled calls. `cargo test --locked --bin cheat-star agent` does the same in the window.

## Checking the 0.9.3 changes

Cheat Star 0.9.3 builds on 0.9.2 with tools for code that the player and the enemies share ([guide](GUIDE.md#memory-viewer)):

- **Accessed addresses:** From a watchpoint hit or a disassembly row, list every address an instruction uses, with live values, and compare up to four structures.
- **Differences between groups:** Mark the rows of the player and of the enemies to find the registers and fields that tell them apart, with a `cmp` ready to copy.
- **Injection templates:** Generate an AOB or Code Injection script from an instruction. Each one has its own name, so several can be active together.
- **AI agents:** `cheat-star --mcp` lets an agent examine a game and write a table. With `--allow-write` it can also change values, try scripts and read the classes of Unity games. See [the guide](GUIDE.md#let-an-ai-agent-build-a-table). Switch on **AI** in the window to let it work there on the open game and table, where you can watch, undo and stop it.
- **`luacall`** now runs after the patches of its script instead of before, and only if every `assert` passed. If it fails while the script is being enabled, the script is undone. This also works when the script has run out of time on a busy computer.
- **Undo** refuses to change a script while it is active.
- **Fixes** in the Mono and IL2CPP class window, in the repair of tables for another version, whose search now stops when you close it, and in Lua forms.

`cargo test --locked --bin cheat-star injection_templates` creates two templates in the app, switches them on and off in both orders and opens the two new windows. `cargo test --locked --lib template` checks the generated scripts.

## Checking the 0.9.2 changes

Cheat Star 0.9.2 builds on 0.9.1 with fixes found with a table for a large game:

- **Version warning:** Scripts that check the changed code in `[DISABLE]` are no longer refused as made for another version of the game.
- **Values chosen by scripts:** `OnGetDisplayValue` sets the text shown in the **Value** column ([guide](GUIDE.md)).
- **Large games:** In the desktop, up to 60 seconds of memory searches per command no longer count towards the Lua time limit. A search can return 262,144 results to a script, and a command can run 100 million instructions.

`cargo test --locked assertions_about` checks the version warning. `cargo test --locked --test lua_persistent` checks the rest.

## Checking the 0.9.1 changes

Cheat Star 0.9.1 builds on 0.9.0 with:

- **Several rows at once:** Every script and value has a box. Select rows with the mouse or the keyboard, then activate, deactivate, edit, group, duplicate or delete them together ([guide](GUIDE.md)).
- **A tidier window:** One bar holds the game and its permissions, empty scan results take one line, and the row menu is grouped.
- **Language:** The app starts in English, or in Italian on an Italian system. **Preferences** can fix either one.
- **Game classes** no longer misses the right object when the game collects garbage during the search.

To check the rows, connect a game, select a few entries with **Shift+click** and press **Space** twice. `cargo test --locked --bin cheat-star rows` checks the order and the message for failed scripts.

## Checking the 0.9.0 changes

Cheat Star 0.9.0 builds on 0.8.4 with:

- **Unity games on Mono and IL2CPP:** **Game classes** in the scanner lists the classes of the running game with their fields, current values and methods. Lua has Cheat Engine's `mono_*` functions, and Auto Assembler accepts `Class:Method` as an address ([guide](GUIDE.md#classes-of-mono-and-il2cpp-games)). Programs on Microsoft's CoreCLR or .NET Framework are not covered.
- **More original Cheat Engine tables:** Auto Assembler has `align` with a fill byte and `aobscanregion`. Lua has `os.date`, `os.time` and `os.difftime`. `{$lua}` blocks may write to memory and wait when a script is really executed.
- **Native Linux games on Mono** are no longer taken for 32-bit programs.

To check the class window, load a saved Unity game, enable writes, choose **Game classes → Read classes**, pick a class and compare the values with the game. `cargo test --locked --test mono_live` checks the same with a small C# program and is skipped without `mono` and `mcs`.

## Checking the 0.8.4 changes

Cheat Star 0.8.4 builds on 0.8.3 with:

- **Warning before a script runs on another game version:** The code at its fixed addresses is compared with the original instructions in `[DISABLE]` and `assert`. Nothing is written if they differ, unless you insist.
- **Repair for this game version:** **Organize → Repair for this game version…** and `--repair-table` find moved code and pointer chains and propose new addresses ([guide](GUIDE.md#tables-for-another-game-version)).
- **Safer watchpoints:** Detaching while the game touches the watched address no longer leaves a signal behind that could close the game.

To check the repair, load a saved game, open a table made for an older version and turn on a script with a fixed address. Look for the new addresses, compare the values shown with the game, update, save a copy and open it again.

## Checking the 0.8.3 changes

Cheat Star 0.8.3 builds on 0.8.2 with:

- The values of visible table rows appear as soon as a game is connected. An unavailable value shows its reason when you point at the row.
- A double-click in the **Value** column, or **Change value**, opens a dialog for the new value.
- The desktop can change and freeze values in old games, whose data Wine makes executable (`rwxp`).

`cargo test --locked --bin cheat-star double_click_asks` checks these with pointer entries in a live process.

## Checking the 0.8.2 changes

Cheat Star 0.8.2 builds on 0.8.1 with:

- `createThread` in Windows games and in native 64-bit games, and `luacall` in Auto Assembler scripts.
- `alloc` in 32-bit games. Under Wine and Proton the game allocates the memory itself, so Wine never hands it out again.
- Speedhack, from the desktop, the terminal and Lua (`speedhack_setSpeed`).
- Group scans.
- Real windows for Lua forms, at most 32 at a time.
- Scripts that use `alloc` while the game is paused.
- A signal that reaches the game while memory is allocated or freed no longer makes a finished operation look failed.

`bash packaging/windows-check.sh all` checks these in live 64-bit and 32-bit PE programs, except for group scans and forms, which have their own tests. The 32-bit program takes all the memory it can get while a script is active.

## Checking the 0.8.1 changes

Cheat Star 0.8.1 builds on 0.8.0 with script lifecycle safety (signal cleanup for active watchpoints, per-record cave ownership, active-script prompt before closing/switching, full `[DISABLE]` rollback, timeout-bounded Lua pattern matching), real Cheat Engine Auto Assembler template compatibility (`nop N`, implicit `dword ptr`, `(float)`/`(double)`/`(int)` casts, x87/SSE/AVX/FMA3, implicit labels, first-match `aobscan`, 32-bit `push FFFFFFFF`, shared `local` Lua helpers without breaking `return ''` / `do return end`), daily-use & performance upgrades (multi-threaded numeric scanner with CE rounded float default and shared memory budget, batched parallel thread stop, large-heap frontier pointer scan, RIP-guarded `r-xp` disassembler `NOP`/`Assemble`, writable & freezable script-symbol and cave values, autonomous worker-thread Lua timers), and new GUI tools (saved entry deletion with undo, resizable script & Table Lua editor, `Array of byte` / `Binary` / `Pointer` rows, `DropDownList` presets, multi-row edit/freeze, resizable Structure Dissect window, and autonomous opt-in global hotkeys via `evdev` / `x11rb` + `<Hotkeys>` editor), verified with `GLIBC_2.36` ceiling and clean-extract compilation of `cheat-star-0.8.1-source.tar.gz`.

The [matrix](COMPATIBILITY.md) records the exact contexts and exclusions. These commands exercise additional environments separately. Each requires the source archive or checkout. Use a graphical session with both backends for the first command. All examples start their own fixtures.

```sh
bash packaging/desktop-check.sh
bash packaging/x11-check.sh
bash packaging/portal-check.sh
bash packaging/windows-check.sh wine
bash packaging/windows-check.sh proton
python3 packaging/matrix.py examples/tour.CT
```

- The keyboard test uses native eframe windows in Italian and English. The isolated Xvfb test sends shortcuts and digits via XTest to the main window and waits for winit key releases. The nested compositor and portal tests feed the main window through egui. Cancellation timing uses deterministic input. It disconnects, waits for expiry, starts a new child, acquires a fresh result and saves the recovered table. The first two commands use test file paths. The independent X11 backend needs Xvfb, xvfb-run and xauth.
- The chooser check needs Xvfb, D-Bus, the GTK portal, xfwm4, KWin Wayland, Python GObject with GTK 3 and libXtst. The application uses X11 or a nested Wayland session. Its GTK chooser runs on the private X server in both cases. The script isolates the bus, home, display and clipboard, then checks three OpenFile calls, including a cancellation, and two SaveFile calls. Run physical input and visual checks separately.
- The PE fixture needs clang, lld-link and llvm-dlltool. Wine and Proton use temporary prefixes. For a different Proton installation set `PROTON` to its proton script and `STEAM_COMPAT_CLIENT_INSTALL_PATH` to the Steam directory. The test requires the x86_64 loader layout used by Proton Experimental 11. Both `tests/windows_child.rs` and CLI `--launch` enable Linux `PR_SET_CHILD_SUBREAPER` via safe `rustix` (`0` `unsafe`) before spawning so orphaned descendants in the launched subtree (including Wine/Proton WoW64 32-bit child processes) stay under our ancestry under Yama `ptrace_scope = 1`; this applies only to the launched subtree and does not bypass Yama for externally launched processes, separate user namespaces, or non-dumpable targets. After child exit, `reap_adopted` individually reaps already-exited (`Z`) adopted zombies with `waitpid(Some(pid), NOHANG)` without signaling or terminating running adopted processes. No game, Steam launch or external script is exercised.
- `packaging/matrix.py` only aggregates preflight results, including the SHA-256 digest of each supplied table. Use `--binary dist/Cheat_Star-0.9.4-x86_64.AppImage --appimage` for the packaged version. Compare results on identical inputs. The build replays `tests/lua_matrix.rs` through the library, executable and packaged CLI, including negative cases. Test fixtures never grant permission to execute a third-party table.

Use `bash packaging/windows-check.sh wine32` or `bash packaging/windows-check.sh proton32` for the 32-bit WoW64 checks (including code caves, `createThread` and the speedhack), or `bash packaging/windows-check.sh all` to run both x64 (including live Auto Assembler `[ENABLE]`/`[DISABLE]` code caves and Lua `allocateMemory`/`deAlloc`) and x86 across Wine and Proton. The default `both` mode builds both PE variants, validates both headers, and runs live x64 Wine and Proton checks.

Run `cargo test --locked --no-default-features --test linux_child sparse_unknown -- --ignored` for the two Linux pagemap checks. They require Python 3, 5 GiB of virtual address space and permission to read the test child's pagemap. One check exercises 2 GiB and 5 GiB sparse mappings with limits of 512 and 64 MiB respectively. The other verifies that unfaulted private and shared file mappings both survive the first scan.

`packaging/build.sh` runs `packaging/check.sh` before packaging. The checks include a profile-free desktop build. Run `bash packaging/check.sh` from the source directory to check the desktop and CLI builds. The default binary includes the GUI. A CLI-only build uses `cargo build --locked --no-default-features`. The package checks exercise two independent Lua tabs and compare both guides with the source archive.

The [scanner tests](src/scan/tests.rs) cover signed floating zero, dense refinements and fixed-point scaling. The [Linux integration suite](tests/linux_child.rs) compares watch results and page previews with a sparse memory image. It also checks read-only scans, table round trips, cancellation and process exit. The [child](tests/fixtures/scan_target.rs) updates its own named data on request. The package verifier checks that the source archive contains both Rust files and that the AppImage excludes the helper executable.

## Checking mixed Lua and AA records

The local preflight inventories direct Lua calls in each record prepared with read-only local data. Run this command from the source directory.

```sh
./dist/Cheat_Star-0.9.4-x86_64.AppImage --appimage-extract-and-run --check-mixed tests/fixtures/local-data.xml --local-data
```

Expect `prepared_records` to be zero and `local_prepared_records` to be one. The `local_api` inventory should show five available calls, including three local reads. Package checks also exercise a helper assigned in a different record, an unknown name, image reads and simulated writes without executing the fixture. They break a Lua block on line 9 and verify that the local preflight reports the syntax error while the default result still identifies `alloc`.

To test execution, explicitly selected Lua records can read their own local exports. Run `cheat-star --run-lua tests/fixtures/local-data.xml 41 --local-data 41@0` from the extracted sources. The AppImage check verifies output 1 and 2, rejection without the flag and rejection with an image. [Nineteen tests](tests/lua_local_data.rs) cover selection, lifetime, callbacks, read limits and the local API inventory.

The `--check-mixed` report includes a local memory model for data and declaration candidates. The package checks compare a valid eight-byte model with a conflicting initialization. [Ten tests](tests/lua_local_memory.rs) exercise numeric widths, bounds, aliasing, independent activations and release. To verify the exports of eligible records in a local table, run `cargo run --locked --offline --example local_memory -- TABLE.CT`. This example only edits temporary Rust buffers. The summary appears under `mixed_summary.local_models` in the roadmap report. A ready model does not permit execution of an AA directive.

The command also includes an allocation review for every record first rejected at `alloc`. The source archive includes [eight allocation tests](tests/lua_allocations.rs). Package checks verify that a synthetic record with eight bytes of data has a matching release and a second blocker at `label`. The strict runtime still rejects the original declaration. See `mixed_summary.allocations` in the roadmap report for aggregate counts. From the source directory, check the synthetic fixture with the local AppImage.

```sh
./dist/Cheat_Star-0.9.4-x86_64.AppImage --appimage-extract-and-run --check-mixed tests/fixtures/lifecycle.xml
```

Expect three prepared records and zero partial records. Package checks also use a synthetic record with two different findings. Static AA analysis reports line 6 and the offline planner rejects line 5. [Fourteen regression tests](tests/lua_mixed.rs) cover duplicate IDs, phase and line attribution, invalid input and the distinction between analysis and execution. `packaging/roadmap.py` includes each table’s `mixed_check` and a combined `mixed_summary`. Counts in this summary refer to records, while `aa_blockers` counts affected hotkey bindings.

## Checking the Lua lifecycle

The 0.9.4 build runs [integration tests](tests/lua_matrix.rs) before moving the packages into `dist/`. The Rust library, local CLI and AppImage replay the same [synthetic XML table](tests/fixtures/lifecycle.xml) at three virtual deadlines. Each deadline runs twice. The test compares complete JSON reports or full Lua errors, including the traceback. The CLI must exit with status 1 and write no partial JSON on failure.

To repeat this comparison from the source directory with a local AppImage, run the following command. Without the environment variable the test compares just the library and local CLI.

```sh
CHEAT_STAR_TEST_APPIMAGE="$PWD/dist/Cheat_Star-0.9.4-x86_64.AppImage" \
  cargo test --locked --offline --test lua_matrix
```

The default runtime directives remain `define` and `assert`. The source archive includes `packaging/roadmap.py` for comparing reports across builds.

XML actions require `--allow-hotkey RECORD_ID`. A virtual key can activate a trusted Lua record or change a numeric value in a private image with `--simulate-writes`. The package checks exercise two bindings on the same virtual F5, ordered AA byte assertions, a deliberate mismatch and record cleanup. Keyboard input stays inside the session. Opening the editor leaves all script bindings inactive.

Lua 5.3 is bundled. Virtual keyboard, component and dialog calls appear separately in `--audit-lua` as `virtual_calls`. For trusted scripts, `--run-lua TABLE.CT --responses INPUT.json` replays a bounded list of answers. Package checks exercise cancellation, explicit replies, virtual timers and clipboard isolation without using a desktop. From the extracted source tree, check the demo using the AppImage path on your system.

```sh
./Cheat_Star-0.9.4-x86_64.AppImage --appimage-extract-and-run --check-lua examples/tour.CT
./Cheat_Star-0.9.4-x86_64.AppImage --appimage-extract-and-run --audit-lua examples/tour.CT
./Cheat_Star-0.9.4-x86_64.AppImage --appimage-extract-and-run --run-lua examples/tour.CT
./Cheat_Star-0.9.4-x86_64.AppImage --appimage-extract-and-run --run-lua examples/tour.CT --memory examples/tour.json
./Cheat_Star-0.9.4-x86_64.AppImage --appimage-extract-and-run --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 250
./Cheat_Star-0.9.4-x86_64.AppImage --appimage-extract-and-run --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 500
./Cheat_Star-0.9.4-x86_64.AppImage --appimage-extract-and-run --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 750
./Cheat_Star-0.9.4-x86_64.AppImage --appimage-extract-and-run --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 1000 --simulate-writes
./Cheat_Star-0.9.4-x86_64.AppImage --appimage-extract-and-run --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 1250
./Cheat_Star-0.9.4-x86_64.AppImage --appimage-extract-and-run --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 1500
./Cheat_Star-0.9.4-x86_64.AppImage --appimage-extract-and-run --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 1750
./Cheat_Star-0.9.4-x86_64.AppImage --appimage-extract-and-run --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 1750 --simulate-writes
```

Expect one table script and no compiler errors. The audit should report 34 direct calls and zero unresolved calls. Pass multiple files to rank unresolved names without running their Lua scripts. Without an image the initializer prints nothing. With the bundled fictional image the JSON output shows Energy 100 and Movement speed 1.5. The latter follows two pointers. Advancing the virtual clock by 250 ms adds one timer callback and an Energy sample of 100. At 500 ms the second callback starts at the second pointer and rebuilds the final offset. Movement speed should read 3FC00000 in hexadecimal and 1.5 as a number. At 750 ms the third callback reads Nova from UTF-16LE data and looks up the label Full for energy 100. At 1,000 ms with simulation enabled, the final callback reads 64 00 00 00 and changes five bits to obtain 676. The report shows one write spanning two bytes. A new run starts at 100. At 1,250 ms a temporary group is duplicated. The callback deletes the original, reads Nova from its copy and deletes the copy. The final count should be five. At 1,500 ms the byte pattern and UTF-16 scans agree on address 00001400 for Nova. Expect five callbacks at 1,500 ms without simulation. At 1,750 ms the demo scans for the Single value 1.5, the Double value 12 and a five-bit field starting at bit 6. The last output ends in 00001 for a read-only run or 01010 with simulated writes. All record and list changes stay in Lua. Use `--run-lua` only with trusted scripts. To permit an additional script dependency append `--allow-record ID` after the selected record’s decimal ID. The package checks exercise a two-record table with a synthetic memory image. They verify denial without the extra ID, then activation, context restoration and automatic cleanup with it. See the [English guide](GUIDE.md#offline-lua-53-engine) for the offline API subset and limits.

The demo is in the source archive. Check **Ctrl+I → Graph** with the demo to follow the Lua references to #11 and #12. The CLI reports indexed Lua calls, skipped arguments, partial indexing, graph targets and ambiguities. Counts are static and apply to one table at a time. The output also counts scripts containing Lua, distinct Auto Assembler names, potential dependent rows, names declared by multiple scripts and partial indexes. This command reports static compatibility counts without reading game memory, running scripts or saving settings. Exit code 0 means the XML loaded, even if some entries are unsupported. Codes 1 and 2 indicate a load error and invalid arguments respectively.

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

## Before publishing

1. Update the version in Cargo.toml, Cargo.lock and the example commands. Build from a clean source tree.
2. Run the tests and packaging commands above. Verification runs without a display or FUSE in a temporary user profile. It checks loading, error handling, launcher installation, updates, removal and checksums.
3. Launch on representative Wayland and X11 systems. Check the icon, demo, file chooser, saving a copy and reopening it. The optional live tests require a separate suitable session.
4. Inspect the source archive and the AppImage's `usr/share/doc/cheat-star` directory. Run `--appimage-extract` in an empty directory to inspect the contents. Review LICENSE, the generated THIRD-PARTY.txt inventory, embedded fonts and the runtime's linked library notices and source obligations before redistribution.
5. The three release files in `dist/` are the AppImage, source tarball and SHA256SUMS. The build neither signs nor uploads them. Keep third-party tables, game data and local settings out of releases.
