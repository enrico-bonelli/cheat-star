# Cheat Star · English guide

[README](README.md) · [Linux releases](RELEASE.md) · [Guida italiana](GUIDA.md)

## Preferences and recent tables

The desktop app starts in English, or in Italian when that is the language of your system. To choose one yourself, press **Ctrl+,** or click **⚙** and select **English**, **Italiano** or **Automatic**. The language changes immediately. This guide uses the English control names. Table content, custom types, module names and script text keep their original spelling. Some technical diagnostics and native file dialogs use the underlying library or system language. Enter decimal numbers with a dot in either language.

- **Recent** lists up to ten successfully opened or saved tables. Hover over a name for its path. Selecting a file uses the usual unsaved changes prompt. **×** removes one entry. **Clear recent tables** clears the list. Turning off **Remember recent tables** clears it and stops recording new paths.
- **Restore window and panel layout** remembers window size, maximization, both dividers and scanner visibility. On desktops that report a window position, the app requests a position within the available screen. Wayland normally controls placement. **Reset layout** restores the default size and dividers and shows the scanner.
- **Snapshot limit** shares the scanner's 1–4096 MiB setting. The default is 512 MiB.
- Preferences are saved locally in `$XDG_CONFIG_HOME/cheat-star/settings.json` or `~/.config/cheat-star/settings.json` when the variable is missing or relative. The file is replaced atomically with owner-only permissions. Recent paths are stored in plain text where possible. No process IDs, memory, scan inputs, results, watch bindings or CT contents are saved in preferences. Restarting never reopens a table or attaches to a process automatically.

## Start screen

The last project you used appears as a preview. Select another game to browse its linked tables and recent files. Clicking a file activates its project only after the table loads successfully. **Open project** restores the workspace without opening a table. **No project** shows global recent files. Use **Manage projects** or **Ctrl+P** to organize links.

The quick actions **Open a table** (**Ctrl+O**), **New table** (**Ctrl+N**), **Value scanner** (**Ctrl+L**) and **Explore the example** start outside the previewed project. Dropping a file on the start screen does the same. A valid table path on the command line opens directly. Press **Esc** or choose **Workspace** to skip the start screen. Clear **Show start screen at launch** to skip it permanently. Change this setting at any time in **Preferences**.

## Table library

Open **Library** with **Ctrl+B** from the start screen or editor. The library lists explicitly imported files and links from all projects. The recent file history is separate. **Import files…** supports multiple selections. **Import folder…** recursively collects regular `.ct` files, ignoring case and skipping symlinks. Folder discovery stops after 100,000 directory entries. A failed discovery leaves the previous catalog intact. Keep the dialog open until discovery finishes. Reimport a folder to find new files.

- **Ctrl+F** selects the search field. Search by file path, project name, entry description, ID, type or address. Search is case insensitive. The preview shows up to three matching entries and the compatibility categories used by **Ctrl+I**. Counts come from static analysis of the saved file. They cannot establish that an address works in a running game.
- The star saves a favorite as an explicit import, even for a project link. Removing the star retains the import. **Duplicates** groups different paths with identical SHA-256 digests of the complete file. **×N** gives the group size. The other number on the row is the entry count. **Errors** lists unreadable or invalid tables. **Refresh** rereads the current paths.
- **Open a table** uses the current workspace and its normal unsaved edits prompt. **Link to project** adds a link to the active project. **Remove from library** forgets the explicit import and favorite. A file linked to any project stays visible until its links are removed in **Projects**. These operations never move or delete files.

The app stores up to 4,096 explicit imports in a 4 MiB `library.json` next to `settings.json`. This owner-only file contains a format version, absolute paths and favorites. The app builds the index in a background thread when you open the dialog. Entry text is held only in memory with a 512 KiB budget per table and 32 MiB overall. A **Partial entry index** notice means some entries may be missing from text searches. File paths and compatibility counts remain available. No scripts run and no game connection is required.

## Comparing saved tables

Open **Library** with **Ctrl+B**. Select the baseline (A), choose **Compare…**, then select the second version (B) or use **Browse…**. The second file does not need to be in the library. **Swap** reads the two files again in reverse order. **Select another** keeps A. **Back to library** returns to the previous selection and search. The editor, unsaved edits, recent files and project links stay unchanged.

- **Added** and **Removed** refer to the transition from A to B. **Modified** shows only changed fields. A move between groups counts as a parent change. Reordering siblings alone does not count as a change.
- Matching uses nonempty IDs unique in both tables first. Unmatched entries can pair by an exact, case-sensitive name unique among siblings under corresponding parents. These matches are labeled. Inspect reused IDs carefully, especially when comparing unrelated versions. Changing both ID and name can appear as a removal and an addition.
- **Review** lists unresolved candidates separately on each side. Its count is the number of unpaired rows, not a count of matched pairs. **Table data** groups format version, table Lua and other root XML changes in a separate result.
- **Ctrl+F** searches displayed names, field labels and value excerpts. Typed fields include descriptions, types, addresses, ordered offsets and scripts. Other child elements such as hotkeys are compared as raw XML, where formatting may matter. The comparison ignores per-entry `LastState`, comments between entries and attributes on the entry itself. Use the library duplicate filter to check for identical file contents.

To generate a JSON report offline, run `cheat-star --compare-tables before.CT after.CT`. The output contains `unchanged` and `changes`. Each change includes its kind, title, name-matching flag and before/after fields. Long values use bounded excerpts in both interfaces. Neither interface merges files, runs scripts or connects to a process.

## Game projects

Open **Projects** with **Ctrl+P**. Enter a game name and choose **Create project**. Creating a project from the global workspace keeps the current table and scan, including unsaved edits. Use **Link current table**, **Browse…** or **Link** in **Recent files** to pin a file by path. Clicking a linked file opens it. Hover for its full path. Saving a copy leaves the original link in place. Unlinking a file or deleting a project leaves the files on disk.

Each project remembers its value type, **Exact** or **Between**, alignment, snapshot limit and, when enabled, panel layout. The optional **Process filter** pre-fills the game picker. Choosing a process keeps the range mode and alignment. The language and window geometry apply across projects. The ten most recent files are separate for each project and the global workspace. Disabling **Remember recent tables** clears all histories while preserving explicit links.

Wait for any scan to finish before switching. Switching, leaving or deleting a project closes the table, disconnects the game and clears scan results and watches. Cancel the discard prompt to save a copy first. Every launch starts outside a project. You can also choose a project and open a linked table from **Ctrl+P**.

The catalog lives in `projects.json` next to `settings.json`. Both files use atomic replacement and owner-only permissions. Project names, filters and paths are local and unencrypted. The catalog excludes table contents, scan inputs, results, memory and the selected process ID. If the catalog is unreadable or has an unknown format, the manager reports the problem and leaves the file untouched.

## Run

For CLI-only use, build with `cargo build --locked --no-default-features` and run `target/debug/cheat-star --help`. The remaining desktop instructions assume the default `gui` feature.

Use a current stable Rust toolchain, a C linker, a Wayland or X11 desktop with OpenGL, and a desktop file chooser portal for the Open and Save dialogs.

```sh
cargo run --locked
cargo run --locked -- examples/tour.CT
```

Open a table with **Ctrl+O**, drop it on the window, or pass its path as the first argument. The bundled example uses fictional addresses and needs no running game.

The scanner opens above the address table. The left column shows results and entries, and the right column shows scan controls and the selected entry. Drag either divider to resize the panes. Double-click a divider to reset it. Toggle **Scanner** to give the table the full height or bring the results back. Hiding the scanner keeps the current search and any edits.

- Use **Ctrl+F** to filter by description, ID, address or variable type. The counter and arrows navigate direct matches. Parent groups remain visible for context. While the filter is focused, **Enter** and **Shift+Enter** cycle in either direction. **Esc** or **×** clears the filter and expands the selected entry's ancestors. Press **Ctrl+F** again to replace the query.
- Use the triangle or double-click a group to fold it. Select a row to inspect its fields and offsets.
- Press **F2** on a selected entry or double-click its description to rename it in the inspector. Right-click a row to rename it, edit its script or hotkeys, dissect its structure in memory, copy its address or live value, delete it (saved or new, with **Ctrl+Z** undo), or toggle watches/freezes. **Copy** and **Memory** open submenus.
- Tick the box in front of a row to run a script or freeze a value. Untick it to stop the script or release the value.
- Select several rows with **Ctrl+click**, **Shift+click** or **Ctrl+A**. The bar under the list activates, deactivates, edits, groups, duplicates or deletes them together, and so does a right-click. A click on the box of a selected row switches all selected rows.
- Scripts start one at a time from top to bottom and stop in reverse order of activation. If one fails, the others go on and a message names the failed ones. Deactivate scripts before you delete them.
- Edit existing plain descriptions, addresses, types (**Standard**, **Array of byte**, **Binary**), pointer chains, `<AssemblerScript>` entries, Table `<LuaScript>`, `<Hotkeys>`, and `<DropDownList>` selections in the inspector and dedicated dialogs. **Revert entry** resets all unsaved edits on the selected entry together.
- Use **Ctrl+S** to save under a fresh filename. The copy becomes the current document. Existing files are never replaced. Validation errors identify the exact entry ID and description.

## Check table compatibility

Press **Ctrl+I** or choose **Compatibility** in the status bar. Cheat Star analyzes the current document, including unsaved edits. The report runs without a process connection and starts no watches. Close and reopen it to analyze later edits.

| Filter | Meaning |
| --- | --- |
| Standalone | The type and address expression are understood and the base can be determined from the table. An address or pointer can still be inaccessible. |
| External | The expression is understood and requires a module or session symbol. A binding can supply a base address, but the game still needs to contain the expected data. |
| Unsupported | The type or expression cannot be interpreted. Hover over the diagnostic to read the full reason. |
| Scripts | Script records are kept for preview and export. Table Lua is indicated separately. |
| Groups | Containers organize child entries and may provide a parent address. |
| Live | This additional filter appears when active watches have sampled values. These rows also count toward their original categories. |

Search the entries by name, ID, address, type or diagnostic. Click a row to reveal it in the inspector, including inside a collapsed group. **Symbols** lists table definitions, unquoted external names and quoted modules separately. Counts include indirect dependencies of successfully compiled entries and count each row once per symbol. Select a name to show its dependent entries. With a process connected, **Bind** and **Unbind** manage unquoted external names for the current session. Bindings never enter the saved XML.

When an explicitly enabled script publishes a symbol, the desktop starts read-only watches on matching table entries up to the shared limit of 256. The table defines each row’s type and offset. A manual binding takes precedence. You can stop individual watches or use **Stop all**. Changing an address refreshes the displayed values without restarting stopped watches. Removing the symbol or ending the script session clears its automatic watches.

### Auto Assembler declarations

For tables with scripts, **Ctrl+I → Auto Assembler** shows script entries and literal declarations. Search by script description, ID or declared name. Hover over the script title for section markers. Click the title to open its inspector preview, or click a name to see the scripts that declare it and the supported entries using it. Line numbers start at 1 in the decoded script. The index covers the full script even when the preview is truncated.

- The report indexes literal names in single-line `registersymbol` lists and the first argument of `globalalloc` before the disable section. It looks for corresponding `unregistersymbol` lines in `[DISABLE]`, including wildcard cleanup. Names are ASCII case insensitive and repeated declarations within a script count once.
- Links use the compiled external base, including aliases and relative child addresses. Table definitions keep priority and quoted modules stay separate. If multiple scripts declare the same name, all candidates are shown. These links indicate potential dependencies only. The report never assigns an address, starts a watch, activates a script or runs Lua.
- The Auto Assembler index skips comments and delegates embedded Lua blocks to a separate static reader. It does not evaluate conditions, expand macros, load includes or infer dynamically generated symbols. The **!** marker indicates an incomplete index, for example a malformed directive or the 32,768 declaration limit per table. A missing link does not rule out a runtime dependency.

In italiano, apri **Compatibilità → Auto Assembler**. Seleziona un simbolo per vedere le possibili origini e le voci dipendenti. Il numero dopo **L** indica la riga nello script. Gli script restano inattivi.

### Static AA data layout

`cheat-star --check-aa TABLE.CT` returns JSON for every AssemblerScript, including Lua-only records. The engine shares its lexer with the desktop index and Lua checker. Entry indexes start at zero and line numbers at one inside the decoded script. Names are ASCII case insensitive.

- `define(Name, expression)` introduces a case-insensitive expression alias. The `definitions` list records its source line, phase, expression and numeric value when known. Address arithmetic uses hexadecimal by default, `#` for decimal and checked addition, subtraction and multiplication of offsets. Use `#16` or `$10` to specify sixteen unambiguously. The limit is 256 definitions per script and 1,024 bytes per expression. Cycles, duplicate names within a scope, names consisting solely of hex digits and collisions with table definitions are rejected.
- `alloc` and `globalalloc` carry literal sizes in decimal, or hexadecimal with `$` or `0x`. A computed size uses the expression rules above. The report pairs `dealloc` with allocations and `unregistersymbol` with exports. A missing cleanup line is left null. The parser does not reserve memory or evaluate placement hints.
- `label(name)` declares an alias. A declared label followed by a colon records the current relative position. A simple name or a base with a known signed offset followed by a colon starts a new origin. An indirect origin does not establish a layout position. Source checks can follow pointers in a supplied image. For example, after `pool:` and `dq 0`, a declared label starts at byte 8 of pool.
- `db`, `dw`, `dd` and `dq` use widths of 1, 2, 4 and 8 bytes. The parser counts integer literals, typed float and double literals of the matching width, and single-token symbolic expressions. Each reference counts as one element. Lua blocks, section changes and unsupported syntax interrupt position inference. A null position means the base or offset is unknown.
- `assert(source, pattern)` accepts packed or spaced byte pairs, including wildcards such as `??`, `6?` and `?4`. `readmem(source, size)` uses the size rules of `alloc` and advances the destination by that many bytes. Known source and destination ranges are checked against declared allocations. No bytes are copied.
- `align 10 CC` pads to a hexadecimal boundary of 0x10 with a declared fill byte of 0xCC. The default fill is zero. Unknown placement leaves padding and subsequent offsets unknown until an independent origin.
- `aobscan` and `aobscanmodule` record names, module names where applicable and pattern sizes in `pattern_symbols`. No search takes place. `symbol_links` lists candidate provider and consumer entry indexes for exported names used directly by checks, symbolic data or literal `createthread` targets. Multiple providers remain ambiguous. Thread directives remain unsupported.
- Use `--check-aa TABLE.CT --memory IMAGE.json` to check sources against one immutable snapshot for all phases. A quoted module name explicitly selects the image module. Unplaced local names and unresolved exports block fallback to equally named modules. A successful comparison reports `matched`, a readable span reports `readable`, and a difference reports `mismatch` with a zero-based byte offset. An unknown address reports `unresolved` and a missing span reports `missing`. Without an image, checks remain `unchecked`. The top-level `verification` counts these outcomes separately from syntax errors.
- `coverage` gives line counts and the first unsupported line for each phase containing AA. Signed relative positions are valid. The engine checks source and destination ranges against known allocations, following up to 64 levels of placed labels.
- `lifecycle` records the first section lines, counts and up to 32 advisory warnings per script. Warnings cover missing or repeated cleanup, unmatched names, unplaced labels, unexpected phases and repeated or reversed sections. `previous_line` links duplicates to the first occurrence. `lifecycle_warnings` totals the counts across all records. Warnings alone do not change the exit status or partial record count.
- A `dealloc` list uses spaces or commas. Wildcards keep the earliest explicit cleanup line. `dealloc(*)` excludes global allocations. Explicit deallocation of a global gets a warning. A missing AA release can be intentional or managed by Lua.
- `lifecycle.lua_symbols` records the first literal registration outside disable and the first literal unregistration during disable in embedded Lua. Calls never satisfy AA cleanup. Computed names, table-level Lua and conditional execution are outside this check. `lua_index_partial` indicates skipped or incomplete references in the embedded Lua index, including lookups. The report retains at most 32,768 Lua symbol names across records.
- `unsupported_operations` counts every unsupported line by operation per record and across the table. The report includes up to 16 findings per script and keeps the first structural error. Unsupported operations such as native instructions, includes and general text macros count toward `partial_records`. Check `mixed_partial_records` for the mixed subset. The limits are 16,384 scripts and 131,072 nonempty AA lines. Lines over 4,096 bytes and data rows with more than 64 symbolic operands are unsupported.
- Exit status 1 reports a load failure, a limit failure or a structural error such as a duplicate declaration or a data span exceeding the declared size. A mismatch, missing span or unresolved check with an explicit image also returns 1 after the JSON report. Invalid arguments return 2. Unsupported lines alone allow status 0. No script runs and no native code is generated. Check Lua syntax separately with `--check-lua`.

### Mixed record diagnostics

Run `cheat-star --check-mixed TABLE.CT` or call `Table::check_mixed()`. The JSON inventory includes each record containing both AA and a nonempty Lua block, regardless of hotkey bindings. A completed report exits with status 0 even if a record is rejected. File or analysis failures return 1, invalid arguments return 2.

