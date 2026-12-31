# Cheat Star · Compatibility matrix

[README](README.md) · [User guide](GUIDE.md) · [Matrice in italiano](COMPATIBILITY-IT.md)

This page records what was tested with version 0.9.4 on Linux x86_64, as of 30 December 2026. For a short overview see [What works where](README.md#what-works-where).

**In short:** scanning, writing, pointers, scripts with code caves, watchpoints and the speedhack pass automated tests under Wine 11.23 and Proton Experimental, in 64 and 32 bit. On native 64-bit Linux separate tests cover the same areas, except the speedhack, which is not supported there. Four tables were used in three real games. Only one of them was an unmodified table made for Cheat Engine on Windows, so expect that some tables need changes.

Each row concerns only the indicated context. **S** means passed, **B** blocked by the indicated limit, **N** not tested, **—** not applicable. A negative proof passes when the engine refuses the expected operation. The refusal remains a limit for whoever uses the table.

## Reproducible cases

| Case and context | XML | Copy and reopen | Resolution | Lua compilation | Start | Effect | Stop | Restart | Proof and limit |
|---|---|---|---|---|---|---|---|---|---|
| Group 10, children 11@1 and 11@2, offline | S | S | S | S | S | S | S | S | [Group](tests/lua_matrix.rs) after modifying the second child. Before the fix the veto cancels the start and releases the first child. |
| Dependencies 41@0…2, virtual clock | S | — | S | S | S | S | S | S | [Lifecycle](tests/lua_matrix.rs) at 5 ms. Expected errors at 4 and 6 ms. |
| Pool and Item, 41@0, local memory | S | — | S | S | S | S | S | S | [Local data](tests/lua_local_data.rs). Exported labels give read access only during the authorized cycle. |
| Bytes 41, AA and Lua, image | S | — | S | S | S | S | S | S | [XML](tests/fixtures/bytes.xml) and [image](tests/fixtures/bytes.json). Two cycles 40 → 42 → 40, verified with library, CLI and AppImage. |
| Bytes 42, AA only, image | S | — | S | — | S | S | S | S | Same proofs with two `db`, two `assert` and zero Lua blocks in the entry. |
| Bytes 41 without simulation permission | S | — | S | — | B | — | — | — | [Faulty plans](tests/lua_matrix.rs). Refusal before the initializer, as for a missing or ambiguous pattern, an alias cycle and native instructions. |
| Score and reserve, Linux child | S | S | S | — | — | S | — | — | [Scan and watch](tests/linux_child.rs) and [terminal](tests/terminal.rs). The process stays read-only. |
| Timer 8 and pointer, cooperative child | S | — | S | S | S | S | S | S | [Cooperative proof](tests/linux_child.rs). The test reads the result from the copy and forwards only the named field's value to the child. Two cycles per destination, with `REPOINT`. |
| Nested group, activation without automatic deactivation | S | — | — | S | B | S | S | — | Intentional [veto](tests/lua_matrix.rs) on the sibling. The descendant is released even if the parent has activation only. Two independent attempts. |
| Records 14, image and simulated writes | S | S | S | S | S | S | S | S | [Records](tests/fixtures/records.xml). Two children, duplicate ID, custom type, two tabs, symbol and AOB. The pair 40 and 163 goes to 42 and 42, then back to the initial values. 256 and overlapping destinations refused without partial writes. |
| Layout 50, AA and Lua on image | S | S | S | S | S | S | S | S | [Layout](tests/fixtures/layout.xml). Module with name, label, two words and an integer. Read of 42 and restore of 40. |
| Layout 51, AA only on image | S | S | S | — | S | S | S | S | One `dq` row, four bytes and an integer. Comparison of all initial and final bytes over two cycles. |
| Layout, faulty variants | S | — | B | — | B | — | — | — | Duplicate labels, labels missing position or origin, wrong sizes and excluded instructions stop before the initializer. |
| Cooperative 8, Linux and named field | S | — | S | S | S | S | S | S | [Table](tests/fixtures/cooperative.xml) and [protocol](tests/linux_child.rs). Lua on four simulated bytes. The test applies the value with the child's protocol. Two callbacks, two cycles per field, two processes. At 0 ms and with entry 9 in error no value is delivered to the child. |
| Hotkey 41, key A, simulated copy | S | — | S | S | S | S | S | S | [Two independent sends](tests/lua_matrix.rs) with outcome 42. Refusal without consent to simulation. |
| Score 41, Wine 11.23 x64 | S | S | S | S | S | S | S | — | [Windows child](tests/windows_child.rs), 64-bit pointer, disassembly `push r15`, PE module `size 0xd000` + AOB, pointer scan & rescan `["cs-score.exe"+3008]+0`, live Lua RO/RW bridge, live AA code cave `[ENABLE]`/`[DISABLE]` (`alloc`/`dealloc`, `cave_hits == 3`), `createThread`, speedhack, Lua `allocateMemory`/`deAlloc`, two cycles 40 → 42 → 40 and exit. |
| Score 41, Wine 11.23 x86 (WoW64) | S | S | S | S | S | S | S | — | [Windows child](tests/windows_child.rs) with `PR_SET_CHILD_SUBREAPER` (`rustix`, `0` `unsafe`): `cs-score32.exe`, 32-bit pointer width, PE32 disassembly `push ebp`, PE32 module `size 0x9000` + AOB, pointer scan & rescan `["cs-score32.exe"+3004]+0`, live Lua RO/RW bridge, live AA code cave (`cave < 0x8000_0000`, `int 0x80` path), `createThread`, speedhack, a cave beside 4035 MiB of game memory, Lua `allocateMemory`/`deAlloc`, two cycles and exit. |
| Score 41, Proton Experimental 11.0-20261221 x64 | S | S | S | S | S | S | S | — | [Windows child](tests/windows_child.rs) in the temporary Proton prefix: `cs-score.exe`, 64-bit pointer width, disassembly `0x140001000: push r15`, PE module `size 0xd000` + AOB, pointer scan & rescan `["cs-score.exe"+3008]+0`, live Lua RO/RW bridge, live AA code cave `[ENABLE]`/`[DISABLE]` (`alloc`/`dealloc`, `cave_hits == 3`), `createThread`, speedhack, Lua `allocateMemory`/`deAlloc`, two cycles and exit. |
| Score 41, Proton Experimental 11.0-20261221 x86 (WoW64) | S | S | S | S | S | S | S | — | [Windows child](tests/windows_child.rs) with `PR_SET_CHILD_SUBREAPER` (`rustix`, `0` `unsafe`): `cs-score32.exe`, 32-bit pointer width, PE32 disassembly `0x401000: push ebp`, PE32 module `size 0x9000` + AOB, pointer scan & rescan `["cs-score32.exe"+3004]+0`, live Lua RO/RW bridge, live AA code cave (`cave < 0x8000_0000`, `int 0x80` path), `createThread`, speedhack, a cave beside 4033 MiB of game memory, Lua `allocateMemory`/`deAlloc`, two cycles and exit. |
| Mono program, native Linux and Proton Experimental x64/x86 | — | — | S | S | S | S | S | — | [Live test](tests/mono_live.rs) on a [small C# program](tests/fixtures/mono.cs): classes, fields, static data, objects, Lua `mono_*` and a hook on `Class:Method`, enabled and disabled. IL2CPP and Unity's own Mono are not covered by an automated test. On 26 December 2026 the user confirmed by hand that assemblies and classes are listed in Plague Inc: Evolved (Unity Mono, native Linux) and Dawn of War IV (IL2CPP, Proton x64). Values, hooks and `mono_*` scripts were not part of that check. |
| Dominions 6, native Linux (manual proof) | S | N | S | S | S | S | S | S | First real `.CT` table executed in a match; enable→effect→disable→re-enable cycle confirmed by the user. Manual proof, not an automated repo test. |
| Dawn of War IV, Proton x64 (manual proof) | S | N | S | S | S | S | S | S | `DawnOfWar4_Proton.ct`, `GameAssembly.dll` PE64 (Unity IL2CPP, recent game): 23 native AA `alloc`/`dealloc` pairs + remote ±2 GiB code caves, `registersymbol`/`label`, x86-64 asm; intra-module caves + `patchCode`/`permissions`. Full cycle verified. Table tailored for Cheat Star (build-locked SHA256/timestamp). |
| Dawn of War IV, unmodified Windows table (manual proof) | S | — | S | S | S | S | — | — | `Dawn of War IV Cheat TableV9.ct`, made for Cheat Engine on Windows and used without changes: 400 KB of table Lua, a build check, mixed Lua and AA records that enable each other. The user confirmed on 26 December 2026 that it works in the game. Stopping and restoring the original bytes was checked only in a separate process with the same `GameAssembly.dll`. Records that export a text file do not work, because scripts cannot write files. |
| Prototype, Proton x86 (manual proof) | S | N | S | S | S | S | S | S | `Prototype_Proton.ct`, `prototypeenginef.dll` PE32 (~2012): code injection via intra-module caves + `patchCode` (this table does not use remote alloc). Full cycle verified. Demonstrates 32-bit code injection; 32-bit remote caves are now also available (see the Score 41 x86 rows). |

The Dominions 6, `DawnOfWar4_Proton.ct` and Prototype rows above are **manual proofs on real games** (25 December 2026, confirmed by the user including the disable/re-enable cycle), distinct from the automated fixture tests and from the static sample audit. The tables are tailored for Cheat Star (build-locked, Italian assertions, some Lua APIs such as `patchCode`/`permissions`); the native AA part (`alloc`/`registersymbol`/`label`/asm) is standard CE syntax. The `Dawn of War IV Cheat TableV9.ct` row is the first **unmodified third-party CE table** proven live (26 December 2026); breadth on arbitrary unmodified tables remains to be established. A “Proton” entry in the static sample indicates only the variant's name, not a live proof.

Tables must be plain XML. Binary or encrypted formats (`.CETRAINER`) are out of scope. The [user guide](GUIDE.md) and the [reference](REFERENCE.md) describe the features. Injection templates were tested live on native Linux only. Packages are checked offline, see [RELEASE.md](RELEASE.md).

The PE32 and PE32+ header test uses both compiled binaries. By enabling Linux `PR_SET_CHILD_SUBREAPER` through safe `rustix` (`0` `unsafe`, `#![forbid(unsafe_code)]` intact), orphaned descendant processes spawned in the launched subtree (such as `cs-score32.exe` under WoW64) remain adopted by Cheat Star instead of `systemd --user` or PID 1, preserving the ancestry required by Yama `ptrace_scope = 1`: both **Wine32** (`wine-11.23`) and **Proton32** (`Proton Experimental 11.0-20261221`) are verified full **PASS** (32-bit pointer, disassembly `push ebp`, PE32 AOB, pointer scan `["cs-score32.exe"+3004]+0`, live Lua RO/RW, live AA code cave, `createThread`, speedhack) together with the corresponding **Wine x64** and **Proton x64** paths. `PR_SET_CHILD_SUBREAPER` covers only the subtree launched with `--launch` or by the test: it does not bypass Yama for processes already started externally, separate user namespaces or non-dumpable processes. At session end `reap_adopted` individually reaps only already-terminated zombies (`state == 'Z'`, `waitpid(Some(pid), NOHANG)`), without sending signals or terminating still-active adopted processes.

The Windows tests use exclusively [score.c](tests/fixtures/score.c) and [temporary prefixes](packaging/windows-check.sh) (`wine`, `proton`, `both`, `wine32`, `proton32`, `all`). The test launches the Wine loader or the loader bundled with Proton with `PR_SET_CHILD_SUBREAPER` active and verifies the PID and the PE path. No changes to system permissions. Steam launches and games remain outside the results.

[The comparison suite](tests/lua_matrix.rs) runs the reference families twice with library, CLI and AppImage. It compares the JSON reports or the full errors and the absence of a partial report. It also covers timers, memory limits, instructions, dependencies, veto and reactivation. The results concern the recorded combinations.

## Filters and reads

The columns compare the `first` and `next` filters with `query` over the same byte sequence, at equal range and alignment. **E** indicates equivalent semantics, **D** a difference to consider, **A** a type absent in `query`, **—** a filter excluded for that type. `Unknown` is only for starting. The four relative filters require a previous baseline. The [Linux suite](tests/linux_child.rs) uses the child protocol to check known fields and expected values. The table describes the rules, without implying a separate proof for each combination.

| Native type | Unknown | Exact | Between | Changed / Unchanged | Increased / Decreased |
|---|---|---|---|---|---|
| U8, U16, U32, U64 | E | E | E | E | E |
| I8, I16, I32, I64 | A | A | A | A | A |
| Fixed32x1000, Fixed32x100000, Fixed64x100000 | A | A | A | A | A |
| F32, F64 | E | D | D | D | E for finite values |
| Utf8, Utf16 | — | D | — | E | — |

- Signed integers and fixed scales require the native path. The range path uses unsigned integers. Do not automatically interpret one as the other.
- The native path compares exact numeric values and inclusive bounds in the source type. The range path follows the [rounding rules](src/scan/offline/floating.rs). From −0 to +0 the bytes change and the numeric value stays the same. `Changed` detects the difference only in the native path.
- Native text search compares bytes. To compare it with `query` use `case_sensitive` and the same encoding and length. AOB masks, bit fields and filters for a specific quantity's change are available through `query`. The [native path](src/scan/source.rs) separates adjacent regions. Range search on the image may merge compatible contiguous segments. Neither path fills the gaps.
- The Linux child provides real `rw-p` maps for searching and an `r--p` page for consultation. The `executable_range_uses_real_mapping_flags` test checks `+X-W` on the child. The [simulated maps](src/scan/tests.rs) cover `rw-s`, `rwxp` and the exclusion of `/dev/`. [Range searches](src/scan/query.rs) on a live process stream multiple readable mappings without the old single-region 4 MiB limit.

## Historical third-party sample

The [static report](packaging/roadmap.py) verifies 17 tables. The fingerprint is `62dda5e6091581f1fdbdcd4d74e478a3597dae1183897d5bf1a697488cbad98e`. Each family passed XML reading and compilation of the indicated blocks. This audit is **static**: it does not execute live effects. Separate manual live proofs (25–26 December 2026) exist for Dawn of War IV (Proton x64, tailored and unmodified `Cheat TableV9.ct`), Prototype (Proton x86) and Dominions 6 (native) — see “Reproducible cases”. For the other sample families, live effects and cycles remain **N**. The individual file data stays local. [The on-disk proof](examples/check.rs) saved a copy of each table, verified reopening, refusal to overwrite, and a modification in a second temporary file. All 17 proofs passed.

`--capabilities` returns, for each index and ID, a family, the XML outcomes, compilation, direct calls, hotkey constraints and untested phases. `--memory` adds entry resolution and plan checking with and without simulation. The [summary](packaging/matrix.py) on the sample without an image distinguishes 316 groups, 1,019 values and 419 scripts. In engine `46d8563` the first classification indicated 48 possible local models and 47 blocks. After the fix, the preflight also verifies Lua compilation and the full local plan. On the same sample there are 1,000 prepared reads, 316 groups, 311 offline compilations, 32 image requests, **13 prepared local models and 82 blocked entries**. The 35 reclassified entries stopped at the first `alloc`. The 393 entries with Lua contain the 755 compiled blocks.

| Sample family and variants | Files | Compiled blocks | Mixed prepared / mixed | Hotkeys prepared / hotkeys |
|---|---:|---:|---:|---:|
| BG3, including Proton | 2 | 156 | 0 / 1 | 34 / 42 |
| CK3 1.20.1.1 and 1.20.1.2, two Linux | 3 | 286 | 13 / 36 | — |
| Dawn of War IV, including Proton | 2 | 73 | 0 / 15 | — |
| Native Linux table of the sample | 1 | 43 | 0 / 5 | — |
| Mortal Shell II, including Proton | 2 | 86 | — | 4 / 5 |
| Prototype, including Proton | 2 | 14 | — | — |
| RDR2, Lua and Proton | 3 | 19 | — | 6 / 6 |
| Stellaris 4.5.2, Linux and Steam | 2 | 78 | 1 / 26 | — |
| **Total** | **17** | **755 / 755** | **14 / 83** | **44 / 53** |

Standard preparation happens without an image, with a second attempt for local data. The remaining 69 mixed entries require other operations, including native instructions, origins or unresolved symbols. Eight hotkeys first encounter `aobscanmodule` and an `alloc`. The path with an image requires a check for each entry. The live proofs of 25–26 December 2026 use tables tailored for Cheat Star (DoW4, Prototype, Dominions 6) plus one unmodified third-party CE table (`Dawn of War IV Cheat TableV9.ct`); breadth on arbitrary unmodified third-party CE tables remains to be established. To distinguish the initial obstacle from compilation use `--capabilities`, `--check-mixed --local-data` and `--check-hotkeys` as described in the [reference](REFERENCE.md#static-checks).

## Desktop

The [keyboard proof](src/scanner/flow.rs) uses eframe's graphic cycle. After the first reopen it terminates the child, verifies that reads have expired and the document is intact, picks a new PID, runs another scan, adds the result and reopens the second copy from disk. The independent X11 proof uses [XTest](packaging/x11-keys.py) on the private Xvfb server and waits for events delivered by winit. The other proofs simulate the main window's keys in egui. The undo test uses deterministic events.

| Procedure | Wayland IT / EN | XWayland IT / EN | Independent X11 IT / EN |
|---|---|---|---|
| [Full flow](packaging/desktop-check.sh) with test paths and virtual KWin | S / S | S / S | — |
| [Flow with Xvfb](packaging/x11-check.sh) | — | — | S / S |
| [GTK picker via portal](packaging/portal-check.sh) with cancel, three open calls and two saves | S / S | — | S / S |
| Physical keyboard and manual visual check | N / N | N / N | N / N |

The GTK portal runs on private Xvfb in both configurations, while the main window uses the indicated backend. GTK reported it could not associate the dialog with the main window. The test verifies files and results. Window position and physical focus remain to be checked manually with the [key sequence](GUIDE.md#keyboard-shortcuts). To repeat the checks see [RELEASE.md](RELEASE.md).