- `entry` is the original zero-based slot. `selector` is `ID@ENTRY` or null for an invalid ID.
- `static_finding` is the earliest AA error or unsupported operation by source line, including bounds errors found during final checks. Null means static analysis found neither. `partial_records` counts rows with a finding.
- `preflight.status` is `prepared`, `aa_rejected`, `lua_error`, `invalid_id` or `plan_error`. The same planner used by the offline runner checks each record independently. AA rejection takes precedence over embedded Lua compilation. The finding identifies the phase, one-based line in the decoded script, operation and code. Use `--check-lua` for compiler messages.
- `prepared_records` counts records that pass planning and compilation in isolation. An AA assertion sets `requires_memory`. The table initializer is compiled separately and reported in `initializer_error`. The check never executes Lua or assembler and never validates addresses, image contents or runtime API availability.

#### Comparing local data with the default preflight

Use `cheat-star --check-mixed TABLE.CT --local-data` or `Table::check_mixed_with_local_data()`. The flag takes no selector in this command. Each ready model is checked as an independent root, with the same planner as `--run-lua`. No allocation is activated and no user code runs.

- The default `preflight` and `prepared_records` remain intact. Each ready model gets a second `local_preflight` result. Inspect the model rejection, allocation class or original finding for the other records.
- `local_prepared_records` counts additional roots that pass planning and Lua compilation. The initializer has its own diagnostic. Successful compilation does not verify runtime globals, callback behavior or compatibility between records.
- The roadmap report groups local outcomes under `mixed_summary.local_preflight`. `totals.mixed_prepared_either` adds the disjoint default and local counts. The default CLI report omits the optional fields.

#### Reading the local API inventory

Each successfully prepared local root has a `local_api` object. It counts direct global call sites in that record, including nested functions, with up to five examples per name. The initializer can supply assignment hints but contributes no calls. A failed compilation produces no partial inventory.

| Field | Availability in the local run |
|---|---|
| `available_calls` | `offline` and `virtual` functions, plus `local_data` readers such as `readInteger` |
| `image_calls` | `memory` functions that require an image, such as `readString` |
| `simulation_calls` | `simulation` functions that require simulated writes on an image |
| `assigned_calls` | `table_assigned` names assigned in the initializer or this record |
| `unresolved_calls` | No matching adapter function or assignment in this root’s scope |

The general `--audit-lua` command uses its original image-based classification for shared readers. The roadmap report compares both scopes. `mixed_summary.local_api.assigned_elsewhere` counts unresolved sites whose names have assignments elsewhere in the same table. These sites remain in the unresolved total. Assignment hints do not establish callability or execution order. Methods and indirect calls are outside the inventory. A known reader can still receive an invalid argument or a symbol that is out of scope.

#### Reviewing local declarations

When `preflight` first rejects `alloc`, `allocation_review` adds an independent, static classification. It neither allocates memory nor changes the strict planner. The analyzer applies these rules in order.

| Class | Evidence |
|---|---|
| `invalid` | The first declaration cannot be indexed, a structural error was found or data exceeds its allocation. |
| `native` | Unsupported operations include a recognized instruction mnemonic. This heuristic does not decode bytes or identify every possible instruction. |
| `opaque` | Other unsupported syntax, global allocations, pattern declarations or `readmem`. |
| `unresolved` | A data position, alignment or named reference cannot be verified locally. |
| `declarations` | No explicit data rows remain to verify. |
| `data` | Every explicit data row fits a known local allocation. |

- `locals` lists declaration lines, sizes and optional `dealloc_line` values. `declared_bytes` sums local sizes only. `data_end` is the largest exclusive end offset of a confirmed data row in that allocation. Overlaps count once toward this maximum. A null value means no confirmed row. Unplaced and out-of-bounds rows have separate counters.
- Symbol counts use distinct names per record from labels, exports, data, checks and indexed opaque references. A unique provider in another record counts as external. Unplaced labels and missing or ambiguous providers count as unresolved. These counts do not inspect arbitrary Lua or instruction operands. `lifecycle_warnings` mirrors the literal AA cleanup checks.
- With a valid first declaration, `next_blocker` reports the first remaining AA rejection after discounting all recognized standalone local `alloc` declarations. It uses the same phase and line numbering as `preflight`. Null means no further AA rejection was found or `first_declaration_valid` is false. This pass cannot establish Lua execution compatibility.

#### Local memory model

For records classified as `data` or `declarations`, `--check-mixed` also reports `local_model`. A ready model contains sizes, value counts and the allocation line, byte offset and lifetime of each exported symbol. A rejection includes a line and reason. Model readiness is independent of `preflight.status`. The default runner rejects `alloc`. Select eligible records explicitly for read-only access.

- The model stores sparse initializers and limits the sum of local allocation sizes to 1 MiB per record. Each activation gets separate zero-filled buffers. Only numeric literals in shared and enable data rows are initialized. Explicit rows must be disjoint, even if overlapping values would be equal.
- `db`, `dw`, `dd` and `dq` store 1, 2, 4 and 8 bytes in little-endian order. Integers default to hexadecimal, with `#` for decimal and optional `$` or `0x` for hexadecimal. Negative integers must fit the signed field. Positive integers may use its entire unsigned range. `dd (float)` and `dq (double)` accept finite values.
- Exports must refer to a byte inside their allocation. Cleanup must unregister exports before releasing their allocation. The model rejects lifecycle warnings, image checks, symbolic initializers and data writes in the disable phase. Native, opaque and unresolved records do not receive a model.
- In Rust, inspect `MixedRecord.local_model` from `Table::check_mixed()`. For `compat::plan::LocalModel::Ready(layout)`, call `layout.activate()` to create a `LocalMemory` instance. `read(name, offset, count)` and `write(name, offset, bytes)` use case-insensitive exported names and byte offsets. The allocation boundary limits access. A failed operation returns `None` without modifying data. `release()` drops all buffers and invalidates every export in that activation. See the [local memory example](examples/local_memory.rs) and [tests](tests/lua_local_memory.rs).

#### Reading local data from Lua

Run `cheat-star --run-lua tests/fixtures/local-data.xml 41 --local-data 41@0` from the source archive. The [fixture](tests/fixtures/local-data.xml) prints 1 and 2. In Rust, use `Table::run_lua_with_local_data(session, selectors)`. Only trusted scripts should run. Blocks share globals, including values they choose to copy.

- Repeat `--local-data ID@ENTRY` for up to 32 distinct selectors already named as the root or with `--allow-record`. The session limit is 8 MiB. Image reads and simulated writes are mutually exclusive with this mode.
- Each activation starts with the complete initialized layout. Blocks see exports only between their registration and removal. Dispatched callbacks read in the installer’s context. Closing a cycle invalidates its access even when the same record immediately restarts.
- `readByte`, `readShortInteger`, `readSmallInteger`, `readInteger`, `readQword`, `readFloat`, `readDouble` and `readBytes` accept an exported name with an optional unsigned byte offset. `Item+10` and `Item+#16` refer to the same position. `readBytes` accepts 1–4096 bytes and raises an error for an invalid count.
- An unknown or expired name, a numeric address or a range outside the allocation returns `nil`. No pointer, string, write or image API is added. Local exports have no numeric address. See the [synthetic tests](tests/lua_local_data.rs).

### Offline Lua 5.3 engine

A multi-tab `LuaScript` contains a sequence of `LuaScriptEntry` elements. Each nonempty tab compiles as a separate chunk. The explicit offline runner compiles all tabs and selected records before evaluating any of them. Tabs run in document order, share globals and keep locals separate. Diagnostic lines refer to the full preview with a newline between tabs. The library exposes tab names and byte ranges through `Table::lua_tabs()`.

`Entry::options()` exposes child activation, display and recursive value flags, including the legacy `moBindActivation` spelling. For `moActivateChildrenAsWell`, explicitly allow every direct child using `--allow-record ID@ENTRY`. A veto rolls back newly activated children in reverse order. The parent becomes active before the first child. `moDeactivateChildrenAsWell` stops admitted children in document order before the parent. A child veto also unwinds the parent script. `moBindActivation` sets both flags. The original XML order determines child slots. `moHideChildren` initially folds the editor group. Runtime `Collapsed` follows activation unless `moAlwaysHideChildren` is set. Manual editor expansion never starts scripts. With explicit simulation, `moRecursiveSetValue` skips scripts and incompatible conversions. It checks all remaining targets before applying changes, including registered custom types. Missing or overlapping byte spans reject the batch. Manual folding flags allow changing `Collapsed` unless the group is always hidden. See [records.xml](tests/fixtures/records.xml).

Lua is built into the executable. Opening, comparing and inspecting tables never runs a script.

- `cheat-star --check-lua TABLE.CT` compiles the table script and each nonempty `{$lua}` block separately without execution. JSON includes mixed record counts and compiler diagnostics. The entry index starts at zero. Lines start at one within the decoded LuaScript or AssemblerScript element. Exit status 1 indicates an error. Successful compilation checks syntax only.
- `cheat-star --run-lua TABLE.CT` runs only the table initializer. Append a unique decimal ID or an `ID@ENTRY` selector to run the initializer if present and then the selected Lua record’s shared, enable and disable sections in order. Blocks share globals within one run. Each block has its own locals. Embedded blocks receive `memrec` and `syntaxcheck = false`. The image adapter supports expression definitions, byte assertions, unique pattern aliases and explicit simulated byte rows. The engine checks the entire record before the initializer runs. Generated assembly remains unsupported. JSON contains the chunk count, captured print output and remaining temporary symbols.
- Read metadata through `getAddressList()`, zero-based `AddressList[i]`, `getMemoryRecordByID` or `getMemoryRecordByDescription`. Ambiguous lookups return nil. Use `getAddress`, `getAddressSafe`, `registerSymbol` and `unregisterSymbol` for offline address expressions. Each invocation starts fresh. The adapter has no process access, freezing or CE windows. Image edits require explicit simulation. An explicit image enables offline reads and pointer lookups.
- **Run only trusted code.** Lua accepts text and exposes selected libraries. Limits include 64 MiB for Lua allocations, a two-million instruction budget, a five-second CLI timeout (set `CHEAT_STAR_LUA_TIMEOUT` to 1–3600 seconds to override it) and up to 256 printed lines or 32 KiB. These limits do not provide secure isolation for hostile scripts.

#### Checking global Lua calls

Run `cheat-star --audit-lua TABLE.CT` or call `Table::audit_lua()` for a JSON-compatible static report. It includes the syntax check and counts direct calls to globals in valid chunks, including nested functions. For each name, `examples` gives up to five locations using the same decoded fields as `--check-lua`. The catalog comes from the bundled offline adapter.

| Availability | Meaning |
| --- | --- |
| `offline` | Function present in a plain session |
| `virtual` | Session-local component, clipboard or dialog model |
| `memory` | Requires an explicit image |
| `simulation` | Requires the image and simulated writes |
| `table_assigned` | The table assigns this global somewhere. Its type and availability at the call are unknown. |
| `unresolved` | No matching function or direct global assignment was found |

Use `cheat-star --audit-lua *.ct` with multiple inputs to rank unresolved names by call count and affected files. Each argument counts separately, including variants of the same table. The `first_table` field indexes `tables` from zero. Run the single-file command for detailed locations. Compiler errors return status 1 with results from valid chunks. Unresolved names alone allow status 0.

The audit reads instructions generated in memory by the bundled Lua 5.3 text compiler. It never runs table scripts. It counts call sites, including unreachable branches. The inventory follows simple register copies and direct `pcall` and `xpcall` targets. It cannot resolve arbitrary control flow, methods or computed dispatch. A match describes the function name only. The audit cannot verify argument support, activation order, data availability or AA compatibility.

CE functions accept either case for the first letter, such as `ReadInteger` and `readInteger`. Standard Lua names remain case-sensitive. `rawget` reads raw Lua fields without invoking property getters. The offline session has no attached process, so `getOpenedProcessID()` returns zero. `showMessage(text)` logs the last argument with a `[showMessage]` prefix under the same output limits as `print`.

The separate lexical index `record_references` groups literal decimal arguments to `getMemoryRecordByID` in valid chunks, including method calls. Each ID lists up to five source locations, all matching zero-based entry indexes and the subset containing scripts. Empty or multiple matches need review. The reader does not follow variables or prove that a lookup activates the record. `reference_index_partial` indicates compilation errors, a truncated lexical index or skipped arguments in the shared Lua reference reader. Batch results list the number of literal ID lookups and missing or ambiguous IDs per file.

#### Virtual components and dialog replay

`virtual_calls` counts direct calls to virtual APIs. Batch reports also list their frequencies in `virtual_globals`. The counters describe static coverage. Running a trusted script with this adapter can exercise control logic without a graphical session.

- `getMainForm()` and `MainForm` refer to the same virtual form. It has a small set of built-in controls and a menu. `createForm(false)` starts hidden. Constructors include `createPanel`, `createButton`, `createLabel`, `createMemo`, `createEdit`, `createProgressBar` and `createMenuItem`. Controls expose owner and parent relationships, properties, zero-based child access and synchronous callbacks. Most styling properties are stored only. Offline runs do not draw anything. With a live process, the desktop app shows these forms as real windows, see [Windows of a table](#live-lua-53-execution).
- `show()`, `hide()`, `close()`, `doClick()` and text assignments can trigger `OnShow`, `OnHide`, `OnClose`, `OnClick` and `OnChange`. Callbacks receive the component in the assigning record’s context. Destroying a component also destroys its owned components and timers. A run allows 512 new components, 32 levels of ownership and 4,096 component events. `virtual_ui` reports creations, events, dialogs and clipboard writes when the adapter is used.
- `writeToClipboard(text)` and `readFromClipboard()` share up to 1 MiB of session-local text. The initial text is empty unless supplied. Desktop clipboard contents are never accessed.
- Without a response file, `inputQuery` returns nil, `showSelectionList` returns `-1, ''`, and the open and save dialogs return false from `execute()`. An unanswered `messageDialog` returns `mrNo` if No is offered without Cancel, otherwise `mrCancel`. It never grants approval by default.

Use `--responses INPUT.json` with `--run-lua` to replay dialogs in call order. The following example provides initial clipboard text and answers six calls.

```json
{
  "clipboard": "sample",
  "dialogs": [
    {"input": "42"},
    {"message": "no"},
    {"selection": 0},
    {"open": "input.txt"},
    {"save": "output.txt"},
    "cancel"
  ]
}
```

The optional file is limited to 1 MiB and 256 replies. A selection is a zero-based StringList index. Message choices must be offered by the script and can be `yes`, `no`, `ok`, `cancel`, `abort`, `retry`, `ignore`, `all`, `notoall` or `yestoall`. The standalone string `"cancel"` declines any dialog. Open and save replies only set the virtual dialog’s `FileName`. They never read or write files. With an explicit file, missing, mismatched and unused replies fail the run. The Rust equivalents are `Responses::parse` and `Table::run_lua_session`.

#### Virtual keyboard and Lua hotkeys

For a trusted table that registers `createHotkey(function() print(getTickCount()) end, VK_F5)`, save this as `keys.json` and run `cheat-star --run-lua TABLE.CT --responses keys.json --advance-ms 20`. The callback prints `5`.

```json
{"keys":[{"at_ms":5,"key":116,"down":true},{"at_ms":20,"key":116,"down":false}]}
```

- The optional `keys` array uses decimal VK codes 1–255 and nondecreasing times in milliseconds after initialization and root activation. An event at zero works without advancing the clock. Events beyond the requested window fail before scripts run. At equal times the engine delivers keys in file order, then timers in creation order. Neither replay nor Lua reads or sends system input.
- `createHotkey(fn, key, ...)` and `createHotkey(fn, {keys...})` accept a function or global function name and one to five distinct codes. Common VK constants include letters, digits, F1–F24, modifiers, arrows and numpad digits. Codes match exactly. Pressing the last required key calls the handler with its hotkey object in the creating record’s context. Holding or repeating a key does not retrigger it. Releasing and pressing again can trigger it after the default 100 ms delay. Change the minimum with `setGlobalDelayBetweenHotkeyActivation(ms)` or set the object’s `DelayBetweenActivate` to a positive override.
- Use `getKeys()`, `setKeys(...)`, `OnHotkey` and `destroy()` to manage bindings. Deactivation destroys bindings created by that record. `keyDown(vk)`, `keyUp(vk)` and `isKeyPressed(vk)` use private session state. Edges emitted inside a hotkey callback wait until all handlers for the current edge have run. The optional JSON field `keyboard` counts creations, state transitions, callbacks and triggers suppressed by the delay. A run accepts 256 registrations, 4,096 submitted key events including repeats and 4,096 hotkey callbacks, subject to VM limits.
- A record exposes `HotkeyCount`, zero-based `Hotkey[i]`, `getHotkey(i)` and `getHotkeyByID(id)`. Each binding exposes its owner, ID, action code, value, description and a one-based copy of `Keys`. The default is metadata access only.

#### Checking XML hotkeys and duplicate IDs

Run `cheat-star --check-hotkeys TABLE.CT` to compile the initializer and check each hotkey owner separately, without running Lua. The JSON lists the count of bindings and owners with their selectors, descriptions, requirements and errors. A successful command means the report was generated. Check `initializer_error`, `prepared` and per-owner `error` for the outcome. A prepared owner may still need an image, simulated writes or runtime dependencies. The check never tests actual addresses.

For an AA rejection, the owner’s `aa_blocker` identifies the first rejected operation in source order. It includes `selector`, `phase`, one-based `line` in the decoded AssemblerScript, `operation`, reason `code` and the number of nonempty `lua_blocks`. The top-level `aa_blockers` counts affected bindings by operation. Owners with syntax, ID or input errors may have an error without an AA finding. A supported static layout in `--check-aa` does not imply execution support.

For the root argument, `--allow-record` and `--allow-hotkey`, supply a unique decimal ID or the full selector. For example, `41@2` requires ID 41 at zero-based entry 2, counting groups and nested children in document order. Both coordinates must match. A bare ambiguous ID fails. Selectors stay attached to their original entry during a session. Regenerate them after editing the file, especially when two entries with the same ID have traded positions. This leaves the XML and ambiguous Lua lookups unchanged.

`Table::run_lua_selected` accepts `lua::Session<'_, lua::RecordSelector>`. Use `"41@2".parse()` to construct a selector. When any selector includes an entry, the dependency log includes `record_entry` and, where available, `caller_entry` in original document order.

#### Enabling XML hotkey actions

`cheat-star --run-lua TABLE.CT --allow-hotkey 41 --responses keys.json --advance-ms 20` enables the stored combinations of **record 41**. A virtual F5 from the example above triggers any matching enabled binding on that record. The table initializer still runs. Use only trusted scripts.

- Select up to 32 distinct owners and 256 bindings. No root is required. The root cannot also be a hotkey target. Add `--allow-record ID` to separately allow explicit script changes through `record.Active`. The Rust equivalent is `Table::run_lua_with_options` with `lua::Session`. An input JSON file cannot grant permissions.
- `Activate`, `Deactivate` and `Toggle Activation` use the Lua record lifecycle, including activation vetoes and reverse cleanup. An enabled binding has `Active`, `OnHotkey`, `OnPostHotkey` and `doHotkey()`. The post callback runs only after a successful action. Direct calls respect `Active` and skip the key delay. Deactivation drops handlers installed by that script. Deletion retires bindings. Duplicated records carry metadata only.
- XML bindings run in original table order before generic Lua hotkeys. They share the global delay. `keyboard.record_actions` counts attempted XML actions, including vetoes, with a limit of 4,096. Successful script transitions appear in `dependencies`.
- `Set Value`, `Increase Value` and `Decrease Value` require `--memory IMAGE.json --simulate-writes`. They update standard integer or floating-point fields in the private image. Integer fields displayed as hex accept hexadecimal operands. Invalid ranges fail without wrapping. Fixed point, text, hexadecimal floats and freeze modes are unsupported. Invalid combinations, unsupported actions and unqualified ambiguous record IDs fail before initialization.

#### Resolving addresses and names

`errorOnLookupFailure(false)` makes `getAddress` return 0 for an unresolved string expression. The function returns the previous boolean, initially true in each run. `getAddressSafe` still returns nil on failure. Symbol registration and simulated writes always resolve addresses strictly. Requests to access the local process remain unavailable.

`getNameFromAddress(address, modules, symbols)` accepts a numeric address or expression. Both optional flags default to true. Exact names are preferred in this order.

1. Lua registrations, preserving the most recent spelling for each key.
2. Active AA definitions, with lowercase names.
3. Unique table symbols, retaining their original spelling.

Within each group, the first ASCII-folded name in lexical order wins. The reverse index is refreshed after registration changes, AA scope changes and simulated writes, including changes to pointers. A run can index up to 131,072 candidate names across rebuilds. If no exact name applies, the function uses a module and hexadecimal offset when possible. Quotes disambiguate module names that would parse as symbols, expressions or hexadecimal numbers. The final fallback is uppercase hexadecimal padded to at least eight digits. Section names are unsupported.

For example, with `examples/tour.json` and no other bindings, `getNameFromAddress(0x1100)` returns `demo+100` and `getAddress('demo+100')` returns 4352.

#### Lua custom types

`registerCustomTypeLua(name, size, decode, encode, isFloat)` installs a numeric converter in the current run. Callbacks can be functions or global function names. The decoder receives one argument per byte followed by the address. The encoder receives the number and address and must return exactly `size` individual bytes. Non-finite results, fractional values in integer mode, invalid bytes and recursive conversions fail. Names are ASCII case insensitive. Registering the same name replaces the callbacks on the same object. The limits are 256 types, 1–16 bytes each and 16 nested conversions.

`getCustomType(name)` returns a Lua registration or nil. The object offers `byteTableToValue(bytes, address)` and `valueToByteTable(value, address)` with a default address of zero. For example, this converter represents tenths as one unsigned byte.

```lua
local tenths = registerCustomTypeLua("Tenths", 1,
  function(b) return b / 10 end,
  function(v) return math.floor(v * 10 + 0.5) end, true)
assert(tenths.byteTableToValue({25}) == 2.5)
assert(tenths.valueToByteTable(2.5)[1] == 25)
```

With an image, `Value` and `NumericalValue` use the matching converter on a custom record. Each callback runs with the declaring record’s context and expression aliases. Built-in fixed-point layouts remain available when no Lua converter matches. Only `--simulate-writes` allows edits of the private snapshot.

`registerCustomTypeAutoAssembler(script)` parses `TypeName`, `ByteSize`, optional `UsesFloat`, and validates `ConvertRoutine` / `ConvertBackRoutine` statically with `iced-x86` without executing native code in the host process. Common safe patterns (identity, byte-swap, and fixed-point integer/float scaling such as `x1000` / `x100000`) are emulated directly and registered for `getCustomType(name)` and `Custom` records; unrecognized valid assembly routines register metadata and return a clear error if invoked.

#### Cheat Engine Lua API parity (Step 9)

- **Byte tables & bitwise helpers (always available offline):** `byteTableToWord`, `byteTableToDword`, `byteTableToQword`, `byteTableToFloat`, `byteTableToDouble`, `byteTableToString`, `byteTableToWideString`, and the inverse `*ToByteTable` functions follow CE’s 1-based byte-table, optional signed flag, optional start offset, and UTF-16LE semantics. Global `bAnd`, `bOr`, `bXor`, `bShl`, `bShr`, and `bNot` operate on 64-bit Lua integers without requiring extended stdlib.
- **Process metadata, safe stdlib & virtual UI:** `process` (attached live process name or `nil` offline), `getCEVersion()` (`7.5`), `getProcesslist()`, `getProcessIDFromProcessName(name)`, safe PID-scoped `openProcess(pidOrName)` / `OpenProcess` (matches only the already-authorized live target, never attaches to arbitrary PIDs), persistent `getAutoAttachList()` with legacy `strings_*` wrappers, virtual `getMemoryViewForm()` (`DisassemblerView`, `HexadecimalView`, `show`/`hide`), safe `collectgarbage` (rejects `"stop"` / `"setpause"` / `"setstepmul"`), and text-only sandboxed `load(chunk[, name[, mode[, env]]])` (rejects binary `\x1bLua` chunks and `mode` other than `"t"`, caps chunk size at 256 KiB, defaults `_ENV` to the sandbox).
- **Guarded patching, CAS, memory protection, pause/unpause & multi-slot hardware watchpoints:** `getPreviousOpcode(address)` estimates the preceding instruction in both live and offline images. `patchCode(address, expectedHex, replacementHex[, trampAddr, trampSize])` uses `Session::guarded_code_patch` live (`ReadWrite` + `WritePolicy::CodePatch`, `StaleBytes` on mismatch) or verifies/replaces on simulated images. `compareExchangeInteger(address, expected, desired)` uses `Session::write_bytes_if_unchanged` (`PrivateData` sufficient). `fullAccess(address, size)` page-aligns and applies `RemoteProt::ReadWriteExec` (`CodePatch`). `pause()` / `unpause()` send `SIGSTOP` / `SIGCONT` (`ReadWrite`, safe `rustix::process::kill_process`) and unconditionally auto-resume on teardown, error, or timeout. `debug_setBreakpoint`, `debug_getBreakpointList`, `debug_removeBreakpoint`, and `debug_getBreakpointHits` (with `bptExecute`/`bptAccess`/`bptWrite` and `bpmDebugRegister`) wrap live multi-slot `Session::watch_access_multi` (up to 4 simultaneous `DR0–DR3` hardware watchpoints in `cheat-star-ptrace`, with per-slot hit reporting and unconditional detach on teardown, error, or timeout). All mutating live operations reject read-only sessions with `read_only`. On the 17-table corpus audit, Step 9 reduces unresolved direct Lua calls from 50 → 18 (14/17 tables at 0 unresolved).

#### Session-local MemoryStream

`createMemoryStream()` returns an empty buffer with zero-based `Position`, mutable `Size` and read-only `Memory`. Shrinking clips the cursor and growing fills new bytes with zero. The stream supports `clear`, `destroy`, byte tables via `read` and `write`, little-endian Byte, Word, Dword, Qword, Float and Double methods, fixed-length strings and length-prefixed AnsiString methods. `copyFrom(source, count)` advances both cursors. A count of zero selects the whole source. Out-of-bounds reads fail without advancing. File operations are unavailable.

A stream token plus an offset is valid only for a live buffer in this session. `readBytesLocal`, `readByteLocal`, `readSmallIntegerLocal`, `readIntegerLocal`, `readQwordLocal`, `readPointerLocal`, `readFloatLocal` and `readDoubleLocal` use these virtual offsets. Pointers use eight bytes. No host pointers are exposed.

`copyMemory(source, count, destination, mode)` requires an image and explicit destination. It leaves stream cursors untouched and returns the destination on success or nil for an unavailable span. Modes 0 (default), 1, 2 and 3 mean image to image, image to stream, stream to image and stream to stream respectively. Image destinations require simulated writes and share their existing limits. Overlapping copies read the original bytes first.

Per session, the engine allows 256 stream creations and 8 MiB of live stream contents. Each stream holds up to 2 MiB. Transfers are limited to 1 MiB per operation and 4,096 bytes per Lua byte table. The session budgets are 64 MiB for stream reads, writes and growth combined and 64 MiB for image copy reads.

#### MemoryRecord state and dependencies

Run `cheat-star --run-lua TABLE.CT 42 --allow-record 7 --allow-record 8` to exercise record 42 and let trusted scripts activate 7 and 8. The same command accepts `--memory IMAGE.json`. Omitting the extra IDs keeps execution limited to the initializer and the selected record. The Rust API is `Table::run_lua_with_dependencies(Some(42), image, &[7, 8])`.

- When a dependency changes state, the run includes a `dependencies` list in commit order. Each item reports `caller_id`, `record_id`, the new `active` state and whether it occurred during automatic `cleanup`. The caller is null outside a record. Root changes, vetoes and repeated assignments of the current state are excluded. Cycle errors use the original `ID@ENTRY` slots when the session uses qualified selectors. Plain ID sessions keep the compact ID path.
- The engine validates all specified IDs and compiles every section before running the initializer. Allowed records run only when requested, including requests from the initializer. Every script must meet the same Lua and AA restrictions. No other script is automatically activated through a reference, a parent or a group.
- Scripts read `record.Active` or `record.getActive()`. Assigning a boolean to `Active` or calling `setActive(boolean)` changes an allowed dependency. Repeating the current state does nothing. The engine manages the root record. Data values are read-only by default. Pointer records return the address expression and a one-based copy of the offsets from `getAddress()`.
- Assign functions to `OnActivate` or `OnDeactivate` with arguments `(record, before, currentState)`. The before callback must return true to permit the change. A veto leaves the prior state unchanged. A veto on the root or final cleanup ends the run with an error. Global `onMemRecPreExecute(record, wanted)` and `onMemRecPostExecute(record, wanted, succeeded)` callbacks surround the attempted action.
- Assign a function to `OnGetDisplayValue` to choose the text shown in the **Value** column. It receives `(record, usualText)` and returns `true, text`, or `false` to keep the usual text. The desktop asks again every half second. Turning off the entry that assigned the function removes it.
- Shared and enable blocks run on activation. Disable blocks run on deactivation. The state changes after successful execution. Nested scripts share Lua globals and registered symbols. The engine restores the caller’s `memrec`, `syntaxcheck` and AA aliases after each nested call. On success the root is disabled and any remaining dependencies are disabled in reverse activation order. On failure the entire VM is discarded.
- One run accepts up to 32 explicit dependencies, 4,096 embedded blocks and assertions combined, 16 nested transitions and 256 total transitions. Cyclic requests are rejected. Time, memory and output limits apply to the whole run. JSON `chunks` counts script blocks actually executed.

#### Reading nested Lua errors

Read the message from the outer event to the failing callback. For example, `Timer #1 at 7 ms` → `OnTimer (Record #41@0 Enable block at line 3)` → `Hotkey #1 at 7 ms` → `OnHotkey (Record #41@1 Enable block at line 3)` means that the timer handler installed by the first entry triggered the hotkey installed by the second. Both entries have ID 41. The index refers to the original table order. Times are virtual dispatch times, even when a handler calls `sleep`.

`Cleanup` marks automatic release of a dependency. A failed block keeps its original error when the post-execution notification also fails. The secondary error follows `Also failed`. A script can catch ordinary component errors, but catching a failed transition or timer or hotkey dispatch cannot turn the run into a success. The [diagnostic tests](tests/lua_diagnostics.rs) repeat failed and successful sessions on the same table.

The [integrated lifecycle test](tests/lua_matrix.rs) moves a record before reactivation, then verifies that event ownership and cycle paths still refer to the original entries. For a manual run, use `cheat-star --run-lua tests/fixtures/lifecycle.xml 41@0 --allow-record 41@1 --allow-record 41@2 --advance-ms 5` from the source directory. At 5 ms all three records finish inactive. Using 4 ms deliberately tests early cleanup failure. Using 6 ms triggers a dependency cycle.

#### Activation and callback lifetimes

Each activation attempt has its own lifetime. Its handlers stay available during the disable block and the post-execution callbacks. A successful stop releases them. A vetoed start releases the attempt’s registrations without logging a state transition. A vetoed stop keeps the current activation alive.

- The record that creates a timer or generic hotkey owns the object. The activation that assigns its callback owns that callback. For example, a timer created in the initializer survives a dependency stopping, but an `OnTimer` function installed by the dependency is removed and its pending deadline cancelled.
- Record events, virtual component events, XML hotkey callbacks and Lua custom type registrations expire with their assigning activation. The two global event hooks `onMemRecPreExecute` and `onMemRecPostExecute` are managed properties. Access them by name, as raw table enumeration does not expose them. A later assignment replaces the previous handler. Stopping the previous owner cannot remove a newer assignment. There is no stack of old handlers to restore.
- If a callback disables and reactivates its own record, the rest of that old callback cannot register new handlers or timers for the new activation. Virtual controls, ordinary Lua globals and simulated image edits remain session state. Release does not roll back script side effects or erase references copied into user variables.
- [Cycle regression tests](tests/lua_cycles.rs) check event order, vetoes, alias restoration, replaced handlers, early destruction and automatic cleanup. The package checks replay two activations of a fictional dependency and compare the emitted events and counts.

#### Dynamic AddressList in offline Lua

```lua
local list = getAddressList()
local group = list.createMemoryRecord()
group.Description = 'Stats'
group.IsGroupHeader = true
local energy = list.createMemoryRecord()
energy.Description = 'Energy sample'
energy.Address = '"demo"+100'
energy.appendToEntry(group)
local copy = group.duplicate()
group.destroy()
print(copy.Child[0].Value)
copy.delete()
```

This example uses the fictional memory image. Temporary list edits also work without an image. They expire with the Lua run and never edit the CT or desktop list.

- `createMemoryRecord()` adds a root Dword named `Plugin Address` at address `0`. New records receive distinct IDs that are never reused in a run. Lookup by ID or description returns nil for a missing or ambiguous match. Renaming or deleting a duplicate can restore a unique match.
- Set `IsGroupHeader` or `IsAddressGroupHeader` to make a group. Assign `Parent` or call `appendToEntry(parent)` to move a subtree to the end of another record’s children. Set `Parent = nil` to move it to the root. Cycles are rejected. Relative addresses follow the current parent chain.
- `Index`, `AddressList[i]` and `AddressList.MemoryRecord[i]` use zero-based tree order, with parents before their descendants. `record[i]`, `record.Child[i]` and `getChild(i)` index direct children. Existing references, callbacks and script permissions remain tied to the same records as indexes change.
- Cheat Star adds `record.duplicate()` and `list.duplicateMemoryRecord(record)`. A copy becomes the last sibling and includes children by default. Pass false as the last argument to copy just the record. The copy has independent metadata, offsets, active type settings and local drop-down data. It starts inactive without callbacks or a previous value. Copies pointing at the same bytes share the image.
- `delete()` and `destroy()` remove a record and its descendants. Cheat Star also accepts `list.deleteMemoryRecord(record)`. Removed record handles become invalid. Script records cannot be deleted or duplicated, including inside the affected subtree. Creating a record never grants permission to run a script.
- Legacy calls include `addresslist_createMemoryRecord(list)`, `memoryrecord_appendToEntry(record, parent)` and `memoryrecord_delete(record)`. Limits are 1,024 new records including copies per run and 128 parent levels, subject to the VM resource limits.

#### Temporary MemoryRecord addresses and formats

The following example uses the fictional table and memory image. The CT stores the last offset first. This example follows the pointer at `demo+128`, adds 8, follows the next pointer and adds 32.

```lua
local speed = getMemoryRecordByID(12)
speed:setAddress('"demo"+128', {32, 8})
speed.OffsetText[0] = '#32'
speed.ShowAsHex = true
assert(speed.CurrentAddress == 0x3020)
assert(speed.Value == '3FC00000' and speed.NumericalValue == 1.5)
```

- Assigning `Address` on a data record or group clears its offsets. Strings keep their expression and nonnegative integers become hexadecimal strings. The read-only `AddressString` mirrors the expression. Use `setAddress(expression, offsets)` to replace both at once with a dense one-based list of integers. Invalid argument types, lengths or indexes leave the old chain intact. Expressions resolve on demand, so a script can save a temporary `'0'` or refer to a symbol before registering it.
- `OffsetCount` and `setOffsetCount(n)` preserve the existing prefix and fill new slots with zeros. `Offset[i]`, `OffsetText[i]`, `getOffset(i)` and `setOffset(i, value)` use zero-based indexes. Numeric reads evaluate expressions using the current symbols and AA definitions. Unresolved offsets return nil and prevent address resolution. Save `OffsetText` to preserve expressions. The legacy `memoryrecord_setAddress(record, address, ...)` accepts separate integer offsets. `memoryrecord_getAddress(record)` returns the resolved address and, for pointers, a list containing the resolved base followed by the offsets.
- Each run has private address changes. They affect relative children and subsequent reads in timers and dependencies. Value reads and pointer lookups require an image. Neither the XML nor the image is modified. Address strings are limited to 1,024 bytes and offset strings to 64 bytes. A record can set up to 32 offsets within the overall 64-step resolution limit.
- `ShowAsSigned` changes the interpretation of 1, 2, 4 and 8 byte integers. `ShowAsHex` displays the raw bits of integers, Float and Double with leading zeros. Existing XML hex flags also apply to watch display. `NumericalValue` keeps the underlying number, with all 64 bits represented as a signed Lua integer for Qwords. A display change may trigger `OnValueChanged` on the next read. Scalar record properties remain read-only.

#### MemoryRecord types and strings

Set `Type` or call `setType` with `vtByte`, `vtWord`, `vtDword`, `vtQword`, `vtSingle`, `vtDouble`, `vtString`, `vtByteArray`, `vtBinary` or `vtCustom`. The string properties `VarType` and `VariableType` accept CT names such as `4 Bytes` and `Float`. Reads use the new width at the current address. Type changes do not clear pointer offsets. Groups and scripts cannot be converted. Converting a data record to an assembler script is unsupported.

- `vtPointer` selects a hexadecimal Dword or Qword according to the supplied image. Without an image the assignment fails. Set `CustomTypeName` on a `vtCustom` record to use a registered Lua converter or a built-in fixed-point layout. Unknown names can be stored but value reads fail.
- `String.Size` counts UTF-8 bytes or UTF-16LE code units. A new string starts at one byte. String settings survive temporary type changes. The maximum span is 4,096 bytes. Reads require the full span in the image and stop at the first null character. `String.Unicode` selects UTF-16LE. `String.Codepage` (also `CodePage`) and `Unicode` are mutually exclusive. The type aliases `vtUnicodeString` and `vtCodePageString` select the respective mode and report `vtString`. System code page decoding is unavailable offline and raises a read error.
- The legacy `memoryrecord_setType` and `memoryrecord_string_getSize`, `memoryrecord_string_setSize`, `memoryrecord_string_getUnicode` and `memoryrecord_string_setUnicode` functions use the same properties.

#### Byte arrays and bit fields in offline Lua

- `vtByteArray` uses CT type `Array of byte` with `ByteLength`. Set `record.Aob.Size` to 1–4,096 bytes. `Value` returns space-separated decimal bytes or uppercase two-digit hexadecimal pairs when `ShowAsHex` is true. `NumericalValue` is available for a single byte. It returns nil for longer arrays.
- `vtBinary` reads `BitStart`, `BitLength` and `ShowAsBinary`. `Binary.Startbit` ranges from 0 to 7, starting with the least significant bit. `Binary.Size` ranges from 1 to 64 bits. Values can span up to nine little-endian bytes. `Value` returns unsigned decimal or binary digits. `NumericalValue` preserves the bits in a signed Lua integer. The legacy `memoryrecord_aob_*` and `memoryrecord_binary_*` size and start-bit functions use the same settings.
- Both layouts can follow pointers. Each starts at size one when first selected in Lua. Existing XML sizes and Lua changes survive switching away and back. These layouts apply to offline scripts only.

#### Offline Lua searches

`createStringList()` returns an independent, zero-based list with the same string, text, data and editing methods as a record's drop-down list. Call `destroy()` on owned lists when finished. The scan functions require an explicit `--memory` image. They run synchronously in memory.

```lua
local hits = AOBScan('4E 00 ?? 00 76 00 61 00', '+W-C', fsmAligned, '2')
if hits then
  print(hits.Count, hits[0])
  hits.destroy()
end

local scan = createMemScan()
local found = createFoundList(scan)
scan.firstScan(soValueBetween, vtDword, rtRounded, '90', '110',
  0x1000, 0x1500, '+W-C', fsmAligned, '4', false, false, false, false)
scan.waitTillDone()
found.initialize()
for i = 0, found.Count - 1 do
  print(found.Address[i], found.Value[i])
end
found.destroy()
scan.destroy()
```

- `AOBScan` returns nil for no matches or a StringList of ascending uppercase hexadecimal addresses padded to at least eight digits. Overlapping matches count. Patterns accept compact or spaced hex pairs, `?` and `*` for wildcards, including half bytes such as `A?`. The numeric argument form accepts individual byte values and treats non-byte arguments as wildcards. `AOBScanModule(module, pattern, protection)` restricts the scan to a module's span. `AOBScanUnique(pattern, protection, alignmentType, alignmentParam)` and `AOBScanModuleUnique(module, pattern, protection)` stop after the second match and return the single matching address integer when exactly one match is found, or `nil` otherwise (camelCase aliases `aobScan`, `aobScanModule`, `aobScanUnique`, and `aobScanModuleUnique` are also registered).
- An optional segment field such as `"protection": "WX"` labels writable, executable and copy-on-write bytes with `W`, `X` and `C`. Omission sets no flags. The scanner uses these labels for filtering and the Lua region query reports them as protection flags. A filter such as `+W-C` requires W and excludes C. An empty string or `*X*W*C` accepts all segments. Every byte of a match must be in the requested range and in eligible contiguous segments. The start is inclusive and the stop exclusive. Use 0 and -1 for the entire image.
- `fsmNotAligned` checks every address. `fsmAligned` takes a hexadecimal divisor, and `fsmLastDigits` takes a hexadecimal suffix including leading zeroes. Both apply to absolute addresses.
- `firstScan` accepts the positional CE arguments. Unsigned Byte, Word, Dword and Qword support unknown, exact, inclusive interval, greater and smaller comparisons. Set the hexadecimal input flag for base 16. Use strings for large unsigned integers. Exact scans also support `vtByteArray` patterns and `vtString` with UTF-8 or UTF-16LE. Case-insensitive searches fold ASCII letters only.
- `nextScan` filters previous hits at the same width. For example, `scan.nextScan(soChanged, rtRounded)` compares against the previous successful scan. Unchanged, increased and decreased comparisons are available for integers, floating-point values and binary fields. Integers and floats also support `soIncreasedValueBy` and `soDecreasedValueBy` with a numeric delta. Integer comparisons do not wrap on overflow. `FoundList.Value` reads current bytes including simulated edits. Reinitialize the list after each successful scan. `newScan()` discards results. Set `OnlyOneResult` before scanning to stop at the first match and read its numeric address from `Result`.
- Each run allows up to 256 searches, 16,384 hits per search, 4,096 bytes per pattern, 16 MiB of cumulative result data and a work limit of 67,108,864 units for candidate checks and pattern comparisons. Limit errors leave prior results intact. Grouped, percentage and saved scans are currently unsupported.

#### Floating-point and binary MemScan options

For a working example, run `cheat-star --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 1750`.

`vtSingle` and `vtDouble` interpret little-endian 32-bit and 64-bit floats. Use finite decimal inputs with a point or comma. Quoted strings preserve trailing zeroes. The first input determines the precision of both bounds for an interval search. Up to 37 fractional digits are accepted. Exponent notation selects zero fractional digits, as in the local CE scanner. Floating-point comparisons use numeric equality, so changing only the sign of zero leaves a value unchanged.

| Exact scan mode | Example for `'3'` |
| --- | --- |
| `rtRounded` | Round to the nearest integer, breaking ties towards the even integer. Both 2.5 and 3.5 are excluded. |
| `rtExtremerounded` | Search within one unit of the target. Single includes 2 and 4, Double excludes both endpoints. |
| `rtTruncated` | Include 3 and stop just before 4. The lower bound is inclusive even for negative inputs. |

For `'3.00'` one unit is 0.01. The comparison uses the selected storage precision. The delta scans follow CE's Single-precision delta and compare rounded values.

Use `vtBinary` with `soExactValue` and a string of 1–64 bits, most significant digit first. Spaces are ignored. Both `?` and `*` match either bit. Each eligible byte is checked at positions 0 through 7 from least to most significant. A field can occupy up to nine contiguous bytes. Address alignment applies to its starting byte.

```lua
local scan = createMemScan()
local found = createFoundList(scan)
scan.firstScan(soExactValue, vtBinary, rtRounded, '?????', nil,
  0x1100, 0x1104, '', fsmAligned, '4', false, false, false, false)
found.initialize()
for i = 0, found.Count - 1 do
  print(found.Address[i], found.BitStart[i], found.Value[i])
end
found.destroy()
scan.destroy()
```

- Several matches can share one byte address. Cheat Star adds `found.BitStart[i]`, `found.getBitStart(i)` and `scan.ResultBit` for the starting bit. The last property requires `OnlyOneResult`. These extensions return nil for non-binary results.
- Binary strings retain leading zeroes. Set the twelfth positional argument of `firstScan` to true to use unsigned numeric input and decimal output. The eleventh flag selects hexadecimal input in this mode. Numeric first scans use the shortest representation, with one bit for zero. For `nextScan` these flags are the sixth and fifth arguments respectively. Numeric refinements retain the field width.
- Binary refinements compare the selected field only. Neighboring bits do not affect `soChanged`. An exact pattern must keep the original width. A failed request preserves the last successful results.

#### Temporary image writes

```sh
cheat-star --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 1000 --simulate-writes
```

For record assignments use numbers for floats and fixed-point values. Hexadecimal integer input accepts one optional `$`, `0x` or `0X` prefix and preserves the raw bits. Text assignments must fit the declared byte or UTF-16 unit count and clear unused bytes with zeros.

The option requires an image. It sets `cheatStarSimulation` in Lua and enables edits on a private copy shared by the initializer, selected records and timers. All reads and pointer lookups see prior edits. The input JSON and XML stay unchanged even on error. From Rust, call `Table::run_lua_simulated(id, &image, allowed_ids, advance_ms)`. Other run methods remain read-only.

- Assign `Value` or use `setValue` or `memoryrecord_setValue` for byte arrays and bit fields. Arrays require exactly one token per byte in the selected radix. A token of `?` or `??` preserves that byte. Bit fields accept digits in the display radix or a decimal assignment to `NumericalValue`. Only the selected bits change. As with other reads, `OnValueChanged` fires on the next observed change.
- `writeString(address, text, wide)` writes bytes up to the first NUL, without adding a terminator. A true third argument converts UTF-8 input to UTF-16LE. The input before NUL and the encoded span must each occupy 1–4,096 bytes. The function returns true on success.
- `writeBytes(address, ...)` accepts separate bytes or a dense one-based list and returns the byte count. `writeByte` (also `writeShortInteger`), `writeSmallInteger`, `writeInteger`, `writeQword`, `writePointer`, `writeFloat` and `writeDouble` encode little-endian values and return true on success. An invalid edit raises a Lua error and leaves the full span untouched. Writes cannot fill gaps or extend the image.
- A run allows 4,096 operations and 1 MiB of writes in total, subject to VM limits. The JSON report counts successful operations and bytes in `writes`, including overlapping spans. The copy is discarded after the run. The demo changes five bits spanning two bytes and reports one operation.

#### Drop-down lists

Use `cheat-star --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 750` to see the third callback read a UTF-16LE name and find the label for energy 100.

- `DropDownList.Text` contains lines in `value:description` format. Only the first colon separates the fields. Blank lines are retained. The list accepts LF, CRLF or CR, and returns one line ending per item, LF by default. Change `LineBreak` to select another of those endings. Limits are 16,384 lines and 1 MiB per list with normalized LF endings.
- List indexes start at zero. Use `Count`, `String[i]`, `list[i]` or integer `Data[i]`. Methods include `add`, `addText`, `clear`, `delete`, `indexOf`, `insert`, `remove`, `getCount`, and get/set methods for text, strings and data. There is no file access.
- `DropDownCount`, `DropDownValue[i]` and `DropDownDescription[i]` expose the effective choices. `DropDownReadOnly`, `DropDownDescriptionOnly` and `DisplayAsDropDownListItem` are metadata. They do not change `Value` or restrict Lua edits to the list.
- XML `DropDownListLink` or the combination of `DropDownLinkedMemrec` and `DropDownLinked = true` selects another record by unique description. Effective choices and flags follow the link. Each record keeps its own editable `DropDownList`. Missing, ambiguous and cyclic links yield no effective choices. All changes expire with the run.

#### Virtual timers and per-run metadata

Run the fictional demo from the source directory.

```sh
cheat-star --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 250
```

- `getTickCount()` starts at zero. `--advance-ms N` advances the virtual clock after initialization and root activation, before deactivation and cleanup. The default is zero. Positive durations add `timers.elapsed_ms` and `timers.callbacks` to the JSON report. From Rust, call `Table::run_lua_for(id, image, allowed_ids, advance_ms)`.
- `createTimer(nil, enabled)` returns a periodic timer, enabled by default with a 1,000 ms interval. Set `OnTimer` to a function receiving the timer. The `Enabled`, `Interval` and `OnTimer` properties also have get and set methods. An interval of zero pauses delivery. `destroy()` cancels the timer. `createTimer(delay, fn, ...)` runs once after a positive delay, passes the supplied arguments and destroys itself.
- Deadlines include the end of the requested interval. Ties use creation order. Changing a timer restarts its interval at the current virtual time. Callbacks see the creating record and its AA definitions. Deactivating that record cancels its timers. Each run permits up to 256 timer creations and 4,096 callbacks, subject to the same VM limits as other Lua code. Only `sleep(ms)` advances virtual time inside a script or callback. It accepts 0–4,294,967,295 ms and never waits or invokes callbacks itself. Scheduled dispatch begins after activation when a positive duration or replay events are supplied. During setup, `processMessages()` runs already due timers without advancing time or consuming replay input. Nested pumps and pumps during final cleanup are ignored. Late callbacks within the window observe the current time. A sleep can carry elapsed time beyond the window without extending the deadline. Positive elapsed time adds the timer report even without dispatch. Timers accept live virtual components as owners. Real-time waits and background polling are unsupported.
- Changes to `Description`, `Color` and `NoCheckbox` exist only in the current Lua run. Name lookups update immediately and return nil on ambiguity. With a memory image, `IsReadable` reflects the last value read and starts false. After the first successful read, `OnValueChanged(record, old, new)` receives the two strings when another successful read observes a different value. A timer can request such reads. The image and XML remain unchanged.

#### Expression definitions and byte assertions in offline Lua

For a mixed record, `defines_only` in the AA report indicates that the AA part passes the definition check. Lua syntax and API availability are separate checks. The offline adapter makes preceding aliases available through `getAddress`, `getAddressSafe`, record addresses and image reads. Aliases do not modify Lua source or globals. In image mode `registersymbol` explicitly publishes a defined name to the current session. `unregistersymbol` removes that export. Lua registrations can replace a temporary binding or shadow a table symbol until removal. Active AA aliases are reserved. Shared definitions apply to both phases. Phase-local names are discarded at the next phase. The table initializer sees no record definitions.

A mixed Lua record can also include `assert(address, pattern)` when an image is supplied. Up to 256 assertions per record are checked for syntax before initialization. The runtime compares the bytes in source order using the aliases visible at each line. Assertions observe prior simulated writes. Missing bytes or mismatches abort the run. The separate `--check-aa` report always tests the original image, and its `defines_only` flag stays false for records containing assertions. Assertions and simulated byte rows share the limit of 256 steps per record.

Try `cheat-star --run-lua tests/fixtures/bytes.xml 41 --memory tests/fixtures/bytes.json --simulate-writes`. Record 41 prints 42 on enable and 40 on disable. Record 42 performs the same byte changes using only AA. A table initializer still runs when present. Use trusted tables only. `aobscan` and `aobscanmodule` bind a unique match in the original image before initialization. Modules require explicit sizes. Shared declarations apply to both phases. Enable declarations are phase-local. In Enable and Disable, a row such as `Score: db 2A 00` uses a resolved address. A separate origin can precede consecutive rows. The cursor resets across sections and Lua blocks. `db`, `dw`, `dd` and `dq` take 1, 2, 4 and 8 byte little-endian integers separated by spaces or commas, up to 4096 bytes per row. Use hexadecimal by default or `#` for decimal. Place a declared `label(Cell)` with `Cell:` before use in the same phase. See [layout.xml](tests/fixtures/layout.xml). It affects only a private image with simulation enabled. Local allocation labels remain a separate `--local-data` feature. Native instructions and generated assembly are unsupported.

For example, the following AssemblerScript checks and reads the fictional energy value 100 with `--memory examples/tour.json`.

```text
define(Stride,#16)
[ENABLE]
define(Energy,"demo"+Stride*#16)
assert(Energy,64 00 ?? 00)
{$lua}
print(readInteger("Energy"))
{$asm}
[DISABLE]
{$lua}
assert(getAddressSafe("Energy") == nil)
```

#### Live Lua 5.3 execution

Run `cheat-star --run-lua TABLE.CT [ID[@ENTRY]] --pid PID` or `cheat-star --run-lua TABLE.CT [ID[@ENTRY]] --launch -- PROGRAM [ARGS...]` (or send `{"op":"run_lua",...}` in a `--session` JSONL terminal) to evaluate trusted table Lua against a live Linux or Wine process. Sessions attach read-only by default; add `--allow-write` to explicitly enable live `write*` functions, `memrec.Value` assignments, and writable AA byte rows (`db`/`dw`/`dd`/`dq`) under `WritePolicy::PrivateData`. Live flags cannot be combined with `--memory`, `--simulate-writes`, or `--local-data`. On Linux, `--launch` enables `PR_SET_CHILD_SUBREAPER` via safe `rustix` (`0` `unsafe`) before spawning so orphaned descendants in the launched subtree (such as Wine/Proton WoW64 32-bit child processes) stay under Cheat Star's ancestry under Yama `ptrace_scope = 1`; this applies only to the launched subtree and does not bypass Yama for externally launched processes, separate user namespaces, or non-dumpable targets. Launched children are always terminated and reaped on exit, error, or timeout, and `reap_adopted` individually reaps already-exited (`Z`) adopted zombies via `waitpid(Some(pid), NOHANG)` without signaling or terminating still-running adopted processes. `CHEAT_STAR_LUA_TIMEOUT` (1..3600 seconds, default 5) bounds both `--run-lua` and JSONL `run_lua` cooperatively.

In live sessions, `getOpenedProcessID()` returns the attached PID, `enumModules()` discovers live ELF/PE modules directly from target memory, `AOBScan`/`AOBScanModule`/`AOBScanUnique`/`AOBScanModuleUnique` (plus `aobScan*` camelCase aliases) and `createMemScan` query live readable mappings, `disassemble(address)` / `getInstructionSize(address)` / `splitDisassembledString(line)` provide Cheat Engine-compatible x86/x86-64 disassembly (also available on offline `--memory` images, with `splitDisassembledString` available offline without an image), `assemble(instruction, address)` encodes x86/x86-64 instructions to a 1-indexed byte table, `autoAssembleCheck(script, enable, targetSelf)` dry-runs multi-pass Auto Assembler scripts with zero writes and zero remote allocations, `autoAssemble(script, targetSelf)` executes multi-pass Auto Assembler scripts (including embedded `{$lua}`→AA string splicing, `define()`, `aobscan`/`aobscanmodule`, `assert`, `readmem`, `reassemble`, `label`, `registersymbol`/`unregistersymbol`, `db`/`dw`/`dd`/`dq`, native x86/x86-64 instructions with rollback, and `alloc`/`globalalloc`/`dealloc` code caves on writable Linux `WritePolicy::CodePatch` sessions; write patches require `--simulate-writes` on images or a writable live session and respect `WritePolicy`, rejecting read-only sessions with `read_only`; remote `alloc`/`globalalloc`/`dealloc` return `unsupported` on offline images and reject unknown names in `dealloc(name)` while staying idempotent on `[DISABLE]` retries after `busy`), `allocateMemory(size[, baseAddress])` and `deAlloc(address[, size])` manage remote RWX mappings on writable `WritePolicy::CodePatch` sessions (live on **Linux native, Wine, and Proton, 64-bit and 32-bit** via `CS == 0x33` thread selection + Linux 6.4+ `SudGuard` + `MAP_FIXED_NOREPLACE` gap preservation, bounded by per-session allocation count and byte caps), `{$lua}` blocks in `<AssemblerScript>` records can return AA strings when a memory/live backend is active, and the safe extended Lua 5.3 helpers (`setmetatable`, `getmetatable`, `rawset`, `rawlen`, `bit32` including `lrotate`/`rrotate`, monotonic `os.clock()`, and `os.date`, `os.time` and `os.difftime`) are enabled while keeping adapter metatables protected and `os.execute`/`io`/`load`/`require` unavailable.

**`createThread` and `luacall`**

- `createThread(address)` runs script code on a new thread of the game once all patches are in place. Under Wine and Proton it is a real Windows thread, so it can call the Windows API. This works in 64-bit and 32-bit games. In a native 64-bit Linux game the thread is unknown to the C library: let its code call only functions that do not need one of the library's own threads. The game must be running: if it is paused or hangs, the script fails, after up to three seconds, and its changes are undone.
- In native Linux games (64-bit only) the thread has its own stack and storage. It can read and write memory and call game functions, but functions of the C library that need a fully prepared thread may fail.
- `dealloc` waits up to one second for a thread that starts in that cave, then reports `busy` instead of freeing code in use. `createThreadAndWait` is not supported.
- `luacall(command)` runs one line of table Lua when the script is executed. Checks only compile it. It runs last, once every `assert` has passed and the patches, caves, threads and registered symbols are in place, wherever its line is. If the command fails while a script is being enabled, the script is undone: the original bytes and symbols come back and its caves are freed. The caves stay if the script started a thread or a command had already changed the game, because something may still use them. What the commands did themselves is not undone, and neither is a script that also freed memory with `dealloc`. In `[DISABLE]`, the original code stays restored. A read-only session refuses it. As in Cheat Engine, `{...}` and `//` are comments in this line too. Put Lua code with tables or integer division in a function of the table script and call that.

**Windows of a table**

- Forms made with `createForm` open as real windows on the desktop while a live table runs. Panels, buttons, labels, edits, memos, check boxes, combo boxes, list boxes, group boxes, track bars, progress bars and splitters are drawn with their position, `Align`, colors and font size. Mouse clicks, text and closing the window reach the script's events.
- The windows close when their record or the script engine ends. An error in an event appears in the script output as `[window error]`.
- At most 32 windows are shown at a time.
- `showModal`, `Anchors`, images and drawing on a `Canvas` are not supported.

**`align`**

- `align 10 CC` in Auto Assembler fills up to the next multiple of 10 (hexadecimal) with the byte CC. Without a second number the filling is 00.

**Speedhack**

- `speedhack_setSpeed(speed)` lets the clocks of the game run faster or slower, from 0 to 1000. `speedhack_getSpeed()` returns the speed. In the app use **Speed** in the scanner, in a terminal session `{"op":"speed","speed":2,"allow_code_patch":true}`.
- It works in 64-bit and 32-bit Windows games under Wine and Proton and needs a writable session. `QueryPerformanceCounter`, `GetTickCount`, `GetTickCount64` and `timeGetTime` are changed. Games that measure time in another way, such as with the processor's `rdtsc`, do not react. Native Linux games are not supported.
- The speed remains when you disconnect. Set it to 1 first. A new session recognizes the speed that an earlier one left.
- Do not use it in online games.
- 64-bit calls and jumps to addresses more than 2 GiB away, such as Windows functions, use the same encodings as Cheat Engine.
- `[DISABLE]` never writes beyond the bytes that `[ENABLE]` replaced if that would damage the instructions that follow.

**Auto Assembler checks and recovery**

The JSONL commands `auto_assemble_check` and `auto_assemble` have no Lua runtime. Use the Lua API in a trusted table for scripts with embedded `{$lua}`. During preparation of an AA batch, embedded Lua can read values and return assembly text. Symbol changes, callback registration and nested AA execution are rejected. `write*` functions and `sleep` work when the script is really executed, as in Cheat Engine, and are rejected by checks. Such a write happens before the patches of the script and remains if the script then fails. Printed output and changes to shared Lua objects are outside the batch. Keep the original `disableInfo` returned on enable for private labels and activation-specific wildcard cleanup.

With `--memory` and `--simulate-writes`, CT records can use native instructions and an origin supplied by Lua followed by a data row. This fallback runs only in simulation. Image patches are limited to 4,096 bytes each. The Lua run allows 4,096 writes and 1 MiB in total. The engine validates the batch before applying it. If a normal write fails it tries to restore earlier patches in reverse order. A partial write or failed restore is terminal. A running process can change its own memory between operations.

`splitDisassembledString(line)` returns the extra field, opcode, bytes and uppercase address. With an image or live session it can preview values at static addresses, including RIP-relative operands, and resolve named destinations. Text and floating-point detection are heuristic. Without enough context, including when a register value is required, the original extra field is preserved. Lua `disassemble` and `getInstructionSize` report errors for invalid or truncated instructions.

#### Replaying reads with an offline memory image

Run `cheat-star --run-lua TABLE.CT [ID] --memory IMAGE.json`. The caller provides all bytes before execution. Lua cannot select files or attach to a PID. Use [tour.json](examples/tour.json) and [tour.CT](examples/tour.CT) together for a complete example.

- Set `pointer_size` to 4 or 8 bytes. The optional `modules` list maps case-insensitive filenames to hex base addresses. Add an optional hex string such as `"size": "2000"` for `getModuleSize(name)`. An unknown module or omitted size returns nil. Declared sizes do not fill holes in the image. Each item in `segments` has a hex `address` and a `bytes` string containing little-endian hex pairs. Adjacent spans join. Overlaps, null addresses and duplicate module names are errors. The file limit is 8 MiB with at most 1,024 modules and 16,384 segments. Addresses are positive and fit in an unsigned 32-bit or signed 64-bit integer.
- `enumModules()` returns fresh tables in ascending base order. Each has `Name`, `Address` and `Is64Bit` derived from the image. Optional `Size` and `PathToFile` come from `size` and `path`. A path is display text only, at most 4,096 bytes with no NUL. No files are opened. Only an omitted PID or zero is accepted.
- `inModule(address)` uses declared module intervals, including gaps in the captured bytes. With no size only the base matches. At overlaps, reverse lookup chooses the highest matching base and breaks ties in favor of the last matching declaration.
- `getMemoryRegion(address)` returns nil for a hole. Otherwise `BaseAddress` and `RegionSize` describe one original segment, even when a read can span adjacent segments. `Protect` is 0x02 for readable, 0x04 for writable and 0x08 for copy-on-write. Executable segments use 0x20, 0x40 and 0x80 respectively. C takes precedence over W. Optional segment `type` values `private`, `mapped` and `image` correspond to `Type` values 0x20000, 0x40000 and 0x1000000. Omission returns 0 for unknown.
- `readShortInteger`, `readSmallInteger` and `readInteger` read 1, 2 and 4 bytes. Pass true as the second argument for signed values. `readQword` preserves all 64 bits as a signed Lua integer. `readPointer` follows the image width. `targetIs64Bit()`, `readFloat` and `readDouble` are also available.
- `readBytes(address, count, asTable)` returns individual bytes or a one-based table. The default count is 1 and the maximum is 4,096. Scalar and byte reads return nil on gaps. `readString(address, limit, wide)` stops at a null terminator, the end of the contiguous data or the byte limit (default 50, maximum 65,536). Set wide to true for UTF-16LE.
- `CurrentAddress`, `Value`, `getValue()` and `NumericalValue` use the table’s address chain and display layout. Numeric conversion uses decimal text independently of hexadecimal display. Missing data or unsupported record layouts raise errors on value access. Use `pcall` for optional entries. Registered symbols work as address bases and numeric offsets within the current run. They never enter desktop watches or the XML.

### Lua references and dependency graph

Open **Ctrl+I → Lua** for table-level Lua and embedded Lua blocks in Auto Assembler. Each recognized call shows the script, function, line and target. Click its source for a preview or the target to open **Graph**. The report scans beyond the inspector’s 8 KiB preview limit. Line numbers are relative to the decoded script element, including the surrounding assembler lines for embedded Lua.

- The reader indexes simple literal calls to `registerSymbol`, `unregisterSymbol`, `getAddress`, `getAddressSafe` and decimal `getMemoryRecordByID`. It accepts a bare name or quoted module in a short Lua string, optionally with one pair of brackets and a hex offset. A quoted module and a bare symbol have separate nodes.
- **Graph** shows one target at a time. Search by name or `#ID`, select from the menu, or step through the filtered targets. Each side shows up to four nodes per page. Click an outer node to inspect it. Click a central symbol with a compatibility entry for its details. **View graph** returns to the graph from that entry.
- For symbols the left side lists table definitions or candidate declarations and the right side lists compiled CT entries and Lua references. Table definitions take priority. Registrations in disable sections are excluded as sources. For IDs the left side shows Lua references and the right side shows all matching entries. Ambiguous sources or IDs and missing IDs are flagged. Nothing is selected automatically to resolve a conflict.
- This is a lexical index. Calls in branches or function bodies may never execute. Comments and string contents are opaque. Dynamic arguments, escaped names, long strings and unsupported expressions are skipped. The skipped count covers recognized calls with unsupported arguments. The reader does not resolve variables or run code. A partial index can indicate incomplete input or the 32,768-call limit per table.

## Edit a value and its pointers

Select one supported data entry and press **Ctrl+E** or click **Edit type & pointer** in the inspector. The dialog also works on unsaved scan results and manually added addresses.

1. Choose one of the 15 value types. For text, specify the length in UTF-8 bytes or UTF-16LE code units. The limit is 4096 encoded bytes.
2. Enter the base expression. Use **Add offset** for each pointer read. Enter signed offsets or numeric expressions in the order the game data is read, starting at the base. Use **Up**, **Down** or **Remove** to adjust the chain.
3. Check the preview. With base `player` and steps `8`, `-20`, it shows `[[player]+8]-20`. The inspector and saved CT show offsets in the reverse order used by Cheat Engine.
4. Choose **Apply** to validate and save the draft in the current document. Invalid expressions leave the dialog open. **Cancel** or **Esc** discards the draft. **Ctrl+Z** undoes an applied edit in one step.

Editing the entry changes how its data is read. It never writes to the game. Watches stop if their read plan changes. The editor checks expressions without connecting to a process. A valid expression can still refer to an unavailable symbol or inaccessible memory.

Groups, scripts, unsupported types and addresses with protected markup have no type editor. A type conversion replaces the old type-specific flags. Changes to pointers alone preserve the imported type, including supported custom names. Cheat Star rejects edits that would discard attributes or nested markup inside the fields being replaced.

## Tables for another game version

Scripts that write to a fixed address break when an update moves the game's code. Before a script is activated, Cheat Star compares the code at its fixed addresses with the instructions that the script itself gives as the original: those in `[DISABLE]` and in `assert`. If they differ, nothing is written and a window shows what the script expects and what the game has. **Activate anyway** runs it and stops asking about that script until you disconnect. A script started by a hotkey is checked too, and the window appears once Cheat Star draws again. Scripts that find their place with `aobscan`, that change data, or that other scripts turn on are not checked.

**Look for the new addresses** in that window, or **Organize → Repair for this game version…**, searches the game for the original code of every script with a fixed address. Besides `[DISABLE]` and `assert`, it uses the code listings that Cheat Engine puts into script comments and the bytes saved in the table's code list. No script and no Lua runs during the search, and closing the window stops it. Each script gets one of these results:

- **Found**: every address was found, either because its code occurs only once or because the code around it or a neighbouring script confirms it. These scripts are selected.
- **Probably found**: several places have the same code, or it is very short, and the nearest was taken. Select these yourself and save your game before you try them.
- **Not found**: some address has no clue, or its code no longer exists. The script stays as it is.
- **Found, but the game’s code has changed there**: the script would write back code that no longer fits.

**Update selected** changes the addresses in the open table and leaves comments alone. **Ctrl+Z** reverts all of them at once, and your file only changes when you save a copy. Patterns of `aobscan` are not repaired.

Values whose pointer starts at a fixed place in a module are searched too, up to 64 KiB around the old place. Cheat Star looks for a start from which every pointer of the chain can still be followed, so **load a saved game first**: in the main menu most chains lead nowhere. The window shows the value found, which you can compare with the game. A value counts as **Found** when only one start works and the chain has at least three pointers, or when another value confirms the same start. **Leads to a value** means that the chain works, not that the value is the right one. If the game also changed its offsets, use the pointer scan. Values at a fixed address without a pointer cannot be checked.

`cheat-star --repair-table TABLE.CT --pid PID` prints the same report as JSON. `--exe PROGRAM.exe` reads a Windows program or DLL from disk instead, without starting the game, and cannot search for pointers. `--output NEW.CT` also saves a copy with the scripts and values whose result is `repaired`.

## Classes of Mono and IL2CPP games

Most Unity games run on Mono or IL2CPP. Cheat Star can ask that runtime for the classes of the game while it runs.

1. Connect to the game and enable writes.
2. Choose **Game classes** in the scanner, then **Read classes**.
3. **Look in** starts with the code of the game, which Unity keeps in `Assembly-CSharp`. The libraries of Unity and .NET are at the end of that list. Type part of a class name and choose the class on the left.

- **Fields** shows names, types and current values. Fields shared by the whole game can be added to the table at once. For those that every object has, choose **Find objects** first, then go through the objects with the arrows.
- **Methods**: a click shows the code. The right-click menu copies its address or its name for scripts.
- **Find objects** searches the memory for objects of exactly that class. Some may no longer be in use or be false hits with senseless values. Mono outside Unity moves objects, so their addresses can change.

Scripts and tables use the names directly:

- Auto Assembler accepts `Class:Method`, `Namespace.Class:Method` and `Namespace:Class:Method` where an address is expected, also with an offset such as `Player:Hurt+1A`. The method is compiled first if the game has not used it yet.
- `aobscanregion(name,start,end,pattern)` searches between two addresses, which is how many of these scripts find the place inside a method.
- In Lua, call `LaunchMonoDataCollector()` first. Then `mono_findClass`, `mono_class_enumFields`, `mono_class_enumMethods`, `mono_class_findMethod`, `mono_compile_method`, `mono_class_getStaticFieldAddress`, `mono_class_findInstancesOfClassListOnly`, `mono_object_getClass`, `mono_string_readString`, `mono_getJitInfo` and the related functions work as in Cheat Engine.

How it works and what it cannot do:

- Cheat Star loads no library into the game. It writes a small block of code and starts one thread there, which asks the runtime and ends after some seconds without questions. This needs a writable session that may change code, as the desktop has once writes are enabled. `--run-lua` from a terminal does not allow it.
- `mono_invoke_method` and other functions that run code of the game are not available.
- Native Linux games must be 64-bit. Windows games under Wine and Proton can be 64-bit or 32-bit.
- Games whose functions have been hidden or renamed, and programs on CoreCLR or .NET Framework, are not supported.
- Do not use it in online games.

## Let an AI agent build a table

`cheat-star --mcp` is a server for the Model Context Protocol (MCP). With it, an AI agent can examine a running game and write a table while you play. It can work in the open window of Cheat Star, where you see what it does, or on its own without a window. You decide whether it may change the game.

Add the server to your agent. For Claude Code:

```sh
claude mcp add cheat-star -- /path/to/Cheat_Star-x86_64.AppImage --appimage-extract-and-run --mcp
```

Other agents need the same program and arguments in their MCP settings. Then start the game and ask, for example: "Make a table for my health in this game". The agent searches, asks you to take damage, refines the search, finds the instruction that changes the value, writes a script, checks that it can be assembled, and saves a new `.CT` file.

### Work together in the window

1. Open your game in Cheat Star, and a table if you want to extend one.
2. Click **AI** at the top and choose **Only read the game** or **Can change the game**. The same menu has a button that copies the setup command for Claude Code.
3. Ask your agent.

The agent then uses the game and the table that are open in the window. Its searches, new entries and active scripts appear there like your own, and **Undo edit** also undoes its changes to the table. It also works while the window is minimized or behind the game.

A line at the bottom shows what the agent is doing. **Stop** disconnects it at once and ends its searches and Lua code. A single write that has already started may still finish. You can change the level at any time, and Cheat Star starts with **Off** each time. If you make the game read-only again or no longer allow scripts, the agent can also only read.

Only you can choose another game. If a table has unsaved changes, the agent cannot open another one. Active scripts and frozen values stay as they are when the agent leaves, so you can keep using them. Only one window at a time can accept agents.

If no window has AI switched on, the agent works on its own, and the rest of this section applies.

### What the agent can do

Always:

- search for values, groups of values and byte patterns, and undo the last search;
- read memory, structures and machine code;
- find the instructions that use an address, and the addresses that an instruction uses;
- compare two groups of structures, for example player and enemies;
- find pointers and check them after a restart;
- read a whole table, with its scripts, the comments of the author and the names in drop-down lists, and explain it to you;
- create a script and check that it can be assembled;
- open, edit, compare, repair and save tables, with groups, hotkeys and Lua.

Only if you choose **Can change the game** in the window, or, without a window, add `--allow-write` after `--mcp`:

- write and freeze values;
- activate and deactivate the scripts of the table;
- run Lua code;
- change the speed of the game;
- use the debugger: pause the game at an instruction, go through the code step by step, and read and change registers;
- list the classes of Unity games, with their fields, objects and methods. This is here because it starts a helper thread in the game.

The agent can then try its own scripts, and a wrong one can crash the game. Save your game first. Without a window, when the agent disconnects, or opens another game, Cheat Star deactivates active scripts, stops freezing and sets the speed back to normal. Values that were written once and what Lua code changed directly stay. If the server is killed instead, scripts and speed stay changed until you restart the game.

### Good to know

- **Games:** without a window, the agent can only open programs under Wine and Proton. For a native Linux game, add its program name after `--mcp`, for example `--process mygame`. You can repeat the option. This keeps the agent away from your browser and other programs.
- **Permission denied:** many Linux systems do not let one program read another. `sudo sysctl kernel.yama.ptrace_scope=0` allows it until you restart the computer. It then applies to all your programs.
- **Privacy:** what the agent reads from the game and from tables goes to the company that runs the AI model.
- **Files:** the agent opens and saves only `.CT` files and never overwrites one. To repair a table it can also read a `.exe` or `.dll` file of the game. What it saves from the window is a copy: your table there stays unsaved until you save it yourself.
- **Watching:** to see which code uses a value, the agent pauses the threads of the game for a moment and uses their debug registers. It can do this at **Only read the game** too. Nothing in the game changes, but a game with protection against debuggers may close.
- **Debugger:** the whole game stands still while the agent has paused it, so use the game in a window. If the agent does nothing for 2 minutes, the game goes on. It also goes on when the agent leaves, when you click **Stop** or when you take the permission back. Watches, scripts, Lua, the speed and Unity classes have to wait until the agent has ended the debugger.
- **Limits:** an assembled script is not proof that it does what the agent says. Save your game before you try it. Scripts with Lua cannot be checked without activating them, and without Cheat Star's window nobody sees the windows that they open: questions get the default answer or are cancelled. While the agent watches an address, the game is slower and Cheat Star's own window cannot use watchpoints on it.
- Do not use it in online games.

The server speaks MCP 2026-07-28 and the older versions 2025-11-25, 2025-06-18 and 2024-11-05, over standard input and output. It opens no network port. It reaches the window through a socket in `$XDG_RUNTIME_DIR` that only your user account can open.

## Organize a table

Use **Organize** above the list, or right-click a selected row. The wider layout also shows **Group** and **Undo edit** directly on the toolbar.

| Action | How to use it |
| --- | --- |
| Select several rows | **Ctrl+click** toggles a row. **Shift+click** extends a range over visible rows. **Ctrl+A** selects all visible rows when no text field has focus. |
| Move through the rows | **Up**, **Down**, **Page Up**, **Page Down**, **Home** and **End**. Add **Shift** to extend the selection. **Left** and **Right** close and open a group. |
| Activate or deactivate the selected rows | **Space** |
| Duplicate | **Ctrl+D** or **Duplicate** inserts a copy after each selected entry or group and selects the copies. Each copied entry gets a fresh ID. |
| Create a group | **New group** creates an empty group at the top level. Type its name in the inspector. Use **F2** to rename it later. |
| Group selected rows | **Ctrl+G** wraps the selection in a new group at the first selected sibling. If the rows have different parents the new group goes at the top level. |
| Reorder | **Alt+Up** or **Alt+Down** moves the selection one position among siblings. Relative order is preserved. |
| Change parent | **Move to** lists destination groups with their IDs. Choose a group or **Top level** to append the selection there. |
| Undo a table edit | **Ctrl+Z** or **Undo edit** restores the previous state. Search and scanner fields keep their own text editing shortcuts. |

A selected parent carries its entire subtree, including hidden descendants. Selecting both a parent and a child moves or duplicates the subtree once. Copies include pending edits and retain hotkeys and script text verbatim. Check references to the original IDs before using a copy with another program. Watches are not duplicated. After a structural change the filter clears and the selection is revealed. A new group can be removed with **Remove new entry** once it is empty.

Relative addresses depend on their ancestors. Moving them to a different parent can change their meaning. Watches follow their entries through a reorder. A watch stops when its address expression resolves through a different chain. Check the new location before starting that watch again.

Undo covers grouping, moving, duplicating, adding records, removing unsaved leaves, renaming, changing addresses, types and offsets, and reverting entries. Continuous typing in a field counts as one edit. The history holds up to 64 edits and is shortened for large tables. Opening a document, starting a new one or successfully saving a copy starts a fresh history. Session bindings and watch controls are outside the undo history. An edit that touches a script that is active or running cannot be undone until you deactivate it.

## Testing named fields

The [Linux integration test](tests/linux_child.rs) checks the child's named field and pointer target before sending a result through the child's own protocol. The [adapter](tests/fixtures/cooperative.rs) runs Lua on a four-byte snapshot. This test has no public CLI command or library API.

## Keyboard and terminal sessions

**Ctrl+K** opens the process picker. Enter a PID and press **Enter** on a single match. **Ctrl+L** selects the value. **F5** starts over, **F6** refines, **Esc** cancels a running scan. **Ctrl+Enter** adds the checked results or a single match and starts monitoring. **Ctrl+Shift+D** disconnects. **Ctrl+S** saves a new copy. **Ctrl+O** opens it. On process exit the session expires and the document stays open.

**Ctrl+R** opens **Range scan**. Choose an image or connect an authorized process. Enter hexadecimal start and exclusive end addresses, or use **Modules** to fill the full span of a live module or an image module with a declared size. **Regions** lists readable mappings in a connected process. Live queries stream across multiple readable mappings without a 4 MiB cap. **Protection** offers presets (`Any`, `+X`, `+X-W`, `+W`) and accepts custom filters such as `+X-W`. Click a result to copy the address. For live results, choose **Browse memory** or **Add to table**. AOB and bit hits open or add the first byte as U8. Image results are labeled as simulated and remain separate.

Select **Check entry** in the inspector or run `cheat-star --capabilities TABLE.CT` to identify a watch, group, offline compilation, image requirement, local candidate or blocker. This check runs no scripts. Later steps may still fail. See the [compatibility matrix](COMPATIBILITY.md).

Add `--memory IMAGE.json` to `--capabilities TABLE.CT` to check watch resolution and compare read-only and simulated image plans. Each entry reports its family, syntax, direct-call requirements, hotkeys where present, and separate lifecycle states. Preparation leaves execution untested.

After a target exits, press **Ctrl+K**, select a replacement PID and start a fresh scan. The document survives. In a terminal session `{"op":"status"}` reports the context, PID, `writable` flag, `frozen` count, `freeze_fatal`, `freeze_errors`, document, snapshots, and `pointers` count. `{"op":"connect","pid":1234}` or `{"op":"connect","image":"tests/fixtures/bytes.json"}` replaces the source and clears value/query snapshots and any active freezes on success while preserving pointer scan results so you can reconnect after a restart and run `pointer_rescan`. A failed connection preserves a valid prior target. Replies include a machine-readable error code when a request fails.

### Pointer scanning

Run `pointer_scan` on a live Linux or Wine process or an offline image. Only `target` is required. Enter addresses and offsets as decimal numbers in JSON and hexadecimal values in the **Pointer scanner** dialog.

```json
{"op":"pointer_scan","target":123456,"max_depth":4,"max_offset":4096,"static_only":true,"max_results":10000,"max_edges":4000000,"max_visits":2000000,"unaligned":false}
```

The example shows the defaults. Depth ranges from 1 to 7 and the maximum offset per step ranges from 0 to 1048576 bytes. Set `static_only` to `false` to include dynamic roots. Enable `unaligned` or **Check every byte** to inspect every byte position for both 32-bit and 64-bit pointers.

Static roots rank first, followed by shorter chains and smaller sums of offsets. Ties use the offsets from root to target in order, then the root address. The response includes `width`, `edges_indexed`, the retained `count` and the first 256 `paths`. Each path includes `module`, `base_offset`, `root`, `offsets`, `base` and `expression`.

| Option | Range | Warning for partial results |
|---|---|---|
| `max_edges` | 1–8000000 | `truncated_edges` means some pointers were left out of the index. |
| `max_visits` | 1–16000000 | `truncated_search` means some candidates remain unexplored. Visits count candidate edges across all depths, including rejected cycles. |
| `max_results` | 1–100000 | `truncated_results` means only the best paths found were retained. |

The dialog shows indexing progress first, then the percentage of the search budget used. A partial search with zero results may have missed valid paths.

- `{"op":"pointer_rescan","target":654321}` checks only retained paths, including after `connect`. A rebased static root must fit entirely inside the current module. Supply the module’s `size` in offline images.
- `{"op":"pointer_add","index":0,"name":"Score","kind":"I32"}` adds the selected path to the table with offsets in Cheat Engine order.

Warnings persist in `status` and `pointer_rescan` even if no paths survive. A successful new scan replaces them. Explicit `disconnect` clears the paths and warnings.

For two offline images with the same pointer width, use `{"op":"chains","roots":[4096,4100],"target":8192,"other":"after.json","moved":12288,"depth":2}`. Supply 1–4096 roots, a depth of 1–16 and distinct mapped targets. Only exact pointer chains of equal length reaching both locations qualify. Cycles, holes and incidental matches are discarded. No offsets are inferred.

Use `cheat-star --session --pid PID` for a read-only Linux session, `cheat-star --session --launch -- PROGRAM [ARGS...]` to launch and own a direct child process (enabling Linux `PR_SET_CHILD_SUBREAPER` via safe `rustix` with `0` `unsafe` so orphaned descendants inside the launched subtree—such as Wine/Proton WoW64 32-bit processes—stay under Cheat Star's ancestry under Yama `ptrace_scope = 1`; it does not bypass Yama for externally launched processes, separate user namespaces, or non-dumpable targets, and session teardown/disconnect uses zombie-only `reap_adopted` via `waitpid(Some(pid), NOHANG)` without signaling or terminating live adopted processes), or add `--allow-write` to explicitly enable live `{"op":"write",...}` (`address` + `kind` + `value`, `address` + `hex`, or `entry` + `value`), `{"op":"freeze","entry":0,"value":"777"}`, and `{"op":"unfreeze"}` (or `{"op":"unfreeze","entry":0}`) commands. Offline `--image` sessions remain read-only. By default, live writes target only private, non-executable writable mappings (`rw-p`), excluding executable (`rwxp`) and shared (`rw-s`) regions unless `WritePolicy::AllWritable` is explicitly requested via the library API. Entry text writes (`Utf8` / `Utf16`) reject embedded NULs, require the encoded length to fit within the watch's byte length, and zero-pad unused trailing bytes to the full fixed slot so shorter strings never leave stale tail characters. `{"op":"watch","entry":0}` returns `address`, `value` (formatted for display), and `editable` (the lossless input string for `write` and `freeze`, preserving full fixed-point precision on whole-number displays and stripping trailing NUL padding on fixed-width strings). You can also try this example from the source directory with a fresh output filename.

```sh
cheat-star --session --image tests/fixtures/bytes.json <<'JSON'
{"op":"first","kind":"I32","value":"40"}
{"op":"next","filter":"unchanged"}
{"op":"add","row":0,"name":"Score"}
{"op":"watch","entry":0}
{"op":"disconnect"}
{"op":"save","path":"copy.CT"}
{"op":"open","path":"copy.CT"}
{"op":"quit"}
JSON
```

Commands and replies are JSON lines. Each command may use up to 64 KiB including the newline. Indices start at zero. Replies show up to 256 rows. Dense snapshots need refinement before individual entries are available. Use `I8`, `U8`, `I16`, `U16`, `I32`, `U32`, `I64`, `U64`, `F32`, `F64`, `Fixed32x1000`, `Fixed32x100000`, `Fixed64x100000`, `Utf8` or `Utf16`. Omit `value` for unknown numeric input, or add a string `high` for an inclusive interval. Filters include `exact`, `between`, `changed`, `unchanged`, `increased` and `decreased`. A failed command preserves the previous snapshot. Save before quitting or closing input. A disconnected session can still save the document.

For a range query send `{"op":"query","request":{"range":{"start":4096,"end":4100},"vartype":8,"option":1,"low":"A? 71 ?? C4"}}`. JSON addresses are decimal, end exclusive. Live queries stream across multiple readable mappings and refine candidate hits directly. Add `"refine":true` at the top level and repeat the same type and range to filter the previous query. A successful search replaces the previous baseline. Only `first` and `next` supply rows to `add`. Use `{"op":"modules"}` to list discovered ELF/PE/mapped modules (with `name`, `base`, `size`, `format`, and `pointer_width`), `{"op":"disassemble","address":4096,"count":16}` (`count` optional, default `16`, max `512`) to decode x86/x86-64 instructions from either a live process or an offline image (returning `context`, `bitness`, and `instructions` with `address`, `valid`, `bytes`, `hex`, `text`, `branch_target`, and resolved `symbol`), `{"op":"assemble","address":4096,"instruction":"mov eax, #999"}` to assemble a single x86/x86-64 instruction (returning `bytes` and `hex`), `{"op":"auto_assemble_check","script":"...","enable":true}` (`enable` and `allow_code_patch` optional) to dry-run an Auto Assembler script with zero writes (`ok`, `error`, `patches`), `{"op":"auto_assemble","script":"...","enable":true,"allow_code_patch":true}` on a writable live session to apply Auto Assembler patches (`allow_code_patch: true` opts into `WritePolicy::CodePatch` for private `r-xp`/`rwxp`/`rw-p` pages, RIP-guarded patching, and multi-call `alloc`/`globalalloc`/`dealloc` code caves tracked on the session; read-only sessions return `"code": "read_only"`), `{"op":"alloc","size":4096,"near":4198400,"allow_code_patch":true}` (`near` optional) and `{"op":"dealloc","address":...,"size":4096,"allow_code_patch":true}` (`size` optional for tracked allocations) for remote RWX memory management (supported live on Linux native, Wine and Proton, for 64-bit and 32-bit games), `{"op":"watch_start","address":...,"kind":"write","size":4}` (`kind` in `"write"`, `"read_write"`, `"execute"`), `{"op":"watch_hits"}` and `{"op":"watch_stop"}` for non-blocking x86-64 hardware watchpoints (`DR0`–`DR3`, capturing existing and newly spawned threads via `PTRACE_O_TRACECLONE`, detecting `execve` via `PTRACE_O_TRACEEXEC`, inferring per-hit 32/64-bit disassembly from `CS`, and returning `"code": "busy"` if another ptrace operation or watcher is active), `{"op":"aob_module","module":"game.exe","pattern":"A? 71 ?? C4","protection":"+X"}` (`protection` optional) to run an AOB scan across a module's full span, and `{"op":"run_lua","record":"10","allow_records":["11"],"advance_ms":10}` (all fields except `op` optional) to run the open table's Lua against the currently attached live process (read-only unless `--allow-write` was passed; `autoAssemble`/`autoAssembleCheck` with `alloc`/`globalalloc`/`dealloc`, `allocateMemory(size[, baseAddress])`, and `deAlloc(address[, size])` are exposed in Lua and require writable `WritePolicy::CodePatch` mode for remote allocations and code patching) or offline image, returning the JSON run report (`chunks`, `output`, `symbols`, `writes`, `timers`, `dependencies`).

On a live session `{"op":"watch_instruction_start","address":4198400}` records the addresses an instruction accesses. Read them with `watch_instruction_hits` and end with `watch_instruction_stop`. While it runs `watch_start` replies `busy`, and vice versa. `{"op":"commonality_scan","source":"RCX","group1":[268435456],"group2":[268439552],"size":1024}` compares the structures at those bases. Optional fields are `start_offset`, `follow_pointers`, `sub_size`, `include_disjoint` and `max_results`. The reply gives `compared_size` and the number of skipped structures. `{"op":"injection_template","address":4198400,"kind":"aob"}` returns the script, on an image too. `kind` can be `aob` or `code`, `symbol` and `alloc_size` are optional. Check `kind` in the reply: it is `code` when no unique signature was found.

- `vartype` 0–3 selects unsigned integers in increasing widths. 4–5 select single and double precision, 6–7 UTF-8 and UTF-16LE, 8 masked bytes and 9 bit fields.
- `option` 0–10 selects unknown, exact, between, greater, smaller, increased, increased by, decreased, decreased by, changed or unchanged. The supported combinations follow the offline scan rules below. Values `low` and `high` are strings.
- `rounding` 0–2 selects rounded, extreme or truncated matching. The optional booleans `case_sensitive`, `first_only`, `wide`, `decimal` and `hex` default to false. Refinements require the same alignment and protection criteria. Each candidate must still fit entirely in eligible memory. Start a new scan to change either filter. Offline image queries allow up to 16,384 matches. Live queries allow up to 1,000,000 matches and 64 MiB of raw samples. Formatted values use additional memory.

## From a scan to a table

- Choose a game in **Process** and run a search. Double-click a result address or value to add it to the table. For a batch, tick a checkbox, then **Shift+click** another checkbox to check or uncheck the range. **All** selects the complete list when it has at most 256 results. Larger ranges are rejected as a whole. Choose **Add selected**. The batch arrives selected in the table so **Ctrl+G** can group it immediately. Failed additions keep your checks. The results stay visible. The editor appends top-level entries to the open table, or creates one if needed. The selection uses the completed scan's type and encoded length. Changing the controls does not reinterpret existing hits.
- To enter an address yourself, use **Add address** above the address list. Use a hexadecimal address with or without the `0x` prefix. Choose the type and, for strings, the length in UTF-8 bytes or UTF-16 code units. A text entry can occupy up to 4096 bytes.
- **New** or **Ctrl+N** starts a blank table. **Remove new entry** discards one unsaved addition. **Save a copy** creates a fresh XML file. Only the address and metadata are saved. The process, watch state and observed values are never embedded in new records.
- Absolute addresses are session-specific. Verify them after restarting or reloading a game.

### Watch addresses and pointers

Choose the game in **Process** to attach immediately in read-only mode, and the values of the visible table rows appear. An **Unavailable** value shows its reason when you point at the row, such as a null pointer while no saved game is loaded. Use **Watch value** in the inspector or the row menu to keep reading a row that is scrolled out of view. Values refresh once per second. Click **Resolved** or use **Copy resolved address** to copy the current hexadecimal location. **Copy address** keeps the expression as written in the table.

The following forms work with the supported numeric and text types.

| Table expression | How it is read |
| --- | --- |
| `1234ABCD` or `0x1234ABCD` | Absolute hexadecimal address |
| `"game.bin"+100` | Unique mapped filename at file offset zero, plus hexadecimal 100 |
| `player+10-4` | A table symbol from `UserdefinedSymbols`, a session binding or an unquoted module name, with hexadecimal offsets |
| `[[base]+8]-20` | Read a pointer at `base`, add 8, read the next pointer, subtract hexadecimal 20 |
| `[player+(#3*stride)]-8` | Add three times the numeric table definition `stride`, read a pointer, then subtract eight |
| `base+($20+#12)*2` | Add 88 decimal bytes to the base |
| `+10` or `-18` | Offset from the nearest ancestor with an address, after its pointer chain |

Numbers default to hexadecimal. Use `0x` or `$` for explicit hexadecimal and `#` for decimal. Numeric offsets in addresses and XML pointer steps support parentheses, addition, subtraction and multiplication with checked integer arithmetic. Multiplication has higher precedence. Offset symbols must expand to numeric constants. A numeric base may also be a checked product such as `(#2048 + 8)*2`, which resolves to 0x1010. The product must be positive and fit the address width. An address can use one base followed by offsets and pointer reads. Products of module addresses or pointer reads, arbitrary code and function calls remain unsupported.

Both `UserdefinedSymbols` and `UserDefinedSymbols` are read. Definitions can reference other table symbols. Duplicate, incomplete or cyclic definitions produce a diagnostic. Address parsing is bounded to 128 terms, with 1024 bytes per expression and 64 bytes per XML offset.

Cheat Engine stores XML offsets in reverse traversal order. For offsets listed as `20`, `8`, the equivalent expression is `[[base]+8]+20`. Each refresh follows the chain again. Both pointer reads and final values must fit in readable mappings. A recognized mapped PE32 or PE32+ executable supplies pointer width. The fallback is the little-endian ELF class of the Linux executable. Conflicting PE widths also use the ELF fallback. Watches refresh mapping metadata and executable headers every three seconds. Pointer chains and values are read on every sample. Resolution is limited to 32 nesting levels and 64 operations. Module and symbol names use ASCII case-insensitive matching. Quote filenames that contain spaces or hyphens. Plain hexadecimal numbers take precedence over names.

For an unquoted name normally provided by a script, enter a known hexadecimal base address under **Session symbol** and click **Bind**. For `[base]`, supply the address that holds the pointer. The binding applies throughout this table. **Unbind** removes it. No script runs and no binding, resolved address or sampled value is added to the XML. Ambiguous modules, missing symbols, null pointers and inaccessible memory produce per-entry diagnostics.

Opening a file never starts generic watches. Newly added direct addresses are watched automatically while connected, up to 256 watches. **Stop watching** and **Stop all** stop polling. Editing an address stops its watch and invalidates dependent watches. Switching processes, disconnecting or opening another table clears watches and session bindings.

## Memory viewer

Select a game in **Process** to attach immediately in read-only mode; the live session bar stays visible even when the scanner is hidden and gives 1-click access to **Memory browser** (**Ctrl+M**), **Enable writes**, and **Allow scripts**. Opening **Memory browser** without a specific address automatically jumps to a readable/executable address in the attached process. Double-click a scan result’s **Current** value (or choose **Change value** in the toolbar or right-click menu) to edit it directly—if the session is read-only, a quick confirmation modal lets you enable writes and edit in one step. **Memory** and **Ctrl+M** use the single checked result, the only match or the last clicked result address. Alternatively, right-click an address or table row and choose **Browse memory**. For symbolic or pointer entries, start **Watch value** and wait for a resolved address.

- Enter a hexadecimal address and press **Enter** or **Go**. Scroll through a page of 16-byte rows. Choose a page size from 1 to 64 KiB (default 4 KiB). **Previous page** and **Next page** keep the position within the page. Signed hexadecimal offsets are relative to the address you opened.
- Select a byte in the hex or ASCII column. The address column selects the first byte of a row. Type changes update the highlighted range and little-endian preview. Click the preview to copy its value. **Copy address** or **Ctrl+C** with the grid focused copies the exact address.
- **Auto · 1 s** refreshes once per second. Turn it off to inspect a snapshot or use **Refresh** for one sample. Amber marks changes. Unreadable bytes appear as `??`. A number must fit in one readable mapping and one page. Use **Go** to reposition the page at the selection.
- **Add to table** creates an absolute record with the selected type and preview length. Double-click a byte or use **Add as…** to set a description, type and text length while keeping the browser open. A resolved pointer address is a snapshot. Use the pointer scanner to save the chain itself.
- Choose **Enable writes** explicitly before editing. **F2** focuses the hex byte field. Use **Value** for the selected type. Confirm with **Enter**, **Write byte** or **Write value**. **Esc** restores the field being edited. Text writes are limited to the preview length of up to 16 bytes. Configure longer fields in the table.
- Switch between **Hex** and **Disassembly** in the toolbar to decode x86/x86-64 instructions asynchronously at the current address (`Address`, `Bytes`, `Instruction`, `Target / Symbol`). Select an instruction to **Copy instruction**, **Copy bytes**, **Follow target** on calls/jumps/RIP-relative references (with a **Back** history stack), or when writes are enabled: **NOP instruction** or **Assemble** an inline x86/x86-64 replacement (shorter encodings are padded with `0x90` NOPs; longer replacements are rejected so the next instruction is never corrupted; writes remain subject to `WritePolicy::PrivateData`, so read-only `r-xp` pages report an error cleanly).
  - Hover over a row to see the full instruction. The decoder reads across adjacent readable mappings and stops at gaps. A red `db` row represents one invalid byte (`valid: false` in JSONL). It cannot be replaced with NOP. Incomplete trailing instructions are omitted.
  - **Previous page** returns to a previously decoded page. **Back** remains available after a failed read. **Change value** in the scanner opens the typed editor in **Hex**.
  - The viewer checks the selected bytes again before writing. If they have changed, it refreshes the sample and requires you to select the instruction again. This check is not atomic. Pausing the viewer only pauses sampling, and the process can still change its memory.
- Double-click the table’s **Value** column or choose **Change value** from the row right-click menu to open a dialog for the new value, with a **Freeze value** option (confirming write access in the quick modal if the session is read-only). In the inspector, use **Write** for a single change or **Freeze** to hold it. Writes still require an eligible writable mapping. Disconnecting or switching games clears the browser.
- On any live Linux session, right-click a scan result, or a resolved table row and then **Memory**, and choose **Find what writes to this address** or **Find what accesses this address** to open the non-blocking **Hardware watchpoint** window. Backed by multi-slot `DR0–DR3` debug registers in `cheat-star-ptrace` (supporting up to 4 simultaneous watchpoints via `Session::watch_access_multi` and Lua `debug_setBreakpoint`), it polls hits across all current and newly spawned threads, resolves each triggering instruction and module offset, displays a **Registers** inspector for the selected hit, and offers **Open in Disassembly**, **Copy**, and **Stop**. Closing the window, disconnecting, or switching processes automatically clears debug registers and detaches cleanly.
- **Find out what addresses this instruction accesses** is in the right-click menu of a watchpoint hit or of a disassembly row. Each address the instruction uses becomes a row with its count, base register value and live value. Only one hardware watchpoint window runs at a time, so starting one stops the other. `lea` and `nop` access no memory, and gather or scatter instructions use several addresses at once, so both are refused.
  - Select up to four rows and choose **Dissect structure** to compare them side by side. **Use base** starts from the base register instead of the field.
  - To tell the player from the enemies, mark rows as **Group 1** and **Group 2** and choose **Scan commonalities**. Unmarked rows count as the other group if you mark only one. The window lists the registers and fields that separate the groups and suggests a `cmp` to paste in a script. Mark at least two rows per group: with one, almost every difference looks constant. A note appears when a structure is unreadable or shorter than the chosen size.
- **Breakpoint** in the disassembly, or **Set breakpoint** in the right-click menu there and in the watchpoint list, opens the **Debugger**. When the game reaches the instruction, all of it pauses. You see the code, the registers and the stack at that moment.
  - **Step into** (**F7**) runs one instruction. **Step over** (**F8**) runs a called function as a whole. **Step out** (**Shift+F8**) runs until the current function returns. **Run to here** (**F4**) runs to the selected instruction and **Continue** (**F9**) to the next breakpoint. **Pause** stops the game wherever it is.
  - Double-click an instruction, or click at its left edge, to set or remove a breakpoint. Up to three are possible. They use the debug registers of the processor, so the code of the game stays unchanged. They have no conditions.
  - Registers changed since the last pause are yellow. Click a value to change it. This needs **Enable writes**. In the stack, ↩ marks where a function returns to. Double-click a line to open its address in the memory viewer.
  - A step runs only the selected thread. If it takes longer, for example because it waits for another thread, the others run too.
  - Use the game in a window: a paused full-screen game may keep the mouse. Closing the debugger lets the game go on. While it is open, watchpoints and scripts cannot change the game and say that it is busy.
- **AOB Injection template** and **Code Injection template**, in the same menus, open a ready script in the editor. Your code goes under `newmem:`. Each template registers its own name, such as `INJECT_game_1A2B`, so several can be active together. If no unique signature exists, the script uses the fixed address with an `assert` and says so in a comment. An instruction less than five bytes before the end of its function is refused, because the jump would overwrite the next function.
- **Opt-in desktop `.CT` script execution & persistent live Lua VM:** Opening a table never activates or executes scripts automatically, and attaching always starts read-only with scripts disabled. Click the box of a row, right-click and choose **Activate script**, or toggle **Allow scripts** in the live session bar or Inspector—if the session is still read-only or scripts are not yet enabled, a quick confirmation modal lets you enable writes and activate in one step (never executing before you confirm). `.CT` script entries (`[ENABLE]`/`[DISABLE]`) and group activation options (`moActivateChildrenAsWell`, `moDeactivateChildrenAsWell`, `moHideChildren`, `moAlwaysHideChildren`) run asynchronously with automatic reverse rollback on failure. Lua and mixed scripts run inside a single persistent live Lua 5.3 VM (`PersistentLiveLua`) per `(session, table)`, preserving `<LuaScript>` initializers, shared globals, helper functions, `AddressList` state, `disableInfo`, and live real-time `createTimer` timers (pumped non-blockingly only while armed) across toggles, with interactive modals for `inputQuery`, `messageDialog`, and `showSelectionList` (pausing the cooperative timeout while waiting for user input), clipboard bridging, and an Inspector **Lua output** log. Disconnecting, switching processes, downgrading to read-only, unchecking **Allow scripts**, or reloading the table automatically cancels any open modal, resets **Allow scripts**, and shuts down the persistent VM cleanly (resuming any paused target and detaching hardware watchpoints).

  Use **Copy error** in the Inspector to copy the full message. Lua diagnostics distinguish timeouts, instruction limits, and cancellation. The message identifies the phase (initialization, `[ENABLE]`, `[DISABLE]`, or timers) and shows `#ID@index` for entries using a zero-based index. The default deadline is 5 seconds per command. Elapsed time includes dialog waits. Counted time excludes dialog waits and includes `sleep`. In the desktop it also excludes up to 60 seconds of memory searches such as `AOBScan`, which are slow in a big game.

  In **Preferences → Lua timeout**, choose between 1 and 60 seconds. **Default** restores 5 seconds. The desktop saves this global preference for VM initialization, commands and timer pulses. Changes apply to subsequent commands without restarting the VM. Running and queued commands retain their previous deadline. The instruction limit stays the same: 100 million per command.

  The summary splits counted time into preparation and execution. Execution already includes the time spent in `sleep`. The VM measures actual sleep time even for interrupted calls and counts calls to distinguish a single long wait from repeated short waits. The instruction estimate uses intervals of 1,000 and includes internal Lua code. Counters reset for each command and each timer pulse.

  When available, expand **Lua stack trace** to see the script line and call stack. **Copy error** includes the trace even when collapsed.

  On timeout, instruction limit or cancellation, expand **Native API timings**. Each row shows the call count, total time and longest call in milliseconds for a Rust function invoked through the internal `host` table during that command or timer pulse. Rows are sorted by descending total time. **Copy error** includes this report even when collapsed.

  Internal function names can differ from script names. For example, `sleep` calls `liveSleep`. Timings include interrupted calls, nested calls and, for `uiPrompt`, time waiting for a response. Totals can therefore overlap. The profile only records names and statistics, without capturing arguments or return values.

  Open **Inspector → Lua profiler** to review successful runs as well. History keeps the last 20 commands in the session, including initialization, plus the latest successful timer pulse and the latest failed pulse. Empty pulses are skipped. Select a snapshot to pin it or **Latest command** to follow new runs. **Copy JSON** and **Export JSON** use the selected snapshot. History clears when the VM closes.

  For each API, μ is the mean duration. P50, P95 and P99 are the durations within which 50%, 95% and 99% of calls finish, using nearest ranks rounded up. Above 16,384 calls to one API, the profiler groups durations and marks percentiles with `~` (`approximate_percentiles` in JSON). The grouping error is below 0.8%. Percentages use execution wall time including dialog waits and excluding preparation. Nested calls can make the sum exceed 100%.

  On Linux the profiler measures CPU time on the Lua worker thread for the entire execution and for each API. **CPU user** includes time in user space, including the interpreter and Rust code. **CPU kernel** covers time the kernel spent on behalf of the thread. Wall time includes waits while the thread is suspended.

  The total uses the high-resolution thread CPU clock. Both components come from a separate microsecond reading of `getrusage(RUSAGE_THREAD)`, so their sum may differ slightly from the total. For very short calls a component can round to zero and measurement overhead can affect timings. Unavailable readings appear as `—` in the profiler and `null` in JSON. JSON uses `execution_cpu_user_ms` and `execution_cpu_kernel_ms` for the execution, and `cpu_user_ms` and `cpu_kernel_ms` for each API.

  In the GUI, `writeToClipboard` copies text to the system clipboard. Each `readFromClipboard` call opens an empty field. Use **Paste** or **Ctrl+V**, review the text and click **Share**. **Cancel** returns an empty string.

  Checkboxes follow changes made by Lua and timers. If an activation fails, the VM runs `[DISABLE]` for every other entry it had just enabled, newest first, then releases their timers. An entry whose `[DISABLE]` fails stays checked. Effects of the entry that failed may persist. Opening another table, switching project or process, disconnecting, switching to read-only and closing the window first offer to disable the entries that are still active. To run `[DISABLE]`, turn entries off before revoking **Allow scripts**. Revoking permission closes the VM without running more table code and flags entries that were still active.

## Value scanner

Open the **Process** menu in the bar under the toolbar. It is also there when the scanner is hidden. In a narrow window, **Disconnect** is inside this menu. Type a name or PID to filter the list and choose a local game. **Refresh** updates the list while the menu is open. If a nonempty filter leaves one process, **Enter** selects it, attaches read-only immediately, and focuses the value field without starting a scan. If Linux denies access, **Reconnect** lets you retry.

**Ctrl+L** shows the idle scanner and selects the current value for replacement. It focuses the minimum for **Between** and switches comparisons or an unknown initial value to **Exact**. Comparison modes hide unused value fields. To restart from a comparison, choose **Exact**, **Between** or **Unknown initial value**.

The highlighted button shows the suggested scan. In the value field, **Enter** runs **Next scan** when the current results can be filtered. Otherwise it runs **First scan**. Use **First scan** explicitly to start over.

1. Choose a type. Select **Exact** for one value or **Between** for an inclusive numeric interval. If the number is unknown, tick **Unknown initial value** and check the suggested snapshot limit. Click **First scan**.
2. Change the value in the game. Choose **Changed**, **Unchanged**, **Increased** or **Decreased** and click **Next scan**. Use **Exact** or **Between** to narrow results by the current value. Comparisons use the last successful or restored scan.
3. Repeat to narrow the results. Click an address to copy it in hexadecimal. **Current** samples visible rows once a second. Amber indicates a difference from **At scan**. With enough space, **Previous** shows the earlier snapshot. Live readings leave the refinement baseline intact. Click **Add result** for one address or check rows and choose **Add selected**. Addresses can change between runs.

### Intervals and alignment

For a score around 100, select **Between**, enter 95 as the minimum and 105 as the maximum, and click **First scan**. Both endpoints match. Use **Next scan** with a narrower range or switch to **Exact**. The bounds use the selected numeric type, including signed integers and fixed-point decimals. An invalid bound or reversed interval keeps the previous results. Floating-point NaN samples never match an interval. Exact float and double searches match either sign of zero. Changed and Unchanged compare the stored bytes, so a change of sign remains visible.

By default, numbers start at addresses aligned to their storage width. If a number may be stored in a packed structure, tick **Unaligned** before **First scan**. This checks every byte, including overlapping values and values spanning consecutive reads within one mapping. It can take longer and produce many more results. To refine a scan, keep the same type and alignment. Text and single-byte values already use every byte.

### Group scan

To find several values that lie next to each other, open **Range scan**, choose **Group** and enter them as in Cheat Engine, for example `4:100 F:1.5 W:8 2R:1-50`.

| Item | Meaning |
| --- | --- |
| `1:` `2:` `4:` `8:` | Integer of that many bytes. Decimal, or hexadecimal after `0x` |
| `F:` `D:` | Float and Double, within one unit of the last digit given |
| `S:'text'` `SU:'text'` | UTF-8 and UTF-16LE text. Letter case is ignored |
| `4:*` `W:8` | Any value of that type, any 8 bytes |
| `4R:1-50` | Value in a range |
| `4P:100` | **Add to table** adds only the values marked with `P`. Without a mark it adds all |
| `BA:4` | Alignment of the group. 4 is the default |
| `BS:64` `OOO:` | Find the values in any order within 64 bytes. `OOO:A` only at aligned places |

**Next scan** accepts another group of the same size and alignment. In Lua use `vtGrouped` with `createMemScan`, in a query `"vartype":14`. Pointers (`P:`) and custom types are not supported.

### Scan history

- **Undo** restores the previous completed scan, even after starting over with **First scan**. **History** lists earlier scans for the selected process, newest first. Selecting a scan restores its results, type, input fields and alignment, then discards later steps. An unknown baseline opens with **Changed** ready for the next scan.
- Restoring a scan uses the recorded values in RAM. It does not read or change the game. **Next scan** compares the game with that snapshot. Checked rows are cleared whenever the results change.
- **Cancel** and failed scans leave history intact. **Clear history** keeps the displayed result. Switching processes or disconnecting clears all snapshots. No search history is written to disk.
- Cheat Star keeps up to 12 earlier scans. The most recent one is always available for undo. Older snapshots share an estimated 128 MiB budget. Shared pages count toward each snapshot's estimate, so large scans can shorten history.

### Value types

- Signed and unsigned 1, 2, 4 and 8 byte integers use decimal input. Float and Double use a decimal point. Numeric searches run in parallel across up to 8 threads for scans ≥ 8 MiB and use little-endian values. Float and Double **Exact** scans default to Cheat Engine's **Rounded** decimal matching (e.g. searching `100` matches `[99.5, 100.5)`); untick **Rounded** for exact IEEE matching (which still accepts either sign of zero). Changed and Unchanged compare the stored bytes in the standard scanner. Range queries use numeric equality for floats. Increased and Decreased compare numeric values.
- UTF-8 and UTF-16LE searches match case-sensitive substrings, including spaces, at any byte offset. No terminator is required. Input length is 1–4096 encoded bytes. Text supports **Exact**, **Changed** and **Unchanged**. Exact refinements need the original encoded length. Use a new first scan for a different length.
- Address table rows also support **Array of byte** (`ByteLength`, hex/decimal display, `??` wildcards on write), **Binary** (`BitStart` 0–7, `BitLength` 1–64, read-modify-write), **Pointer** chains (with `P→` indicator), and **DropDownList** / **DropDownListLink** presets.

### Memory and limits

The scanner runs on background worker threads and searches readable writable mappings, including shared and executable pages. It skips device paths under `/dev/`. Only processes owned by the current user are listed. Linux may deny a read even when the game is visible. Use only with games you are authorized to inspect. Sessions attach read-only by default and scanning never modifies process memory; live writes and value freezing require explicit opt-in (the desktop **Enable writes** toggle or CLI `--allow-write` with `--pid` or `--launch`) and are restricted by default to private non-executable `rw-p` mappings plus session-owned script allocations (`alloc`/`globalalloc` caves). Disassembler **NOP** and **Assemble** use RIP-guarded `WritePolicy::CodePatch` so normal `r-xp` code pages can be patched safely.

The snapshot limit defaults to 512 MiB and can be set up to 4096 MiB. **Unknown initial value** counts eligible mappings. Above the selected limit the Linux scanner uses pagemap to skip private anonymous pages that are neither present nor swapped. It keeps eligible shared and file-backed mappings in full, reports skipped bytes and applies the limit to the retained ranges. **Between** and **Rounded** float scans share a strict atomic page budget across all worker threads and stop immediately once retained pages reach the configured limit. The limit covers candidate data per snapshot. The current search, history, overlapping bytes and bookkeeping require additional RAM. The scanner shares unchanged and zero-filled pages when possible. A running game can change its mappings or values during a scan.

### Structure dissect and global hotkeys

- Right-click any resolved table row and choose **Memory → Dissect structure**, or click **Dissect structure** in the Memory viewer to open the resizable **Structure dissect** window. It automatically guesses field types (pointers, floats, ASCII strings, integers), expands nested pointers up to 4 levels, compares up to 4 base addresses side-by-side, supports inline edits, and adds fields or pointer chains directly to the table.
- Right-click any entry or click **Hotkeys** in the inspector to view, record and edit `<Hotkeys>` (`Toggle Activation`, `Activate`, `Deactivate`, `Set Value`, `Increase Value`, `Decrease Value`) with lossless XML persistence. Hotkeys never run until explicitly enabled in the live session bar on a writable session. Once enabled, global hotkeys run autonomously on a background thread (via `/dev/input/event*` when readable on Wayland/X11, or `x11rb` on X11/XWayland, plus focused-window fallback) even while Cheat Star is minimized or covered by a game, and are automatically suppressed while typing in Cheat Star's own input fields. Toggles cover Lua scripts and groups with their children as well. A script that asks for input waits until you reopen the window.

Numeric searches with more than one million candidates keep a compact set of matching slots. Use further filters to see individual rows. Exact numeric searches support up to 4 GiB of pages containing matches. Text searches stop at one million matches, with a 64 MiB limit on text content per refinement. Failed scans keep the previous results. Unreadable bytes and unavailable candidates are reported separately.

### Fixed-point values

The scanner and **Add address** offer three signed fixed-point types. Enter the displayed decimal value using a dot. For example, to search for 12.345 with **Fixed 32 · x1000**, enter `12.345`. The scanner looks for the integer 12345. It rejects excess decimal places and out-of-range values. All conversions and comparisons use integer arithmetic, including at the limits of 64-bit precision.

| Scanner type | New CT entry type | Decimal places | Range |
| --- | --- | ---: | --- |
| Fixed 64 · x100000 | `Fixed point (x100000)` | 5 | −92233720368547.75808 to 92233720368547.75807 |
| Fixed 32 · x100000 | `Fixed point 32 (x100000)` | 5 | −21474.83648 to 21474.83647 |
| Fixed 32 · x1000 | `Fixed point 32 (x1000)` | 3 | −2147483.648 to 2147483.647 |

New records use the Linux port's type names. Existing entries keep their original type declarations until you convert them. For imported `Custom` entries, Cheat Star recognizes these specific names without running table scripts.

- `CK3 Decimal` and `CK3 Decimal (4 Bytes)` use x100000 with 64-bit and 32-bit storage respectively.
- `CK3 Whole Number`, `CK3 Whole Number (4 Bytes)` and `Stellaris Integer8 (x100000)` show the whole part, truncating toward zero. The underlying value can have a fraction. The first and last use 64 bits, the 4-byte variant uses 32.
- `CK3 Percent (4 Bytes)` uses x1000 with 32-bit storage.

For these fixed-point records, `ShowAsHex` displays the full raw bit pattern. Otherwise the values are signed even if `ShowAsSigned` is zero. Only the active type determines storage width. Saved Windows metadata in a Linux table is preserved. Symbols created by game-specific scripts may still need a session binding. Other custom types remain available for XML editing.

## Testing the scanner without a game

From the source directory, run the [integration tests](tests/linux_child.rs) in either profile.

```sh
cargo test --locked --no-default-features --test linux_child
cargo test --locked --release --no-default-features --test linux_child
```

Cargo builds [cheat-star-fixture](tests/fixtures/scan_target.rs) from the source archive. The AppImage excludes the helper. Each live test starts a new child, checks the PID, pointer size and hexadecimal field addresses in its first JSON line and waits for one reply per command. No delays or game files are required.

- `READ field` returns the decimal value of a numeric field. `SET field value`, `INC field value` and `DEC field value` update that field inside the child. For `INC` and `DEC`, the defaults are `score` and 1.
- `REPOINT` switches the two-step chain between `score` and `reserve`. `TOUCH` increments `score`. `DECAY` starts a background thread that decrements `score` and `reserve` every ~5 ms until `STOP_DECAY` or `QUIT`. `QUIT` exits after acknowledgement. EOF also stops the child.
- Successful commands other than `READ` return `OK`. Unknown fields, malformed inputs, overflow and non-finite results return `ERR`.

Sessions open targets in read-only mode by default, while live write and freeze tests explicitly opt in to writable access (restricted by default to private non-executable `rw-p` mappings, matching CLI `--launch --allow-write` / `--pid --allow-write`). The desktop **Enable writes** toggle also covers private `rwxp` mappings, because Wine makes the data of old games executable. A restrictive CI environment can still deny access to `/proc`. That fails the test explicitly.

## Compatibility

The editor keeps the source XML in memory. It escapes changes to field contents and reuses the original XML of each moved entry. Comments and extension nodes between entries keep their positions in the original container. New groups use the Cheat Engine `GroupHeader` format. The result is parsed again before writing. Unknown tags, hotkeys, embedded data and scripts outside the edited fields keep their original bytes. Fields containing nested markup or attributes are read-only.

Lua and Auto Assembler inspector previews display up to 8 KiB; click **Edit script** (or **Ctrl+E** on a script entry) or **Edit Table Lua** to open the full resizable script editor with syntax validation and lossless XML saving. Opening a table never executes scripts automatically; execution requires explicit per-session opt-in in the desktop app, `--run-lua`, or JSONL `run_lua` (with `AOBScanUnique`, `AOBScanModuleUnique`, and `bit32` including `lrotate`/`rrotate` in live/extended sessions). Encrypted and binary tables are outside the current scope. Input limits are 64 MiB, one million XML nodes and 128 nested entry levels. DTDs are disabled.
