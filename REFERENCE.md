# Cheat Star · Command line and scripting reference

[README](README.md) · [User guide](GUIDE.md) · [Riferimento in italiano](RIFERIMENTO.md) · [Compatibility](COMPATIBILITY.md)

For the desktop app see the [user guide](GUIDE.md).

## Contents

- [Commands](#commands)
- [Terminal sessions](#terminal-sessions): [commands](#session-commands), [range queries](#range-queries), [pointer scanning](#pointer-scanning)
- [Live Lua](#live-lua): [functions](#functions-for-a-running-game), [threads and `luacall`](#createthread-and-luacall), [Auto Assembler](#auto-assembler-checks-and-recovery)
- [Offline Lua](#offline-lua-53-engine): [memory images](#replaying-reads-with-an-offline-memory-image), [simulated writes](#temporary-image-writes), [searches](#offline-lua-searches), [table entries](#dynamic-addresslist-in-offline-lua), [dialogs](#virtual-components-and-dialog-replay), [timers](#virtual-timers-and-per-run-metadata), [hotkeys](#virtual-keyboard-and-lua-hotkeys)
- [Static checks](#static-checks): [Lua calls](#checking-global-lua-calls), [Auto Assembler](#static-aa-data-layout), [mixed scripts](#mixed-record-diagnostics), [hotkeys](#checking-xml-hotkeys-and-duplicate-ids)
- [Testing without a game](#testing-the-scanner-without-a-game)

## Commands

`cheat-star [TABLE.CT]` opens the desktop app. The commands below need no desktop. From an AppImage, replace `cheat-star` with the path of the AppImage.

| Command | Purpose | Runs scripts |
| --- | --- | :---: |
| `--check-table TABLE.CT` | Count supported entries, scripts and dependencies | no |
| `--capabilities TABLE.CT [--memory IMAGE.json]` | Report what each entry needs | no |
| `--check-lua TABLE.CT` | Compile all Lua | no |
| `--audit-lua TABLE.CT...` | List the Lua functions that a table calls, and which are missing | no |
| `--check-aa TABLE.CT [--memory IMAGE.json]` | Check Auto Assembler declarations, data and cleanup | no |
| `--check-mixed TABLE.CT [--local-data]` | Check scripts that contain Auto Assembler and Lua | no |
| `--check-hotkeys TABLE.CT` | Check stored hotkeys and their entries | no |
| `--compare-tables BEFORE.CT AFTER.CT` | List the differences of two tables | no |
| `--repair-table TABLE.CT (--pid PID \| --exe PROGRAM.exe) [--output NEW.CT]` | [Find new addresses](GUIDE.md#tables-for-another-game-version) after a game update | no |
| `--run-lua TABLE.CT [ID[@ENTRY]] ...` | Run Lua [offline](#offline-lua-53-engine) or on a [running game](#live-lua) | **yes** |
| `--session ...` | [Terminal session](#terminal-sessions) with JSON lines | on request |
| `--mcp [--allow-write] [--process NAME]...` | [Server for AI agents](GUIDE.md#let-an-ai-agent-build-a-table) | on request |
| `--version`, `--help` | Version and usage | no |

Results are JSON, except for `--check-table`. Exit status 0 means that the command completed, 1 an error and 2 invalid arguments. A completed report can still list problems: read its fields. Reports can contain addresses and parts of scripts, so review them before you share them.

`CHEAT_STAR_LUA_TIMEOUT` sets the time limit for Lua in seconds, from 1 to 3600. The default is 5.

## Terminal sessions

A session reads one JSON command per line from standard input and writes one JSON reply per line.

| Start | Target |
| --- | --- |
| `cheat-star --session --pid PID` | A running program, read-only |
| `cheat-star --session --launch -- PROGRAM [ARGS...]` | A program that Cheat Star starts |
| `cheat-star --session --image IMAGE.json` | An [offline memory image](#replaying-reads-with-an-offline-memory-image), always read-only |

Add `--allow-write` after `--pid PID` or `--launch` to allow changes to the game.

With `--launch`, programs that the target starts, such as 32-bit games under Wine, stay below Cheat Star in the process tree. They can therefore be read under `kernel.yama.ptrace_scope = 1` too. This does not cover programs started elsewhere, separate user namespaces or processes that are not dumpable. When the session ends, Cheat Star collects adopted processes that have already exited and leaves running ones alone.

Try this from the source directory with a new output filename:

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

### Session commands

Addresses are decimal numbers. Fields in brackets are optional.

| `op` | Fields | Effect |
| --- | --- | --- |
| `status` | | Context, PID, `writable`, `frozen`, freeze errors, document, snapshots and `pointers` |
| `connect` | `pid` or `image` | Change the target. Clears scan snapshots and frozen values, keeps pointer paths |
| `disconnect`, `quit` | | Leave the target, end the session |
| `open`, `save` | `path` | Open a table, save to a new file |
| `first` | `kind`, [`value`, `high`] | First scan |
| `next` | `filter`, [`value`, `high`] | Refine the scan |
| `add` | `row`, `name` | Add a scan result to the table |
| `query` | `request`, [`refine`] | [Range query](#range-queries) |
| `aob_module` | `module`, `pattern`, [`protection`] | Search a byte pattern in a module |
| `watch` | `entry` | Read an entry: `address`, `value` and `editable` |
| `write` | `address`, `kind`, `value` | Write a typed value |
| `write` | `address`, `hex` | Write bytes |
| `write` | `entry`, `value` | Write to a table entry |
| `freeze`, `unfreeze` | `entry`, `value`; [`entry`] | Hold a value, release one or all |
| `modules` | | List modules with `name`, `base`, `size`, `format` and `pointer_width` |
| `disassemble` | `address`, [`count`] | Decode instructions. Default 16, at most 512 |
| `assemble` | `address`, `instruction` | Encode one instruction, for example `mov eax, #999` |
| `auto_assemble_check` | `script`, [`enable`, `allow_code_patch`] | Check a script without writing |
| `auto_assemble` | `script`, [`enable`, `allow_code_patch`] | Apply a script |
| `alloc` | `size`, [`near`, `allow_code_patch`] | Allocate executable memory in the game |
| `dealloc` | `address`, [`size`, `allow_code_patch`] | Free it. `size` is only needed for memory that this session did not allocate |
| `injection_template` | `address`, [`kind`, `symbol`, `alloc_size`] | Create a script. `kind` is `aob` or `code` |
| `watch_start` | `address`, `kind`, `size` | Hardware watchpoint. `kind` is `write`, `read_write` or `execute` |
| `watch_hits`, `watch_stop` | | Read its hits, end it |
| `watch_instruction_start` | `address` | Record the addresses that an instruction uses |
| `watch_instruction_hits`, `watch_instruction_stop` | | Read them, end it |
| `commonality_scan` | `group1`, `group2`, [`source`, `start_offset`, `size`, `follow_pointers`, `sub_size`, `include_disjoint`, `max_results`] | Compare two groups of structures |
| `pointer_scan`, `pointer_rescan`, `pointer_add`, `chains` | | See [Pointer scanning](#pointer-scanning) |
| `speed` | [`speed`, `allow_code_patch`] | Read or change the [game speed](GUIDE.md#game-speed) |
| `run_lua` | [`record`, `allow_records`, `advance_ms`] | Run the Lua of the open table |

- **Writing** needs `--allow-write`, otherwise the reply has `"code":"read_only"`. Single values are written only to private memory that is not executable (`rw-p`). The desktop also allows `rwxp`, where old games under Wine keep their data. Text must fit the length of the entry, must not contain NUL and is padded with zeros. `editable` in the reply of `watch` is the exact text to use for `write` and `freeze`.
- **Changing code** also needs `"allow_code_patch":true` in the command: `auto_assemble`, `alloc`, `dealloc` and `speed`. `alloc` works in 64-bit and 32-bit games, native and under Wine and Proton. Memory stays known to the session across commands.
- **Watchpoints** cover existing and new threads. While one runs, starting another replies `"code":"busy"`, and so do other operations that need to stop the game.
- **`injection_template`** also works on an image. Check `kind` in the reply: it is `code` when no unique signature was found.
- **`commonality_scan`** example: `{"op":"commonality_scan","source":"RCX","group1":[268435456],"group2":[268439552],"size":1024}`. The reply gives `compared_size` and the number of skipped structures.
- **`run_lua`** example: `{"op":"run_lua","record":"10","allow_records":["11"],"advance_ms":10}`. The reply contains `chunks`, `output`, `symbols`, `writes`, `timers` and `dependencies`.
- **After the target exits**, connect to the new PID and scan again. The document stays open. If `connect` fails, a valid earlier target stays connected.

### Range queries

For a range query send `{"op":"query","request":{"range":{"start":4096,"end":4100},"vartype":8,"option":1,"low":"A? 71 ?? C4"}}`. The end is exclusive. Live queries read across several mappings. Add `"refine":true` at the top level and repeat the same type and range to filter the previous query. A successful search replaces the previous baseline. Only `first` and `next` supply rows to `add`.

- `vartype` 0–3 selects unsigned integers in increasing widths. 4–5 select single and double precision, 6–7 UTF-8 and UTF-16LE, 8 masked bytes and 9 bit fields. 14 selects a [group scan](GUIDE.md#group-scan).
- `option` 0–10 selects unknown, exact, between, greater, smaller, increased, increased by, decreased, decreased by, changed or unchanged. The supported combinations follow the offline scan rules below. Values `low` and `high` are strings.
- `rounding` 0–2 selects rounded, extreme or truncated matching. The optional booleans `case_sensitive`, `first_only`, `wide`, `decimal` and `hex` default to false. Refinements require the same alignment and protection criteria. Each candidate must still fit entirely in eligible memory. Start a new scan to change either filter. Offline image queries allow up to 16,384 matches. Live queries allow up to 1,000,000 matches and 64 MiB of raw samples. Formatted values use additional memory.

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

## Live Lua

Run trusted Lua of a table on a running program:

```sh
cheat-star --run-lua TABLE.CT [ID[@ENTRY]] --pid PID [--allow-write]
cheat-star --run-lua TABLE.CT [ID[@ENTRY]] --launch [--allow-write] -- PROGRAM [ARGS...]
```

In a terminal session use `run_lua`. Without `--allow-write` the session is read-only. With it, `write*` functions, `memrec.Value` and data rows of Auto Assembler (`db`, `dw`, `dd`, `dq`) may write to private data of the game. Live options cannot be combined with `--memory`, `--simulate-writes` or `--local-data`. A program started with `--launch` is ended when the command finishes. See [Terminal sessions](#terminal-sessions) for how `--launch` treats child processes.

### Functions for a running game

| Task | Functions |
| --- | --- |
| Process and modules | `getOpenedProcessID`, `enumModules`, `process`, `openProcess` (only the connected program) |
| Search | `AOBScan`, `AOBScanModule`, `AOBScanUnique`, `AOBScanModuleUnique`, `createMemScan` |
| Disassemble and assemble | `disassemble`, `getInstructionSize`, `getPreviousOpcode`, `splitDisassembledString`, `assemble` |
| Auto Assembler | `autoAssembleCheck(script, enable, targetSelf)` checks without writing, `autoAssemble(script, targetSelf)` applies |
| Memory | `allocateMemory(size[, baseAddress])`, `deAlloc(address[, size])`, `fullAccess`, `patchCode`, `compareExchangeInteger` |
| Control | `pause`, `unpause`, `debug_setBreakpoint` and related functions, `speedhack_setSpeed`, `speedhack_getSpeed` |
| Unity | [`mono_*` functions](GUIDE.md#classes-of-mono-and-il2cpp-games) |
| Lua extras | `setmetatable`, `getmetatable`, `rawset`, `rawlen`, `bit32`, `os.clock`, `os.date`, `os.time`, `os.difftime` |

- `io`, `os.execute`, `require`, `loadfile` and `dofile` are not available. `load` accepts text only, up to 256 KiB.
- Auto Assembler supports `define`, `aobscan`, `aobscanmodule`, `aobscanregion`, `assert`, `readmem`, `reassemble`, `label`, `registersymbol`, `unregistersymbol`, `alloc`, `globalalloc`, `dealloc`, `createthread`, `luacall`, data rows, x86 and x86-64 instructions, and `{$lua}` blocks that return assembly text.
- Allocations and code changes need a session that may change code, as the desktop has once writes are enabled. They work in 64-bit and 32-bit games, native 64-bit Linux, Wine and Proton. 64-bit Wine and Proton games need Linux 6.4 or later. On an offline image `alloc` replies `unsupported`.
- `dealloc(name)` rejects unknown names. After `busy`, `[DISABLE]` can be repeated.

### `createThread` and `luacall`

- `createThread(address)` runs script code on a new thread of the game once all patches are in place. Under Wine and Proton it is a real Windows thread, so it can call the Windows API. This works in 64-bit and 32-bit games. In a native 64-bit Linux game the thread is unknown to the C library: let its code call only functions that do not need one of the library's own threads. The game must be running: if it is paused or hangs, the script fails, after up to three seconds, and its changes are undone.
- In native Linux games (64-bit only) the thread has its own stack and storage. It can read and write memory and call game functions, but functions of the C library that need a fully prepared thread may fail.
- `dealloc` waits up to one second for a thread that starts in that cave, then reports `busy` instead of freeing code in use. `createThreadAndWait` is not supported.
- `luacall(command)` runs one line of table Lua when the script is executed. Checks only compile it. It runs last, once every `assert` has passed and the patches, caves, threads and registered symbols are in place, wherever its line is. If the command fails while a script is being enabled, the script is undone: the original bytes and symbols come back and its caves are freed. The caves stay if the script started a thread or a command had already changed the game, because something may still use them. What the commands did themselves is not undone, and neither is a script that also freed memory with `dealloc`. In `[DISABLE]`, the original code stays restored. A read-only session refuses it. As in Cheat Engine, `{...}` and `//` are comments in this line too. Put Lua code with tables or integer division in a function of the table script and call that.

### Windows of a table

- Forms made with `createForm` open as real windows on the desktop while a live table runs. Panels, buttons, labels, edits, memos, check boxes, combo boxes, list boxes, group boxes, track bars, progress bars and splitters are drawn with their position, `Align`, colors and font size. Mouse clicks, text and closing the window reach the script's events.
- The windows close when their record or the script engine ends. An error in an event appears in the script output as `[window error]`.
- At most 32 windows are shown at a time.
- `showModal`, `Anchors`, images and drawing on a `Canvas` are not supported.

### `align`

- `align 10 CC` in Auto Assembler fills up to the next multiple of 10 (hexadecimal) with the byte CC. Without a second number the filling is 00.

### Speedhack

- `speedhack_setSpeed(speed)` lets the clocks of the game run faster or slower, from 0 to 1000. `speedhack_getSpeed()` returns the speed. In the app use **Speed** in the scanner, in a terminal session `{"op":"speed","speed":2,"allow_code_patch":true}`.
- See [Game speed](GUIDE.md#game-speed) for the clocks that are changed and the limits.

### Auto Assembler checks and recovery

The JSONL commands `auto_assemble_check` and `auto_assemble` have no Lua runtime. Use the Lua API in a trusted table for scripts with embedded `{$lua}`. During preparation of an AA batch, embedded Lua can read values and return assembly text. Symbol changes, callback registration and nested AA execution are rejected. `write*` functions and `sleep` work when the script is really executed, as in Cheat Engine, and are rejected by checks. Such a write happens before the patches of the script and remains if the script then fails. Printed output and changes to shared Lua objects are outside the batch. Keep the original `disableInfo` returned on enable for private labels and activation-specific wildcard cleanup.

With `--memory` and `--simulate-writes`, CT records can use native instructions and an origin supplied by Lua followed by a data row. This fallback runs only in simulation. Image patches are limited to 4,096 bytes each. The Lua run allows 4,096 writes and 1 MiB in total. The engine validates the batch before applying it. If a normal write fails it tries to restore earlier patches in reverse order. A partial write or failed restore is terminal. A running process can change its own memory between operations.

`splitDisassembledString(line)` returns the extra field, opcode, bytes and uppercase address. With an image or live session it can preview values at static addresses, including RIP-relative operands, and resolve named destinations. Text and floating-point detection are heuristic. Without enough context, including when a register value is required, the original extra field is preserved. Lua `disassemble` and `getInstructionSize` report errors for invalid or truncated instructions.

- 64-bit calls and jumps to addresses more than 2 GiB away, such as Windows functions, use the same encodings as Cheat Engine.
- `[DISABLE]` never writes beyond the bytes that `[ENABLE]` replaced if that would damage the instructions that follow.

## Offline Lua 5.3 engine

A multi-tab `LuaScript` contains a sequence of `LuaScriptEntry` elements. Each nonempty tab compiles as a separate chunk. The explicit offline runner compiles all tabs and selected records before evaluating any of them. Tabs run in document order, share globals and keep locals separate. Diagnostic lines refer to the full preview with a newline between tabs. The library exposes tab names and byte ranges through `Table::lua_tabs()`.

`Entry::options()` exposes child activation, display and recursive value flags, including the legacy `moBindActivation` spelling. For `moActivateChildrenAsWell`, explicitly allow every direct child using `--allow-record ID@ENTRY`. A veto rolls back newly activated children in reverse order. The parent becomes active before the first child. `moDeactivateChildrenAsWell` stops admitted children in document order before the parent. A child veto also unwinds the parent script. `moBindActivation` sets both flags. The original XML order determines child slots. `moHideChildren` initially folds the editor group. Runtime `Collapsed` follows activation unless `moAlwaysHideChildren` is set. Manual editor expansion never starts scripts. With explicit simulation, `moRecursiveSetValue` skips scripts and incompatible conversions. It checks all remaining targets before applying changes, including registered custom types. Missing or overlapping byte spans reject the batch. Manual folding flags allow changing `Collapsed` unless the group is always hidden. See [records.xml](tests/fixtures/records.xml).

Lua is built into the executable. Opening, comparing and inspecting tables never runs a script.

- `cheat-star --check-lua TABLE.CT` compiles the table script and each nonempty `{$lua}` block separately without execution. JSON includes mixed record counts and compiler diagnostics. The entry index starts at zero. Lines start at one within the decoded LuaScript or AssemblerScript element. Exit status 1 indicates an error. Successful compilation checks syntax only.
- `cheat-star --run-lua TABLE.CT` runs only the table initializer. Append a unique decimal ID or an `ID@ENTRY` selector to run the initializer if present and then the selected Lua record’s shared, enable and disable sections in order. Blocks share globals within one run. Each block has its own locals. Embedded blocks receive `memrec` and `syntaxcheck = false`. The image adapter supports expression definitions, byte assertions, unique pattern aliases and explicit simulated byte rows. The engine checks the entire record before the initializer runs. Generated assembly remains unsupported. JSON contains the chunk count, captured print output and remaining temporary symbols.
- Read metadata through `getAddressList()`, zero-based `AddressList[i]`, `getMemoryRecordByID` or `getMemoryRecordByDescription`. Ambiguous lookups return nil. Use `getAddress`, `getAddressSafe`, `registerSymbol` and `unregisterSymbol` for offline address expressions. Each invocation starts fresh. The adapter has no process access, freezing or CE windows. Image edits require explicit simulation. An explicit image enables offline reads and pointer lookups.
- **Run only trusted code.** Lua accepts text and exposes selected libraries. Limits include 64 MiB for Lua allocations, a two-million instruction budget, a five-second CLI timeout (set `CHEAT_STAR_LUA_TIMEOUT` to 1–3600 seconds to override it) and up to 256 printed lines or 32 KiB. These limits do not provide secure isolation for hostile scripts.

### Replaying reads with an offline memory image

Run `cheat-star --run-lua TABLE.CT [ID] --memory IMAGE.json`. The caller provides all bytes before execution. Lua cannot select files or attach to a PID. Use [tour.json](examples/tour.json) and [tour.CT](examples/tour.CT) together for a complete example.

- Set `pointer_size` to 4 or 8 bytes. The optional `modules` list maps case-insensitive filenames to hex base addresses. Add an optional hex string such as `"size": "2000"` for `getModuleSize(name)`. An unknown module or omitted size returns nil. Declared sizes do not fill holes in the image. Each item in `segments` has a hex `address` and a `bytes` string containing little-endian hex pairs. Adjacent spans join. Overlaps, null addresses and duplicate module names are errors. The file limit is 8 MiB with at most 1,024 modules and 16,384 segments. Addresses are positive and fit in an unsigned 32-bit or signed 64-bit integer.
- `enumModules()` returns fresh tables in ascending base order. Each has `Name`, `Address` and `Is64Bit` derived from the image. Optional `Size` and `PathToFile` come from `size` and `path`. A path is display text only, at most 4,096 bytes with no NUL. No files are opened. Only an omitted PID or zero is accepted.
- `inModule(address)` uses declared module intervals, including gaps in the captured bytes. With no size only the base matches. At overlaps, reverse lookup chooses the highest matching base and breaks ties in favor of the last matching declaration.
- `getMemoryRegion(address)` returns nil for a hole. Otherwise `BaseAddress` and `RegionSize` describe one original segment, even when a read can span adjacent segments. `Protect` is 0x02 for readable, 0x04 for writable and 0x08 for copy-on-write. Executable segments use 0x20, 0x40 and 0x80 respectively. C takes precedence over W. Optional segment `type` values `private`, `mapped` and `image` correspond to `Type` values 0x20000, 0x40000 and 0x1000000. Omission returns 0 for unknown.
- `readShortInteger`, `readSmallInteger` and `readInteger` read 1, 2 and 4 bytes. Pass true as the second argument for signed values. `readQword` preserves all 64 bits as a signed Lua integer. `readPointer` follows the image width. `targetIs64Bit()`, `readFloat` and `readDouble` are also available.
- `readBytes(address, count, asTable)` returns individual bytes or a one-based table. The default count is 1 and the maximum is 4,096. Scalar and byte reads return nil on gaps. `readString(address, limit, wide)` stops at a null terminator, the end of the contiguous data or the byte limit (default 50, maximum 65,536). Set wide to true for UTF-16LE.
- `CurrentAddress`, `Value`, `getValue()` and `NumericalValue` use the table’s address chain and display layout. Numeric conversion uses decimal text independently of hexadecimal display. Missing data or unsupported record layouts raise errors on value access. Use `pcall` for optional entries. Registered symbols work as address bases and numeric offsets within the current run. They never enter desktop watches or the XML.

### Temporary image writes

```sh
cheat-star --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 1000 --simulate-writes
```

For record assignments use numbers for floats and fixed-point values. Hexadecimal integer input accepts one optional `$`, `0x` or `0X` prefix and preserves the raw bits. Text assignments must fit the declared byte or UTF-16 unit count and clear unused bytes with zeros.

The option requires an image. It sets `cheatStarSimulation` in Lua and enables edits on a private copy shared by the initializer, selected records and timers. All reads and pointer lookups see prior edits. The input JSON and XML stay unchanged even on error. From Rust, call `Table::run_lua_simulated(id, &image, allowed_ids, advance_ms)`. Other run methods remain read-only.

- Assign `Value` or use `setValue` or `memoryrecord_setValue` for byte arrays and bit fields. Arrays require exactly one token per byte in the selected radix. A token of `?` or `??` preserves that byte. Bit fields accept digits in the display radix or a decimal assignment to `NumericalValue`. Only the selected bits change. As with other reads, `OnValueChanged` fires on the next observed change.
- `writeString(address, text, wide)` writes bytes up to the first NUL, without adding a terminator. A true third argument converts UTF-8 input to UTF-16LE. The input before NUL and the encoded span must each occupy 1–4,096 bytes. The function returns true on success.
- `writeBytes(address, ...)` accepts separate bytes or a dense one-based list and returns the byte count. `writeByte` (also `writeShortInteger`), `writeSmallInteger`, `writeInteger`, `writeQword`, `writePointer`, `writeFloat` and `writeDouble` encode little-endian values and return true on success. An invalid edit raises a Lua error and leaves the full span untouched. Writes cannot fill gaps or extend the image.
- A run allows 4,096 operations and 1 MiB of writes in total, subject to VM limits. The JSON report counts successful operations and bytes in `writes`, including overlapping spans. The copy is discarded after the run. The demo changes five bits spanning two bytes and reports one operation.

### MemoryRecord state and dependencies

Run `cheat-star --run-lua TABLE.CT 42 --allow-record 7 --allow-record 8` to exercise record 42 and let trusted scripts activate 7 and 8. The same command accepts `--memory IMAGE.json`. Omitting the extra IDs keeps execution limited to the initializer and the selected record. The Rust API is `Table::run_lua_with_dependencies(Some(42), image, &[7, 8])`.

- When a dependency changes state, the run includes a `dependencies` list in commit order. Each item reports `caller_id`, `record_id`, the new `active` state and whether it occurred during automatic `cleanup`. The caller is null outside a record. Root changes, vetoes and repeated assignments of the current state are excluded. Cycle errors use the original `ID@ENTRY` slots when the session uses qualified selectors. Plain ID sessions keep the compact ID path.
- The engine validates all specified IDs and compiles every section before running the initializer. Allowed records run only when requested, including requests from the initializer. Every script must meet the same Lua and AA restrictions. No other script is automatically activated through a reference, a parent or a group.
- Scripts read `record.Active` or `record.getActive()`. Assigning a boolean to `Active` or calling `setActive(boolean)` changes an allowed dependency. Repeating the current state does nothing. The engine manages the root record. Data values are read-only by default. Pointer records return the address expression and a one-based copy of the offsets from `getAddress()`.
- Assign functions to `OnActivate` or `OnDeactivate` with arguments `(record, before, currentState)`. The before callback must return true to permit the change. A veto leaves the prior state unchanged. A veto on the root or final cleanup ends the run with an error. Global `onMemRecPreExecute(record, wanted)` and `onMemRecPostExecute(record, wanted, succeeded)` callbacks surround the attempted action.
- Assign a function to `OnGetDisplayValue` to choose the text shown in the **Value** column. It receives `(record, usualText)` and returns `true, text`, or `false` to keep the usual text. The desktop asks again every half second. Turning off the entry that assigned the function removes it.
- Shared and enable blocks run on activation. Disable blocks run on deactivation. The state changes after successful execution. Nested scripts share Lua globals and registered symbols. The engine restores the caller’s `memrec`, `syntaxcheck` and AA aliases after each nested call. On success the root is disabled and any remaining dependencies are disabled in reverse activation order. On failure the entire VM is discarded.
- One run accepts up to 32 explicit dependencies, 4,096 embedded blocks and assertions combined, 16 nested transitions and 256 total transitions. Cyclic requests are rejected. Time, memory and output limits apply to the whole run. JSON `chunks` counts script blocks actually executed.

### Activation and callback lifetimes

Each activation attempt has its own lifetime. Its handlers stay available during the disable block and the post-execution callbacks. A successful stop releases them. A vetoed start releases the attempt’s registrations without logging a state transition. A vetoed stop keeps the current activation alive.

- The record that creates a timer or generic hotkey owns the object. The activation that assigns its callback owns that callback. For example, a timer created in the initializer survives a dependency stopping, but an `OnTimer` function installed by the dependency is removed and its pending deadline cancelled.
- Record events, virtual component events, XML hotkey callbacks and Lua custom type registrations expire with their assigning activation. The two global event hooks `onMemRecPreExecute` and `onMemRecPostExecute` are managed properties. Access them by name, as raw table enumeration does not expose them. A later assignment replaces the previous handler. Stopping the previous owner cannot remove a newer assignment. There is no stack of old handlers to restore.
- If a callback disables and reactivates its own record, the rest of that old callback cannot register new handlers or timers for the new activation. Virtual controls, ordinary Lua globals and simulated image edits remain session state. Release does not roll back script side effects or erase references copied into user variables.
- [Cycle regression tests](tests/lua_cycles.rs) check event order, vetoes, alias restoration, replaced handlers, early destruction and automatic cleanup. The package checks replay two activations of a fictional dependency and compare the emitted events and counts.

### Reading nested Lua errors

Read the message from the outer event to the failing callback. For example, `Timer #1 at 7 ms` → `OnTimer (Record #41@0 Enable block at line 3)` → `Hotkey #1 at 7 ms` → `OnHotkey (Record #41@1 Enable block at line 3)` means that the timer handler installed by the first entry triggered the hotkey installed by the second. Both entries have ID 41. The index refers to the original table order. Times are virtual dispatch times, even when a handler calls `sleep`.

`Cleanup` marks automatic release of a dependency. A failed block keeps its original error when the post-execution notification also fails. The secondary error follows `Also failed`. A script can catch ordinary component errors, but catching a failed transition or timer or hotkey dispatch cannot turn the run into a success. The [diagnostic tests](tests/lua_diagnostics.rs) repeat failed and successful sessions on the same table.

The [integrated lifecycle test](tests/lua_matrix.rs) moves a record before reactivation, then verifies that event ownership and cycle paths still refer to the original entries. For a manual run, use `cheat-star --run-lua tests/fixtures/lifecycle.xml 41@0 --allow-record 41@1 --allow-record 41@2 --advance-ms 5` from the source directory. At 5 ms all three records finish inactive. Using 4 ms deliberately tests early cleanup failure. Using 6 ms triggers a dependency cycle.

### Dynamic AddressList in offline Lua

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

### Temporary MemoryRecord addresses and formats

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

### MemoryRecord types and strings

Set `Type` or call `setType` with `vtByte`, `vtWord`, `vtDword`, `vtQword`, `vtSingle`, `vtDouble`, `vtString`, `vtByteArray`, `vtBinary` or `vtCustom`. The string properties `VarType` and `VariableType` accept CT names such as `4 Bytes` and `Float`. Reads use the new width at the current address. Type changes do not clear pointer offsets. Groups and scripts cannot be converted. Converting a data record to an assembler script is unsupported.

- `vtPointer` selects a hexadecimal Dword or Qword according to the supplied image. Without an image the assignment fails. Set `CustomTypeName` on a `vtCustom` record to use a registered Lua converter or a built-in fixed-point layout. Unknown names can be stored but value reads fail.
- `String.Size` counts UTF-8 bytes or UTF-16LE code units. A new string starts at one byte. String settings survive temporary type changes. The maximum span is 4,096 bytes. Reads require the full span in the image and stop at the first null character. `String.Unicode` selects UTF-16LE. `String.Codepage` (also `CodePage`) and `Unicode` are mutually exclusive. The type aliases `vtUnicodeString` and `vtCodePageString` select the respective mode and report `vtString`. System code page decoding is unavailable offline and raises a read error.
- The legacy `memoryrecord_setType` and `memoryrecord_string_getSize`, `memoryrecord_string_setSize`, `memoryrecord_string_getUnicode` and `memoryrecord_string_setUnicode` functions use the same properties.

### Byte arrays and bit fields in offline Lua

- `vtByteArray` uses CT type `Array of byte` with `ByteLength`. Set `record.Aob.Size` to 1–4,096 bytes. `Value` returns space-separated decimal bytes or uppercase two-digit hexadecimal pairs when `ShowAsHex` is true. `NumericalValue` is available for a single byte. It returns nil for longer arrays.
- `vtBinary` reads `BitStart`, `BitLength` and `ShowAsBinary`. `Binary.Startbit` ranges from 0 to 7, starting with the least significant bit. `Binary.Size` ranges from 1 to 64 bits. Values can span up to nine little-endian bytes. `Value` returns unsigned decimal or binary digits. `NumericalValue` preserves the bits in a signed Lua integer. The legacy `memoryrecord_aob_*` and `memoryrecord_binary_*` size and start-bit functions use the same settings.
- Both layouts can follow pointers. Each starts at size one when first selected in Lua. Existing XML sizes and Lua changes survive switching away and back. These layouts apply to offline scripts only.

### Drop-down lists

Use `cheat-star --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 750` to see the third callback read a UTF-16LE name and find the label for energy 100.

- `DropDownList.Text` contains lines in `value:description` format. Only the first colon separates the fields. Blank lines are retained. The list accepts LF, CRLF or CR, and returns one line ending per item, LF by default. Change `LineBreak` to select another of those endings. Limits are 16,384 lines and 1 MiB per list with normalized LF endings.
- List indexes start at zero. Use `Count`, `String[i]`, `list[i]` or integer `Data[i]`. Methods include `add`, `addText`, `clear`, `delete`, `indexOf`, `insert`, `remove`, `getCount`, and get/set methods for text, strings and data. There is no file access.
- `DropDownCount`, `DropDownValue[i]` and `DropDownDescription[i]` expose the effective choices. `DropDownReadOnly`, `DropDownDescriptionOnly` and `DisplayAsDropDownListItem` are metadata. They do not change `Value` or restrict Lua edits to the list.
- XML `DropDownListLink` or the combination of `DropDownLinkedMemrec` and `DropDownLinked = true` selects another record by unique description. Effective choices and flags follow the link. Each record keeps its own editable `DropDownList`. Missing, ambiguous and cyclic links yield no effective choices. All changes expire with the run.

### Offline Lua searches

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

### Floating-point and binary MemScan options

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

### Session-local MemoryStream

`createMemoryStream()` returns an empty buffer with zero-based `Position`, mutable `Size` and read-only `Memory`. Shrinking clips the cursor and growing fills new bytes with zero. The stream supports `clear`, `destroy`, byte tables via `read` and `write`, little-endian Byte, Word, Dword, Qword, Float and Double methods, fixed-length strings and length-prefixed AnsiString methods. `copyFrom(source, count)` advances both cursors. A count of zero selects the whole source. Out-of-bounds reads fail without advancing. File operations are unavailable.

A stream token plus an offset is valid only for a live buffer in this session. `readBytesLocal`, `readByteLocal`, `readSmallIntegerLocal`, `readIntegerLocal`, `readQwordLocal`, `readPointerLocal`, `readFloatLocal` and `readDoubleLocal` use these virtual offsets. Pointers use eight bytes. No host pointers are exposed.

`copyMemory(source, count, destination, mode)` requires an image and explicit destination. It leaves stream cursors untouched and returns the destination on success or nil for an unavailable span. Modes 0 (default), 1, 2 and 3 mean image to image, image to stream, stream to image and stream to stream respectively. Image destinations require simulated writes and share their existing limits. Overlapping copies read the original bytes first.

Per session, the engine allows 256 stream creations and 8 MiB of live stream contents. Each stream holds up to 2 MiB. Transfers are limited to 1 MiB per operation and 4,096 bytes per Lua byte table. The session budgets are 64 MiB for stream reads, writes and growth combined and 64 MiB for image copy reads.

### Resolving addresses and names

`errorOnLookupFailure(false)` makes `getAddress` return 0 for an unresolved string expression. The function returns the previous boolean, initially true in each run. `getAddressSafe` still returns nil on failure. Symbol registration and simulated writes always resolve addresses strictly. Requests to access the local process remain unavailable.

`getNameFromAddress(address, modules, symbols)` accepts a numeric address or expression. Both optional flags default to true. Exact names are preferred in this order.

1. Lua registrations, preserving the most recent spelling for each key.
2. Active AA definitions, with lowercase names.
3. Unique table symbols, retaining their original spelling.

Within each group, the first ASCII-folded name in lexical order wins. The reverse index is refreshed after registration changes, AA scope changes and simulated writes, including changes to pointers. A run can index up to 131,072 candidate names across rebuilds. If no exact name applies, the function uses a module and hexadecimal offset when possible. Quotes disambiguate module names that would parse as symbols, expressions or hexadecimal numbers. The final fallback is uppercase hexadecimal padded to at least eight digits. Section names are unsupported.

For example, with `examples/tour.json` and no other bindings, `getNameFromAddress(0x1100)` returns `demo+100` and `getAddress('demo+100')` returns 4352.

### Lua custom types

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

### Cheat Engine Lua functions

- **Byte tables & bitwise helpers (always available offline):** `byteTableToWord`, `byteTableToDword`, `byteTableToQword`, `byteTableToFloat`, `byteTableToDouble`, `byteTableToString`, `byteTableToWideString`, and the inverse `*ToByteTable` functions follow CE’s 1-based byte-table, optional signed flag, optional start offset, and UTF-16LE semantics. Global `bAnd`, `bOr`, `bXor`, `bShl`, `bShr`, and `bNot` operate on 64-bit Lua integers without requiring extended stdlib.
- **Process metadata, safe stdlib & virtual UI:** `process` (attached live process name or `nil` offline), `getCEVersion()` (`7.5`), `getProcesslist()`, `getProcessIDFromProcessName(name)`, safe PID-scoped `openProcess(pidOrName)` / `OpenProcess` (matches only the already-authorized live target, never attaches to arbitrary PIDs), persistent `getAutoAttachList()` with legacy `strings_*` wrappers, virtual `getMemoryViewForm()` (`DisassemblerView`, `HexadecimalView`, `show`/`hide`), safe `collectgarbage` (rejects `"stop"` / `"setpause"` / `"setstepmul"`), and text-only sandboxed `load(chunk[, name[, mode[, env]]])` (rejects binary `\x1bLua` chunks and `mode` other than `"t"`, caps chunk size at 256 KiB, defaults `_ENV` to the sandbox).
- **Guarded patching, CAS, memory protection, pause/unpause & multi-slot hardware watchpoints:** `getPreviousOpcode(address)` estimates the preceding instruction in both live and offline images. `patchCode(address, expectedHex, replacementHex[, trampAddr, trampSize])` uses `Session::guarded_code_patch` live (`ReadWrite` + `WritePolicy::CodePatch`, `StaleBytes` on mismatch) or verifies/replaces on simulated images. `compareExchangeInteger(address, expected, desired)` uses `Session::write_bytes_if_unchanged` (`PrivateData` sufficient). `fullAccess(address, size)` page-aligns and applies `RemoteProt::ReadWriteExec` (`CodePatch`). `pause()` / `unpause()` send `SIGSTOP` / `SIGCONT` (`ReadWrite`, safe `rustix::process::kill_process`) and unconditionally auto-resume on teardown, error, or timeout. `debug_setBreakpoint`, `debug_getBreakpointList`, `debug_removeBreakpoint`, and `debug_getBreakpointHits` (with `bptExecute`/`bptAccess`/`bptWrite` and `bpmDebugRegister`) wrap live multi-slot `Session::watch_access_multi` (up to 4 simultaneous `DR0–DR3` hardware watchpoints in `cheat-star-ptrace`, with per-slot hit reporting and unconditional detach on teardown, error, or timeout). All mutating live operations reject read-only sessions with `read_only`.

### Virtual components and dialog replay

`virtual_calls` counts direct calls to virtual APIs. Batch reports also list their frequencies in `virtual_globals`. The counters describe static coverage. Running a trusted script with this adapter can exercise control logic without a graphical session.

- `getMainForm()` and `MainForm` refer to the same virtual form. It has a small set of built-in controls and a menu. `createForm(false)` starts hidden. Constructors include `createPanel`, `createButton`, `createLabel`, `createMemo`, `createEdit`, `createProgressBar` and `createMenuItem`. Controls expose owner and parent relationships, properties, zero-based child access and synchronous callbacks. Most styling properties are stored only. Offline runs do not draw anything. With a live process, the desktop app shows these forms as real windows, see [Windows of a table](#windows-of-a-table).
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

### Virtual timers and per-run metadata

Run the fictional demo from the source directory.

```sh
cheat-star --run-lua examples/tour.CT --memory examples/tour.json --advance-ms 250
```

- `getTickCount()` starts at zero. `--advance-ms N` advances the virtual clock after initialization and root activation, before deactivation and cleanup. The default is zero. Positive durations add `timers.elapsed_ms` and `timers.callbacks` to the JSON report. From Rust, call `Table::run_lua_for(id, image, allowed_ids, advance_ms)`.
- `createTimer(nil, enabled)` returns a periodic timer, enabled by default with a 1,000 ms interval. Set `OnTimer` to a function receiving the timer. The `Enabled`, `Interval` and `OnTimer` properties also have get and set methods. An interval of zero pauses delivery. `destroy()` cancels the timer. `createTimer(delay, fn, ...)` runs once after a positive delay, passes the supplied arguments and destroys itself.
- Deadlines include the end of the requested interval. Ties use creation order. Changing a timer restarts its interval at the current virtual time. Callbacks see the creating record and its AA definitions. Deactivating that record cancels its timers. Each run permits up to 256 timer creations and 4,096 callbacks, subject to the same VM limits as other Lua code. Only `sleep(ms)` advances virtual time inside a script or callback. It accepts 0–4,294,967,295 ms and never waits or invokes callbacks itself. Scheduled dispatch begins after activation when a positive duration or replay events are supplied. During setup, `processMessages()` runs already due timers without advancing time or consuming replay input. Nested pumps and pumps during final cleanup are ignored. Late callbacks within the window observe the current time. A sleep can carry elapsed time beyond the window without extending the deadline. Positive elapsed time adds the timer report even without dispatch. Timers accept live virtual components as owners. Real-time waits and background polling are unsupported.
- Changes to `Description`, `Color` and `NoCheckbox` exist only in the current Lua run. Name lookups update immediately and return nil on ambiguity. With a memory image, `IsReadable` reflects the last value read and starts false. After the first successful read, `OnValueChanged(record, old, new)` receives the two strings when another successful read observes a different value. A timer can request such reads. The image and XML remain unchanged.

### Virtual keyboard and Lua hotkeys

For a trusted table that registers `createHotkey(function() print(getTickCount()) end, VK_F5)`, save this as `keys.json` and run `cheat-star --run-lua TABLE.CT --responses keys.json --advance-ms 20`. The callback prints `5`.

```json
{"keys":[{"at_ms":5,"key":116,"down":true},{"at_ms":20,"key":116,"down":false}]}
```

- The optional `keys` array uses decimal VK codes 1–255 and nondecreasing times in milliseconds after initialization and root activation. An event at zero works without advancing the clock. Events beyond the requested window fail before scripts run. At equal times the engine delivers keys in file order, then timers in creation order. Neither replay nor Lua reads or sends system input.
- `createHotkey(fn, key, ...)` and `createHotkey(fn, {keys...})` accept a function or global function name and one to five distinct codes. Common VK constants include letters, digits, F1–F24, modifiers, arrows and numpad digits. Codes match exactly. Pressing the last required key calls the handler with its hotkey object in the creating record’s context. Holding or repeating a key does not retrigger it. Releasing and pressing again can trigger it after the default 100 ms delay. Change the minimum with `setGlobalDelayBetweenHotkeyActivation(ms)` or set the object’s `DelayBetweenActivate` to a positive override.
- Use `getKeys()`, `setKeys(...)`, `OnHotkey` and `destroy()` to manage bindings. Deactivation destroys bindings created by that record. `keyDown(vk)`, `keyUp(vk)` and `isKeyPressed(vk)` use private session state. Edges emitted inside a hotkey callback wait until all handlers for the current edge have run. The optional JSON field `keyboard` counts creations, state transitions, callbacks and triggers suppressed by the delay. A run accepts 256 registrations, 4,096 submitted key events including repeats and 4,096 hotkey callbacks, subject to VM limits.
- A record exposes `HotkeyCount`, zero-based `Hotkey[i]`, `getHotkey(i)` and `getHotkeyByID(id)`. Each binding exposes its owner, ID, action code, value, description and a one-based copy of `Keys`. The default is metadata access only.

### Enabling XML hotkey actions

`cheat-star --run-lua TABLE.CT --allow-hotkey 41 --responses keys.json --advance-ms 20` enables the stored combinations of **record 41**. A virtual F5 from the example above triggers any matching enabled binding on that record. The table initializer still runs. Use only trusted scripts.

- Select up to 32 distinct owners and 256 bindings. No root is required. The root cannot also be a hotkey target. Add `--allow-record ID` to separately allow explicit script changes through `record.Active`. The Rust equivalent is `Table::run_lua_with_options` with `lua::Session`. An input JSON file cannot grant permissions.
- `Activate`, `Deactivate` and `Toggle Activation` use the Lua record lifecycle, including activation vetoes and reverse cleanup. An enabled binding has `Active`, `OnHotkey`, `OnPostHotkey` and `doHotkey()`. The post callback runs only after a successful action. Direct calls respect `Active` and skip the key delay. Deactivation drops handlers installed by that script. Deletion retires bindings. Duplicated records carry metadata only.
- XML bindings run in original table order before generic Lua hotkeys. They share the global delay. `keyboard.record_actions` counts attempted XML actions, including vetoes, with a limit of 4,096. Successful script transitions appear in `dependencies`.
- `Set Value`, `Increase Value` and `Decrease Value` require `--memory IMAGE.json --simulate-writes`. They update standard integer or floating-point fields in the private image. Integer fields displayed as hex accept hexadecimal operands. Invalid ranges fail without wrapping. Fixed point, text, hexadecimal floats and freeze modes are unsupported. Invalid combinations, unsupported actions and unqualified ambiguous record IDs fail before initialization.

### Expression definitions and byte assertions in offline Lua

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

## Static checks

These commands read a table and never run its scripts.

### Checking global Lua calls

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

### Checking XML hotkeys and duplicate IDs

Run `cheat-star --check-hotkeys TABLE.CT` to compile the initializer and check each hotkey owner separately, without running Lua. The JSON lists the count of bindings and owners with their selectors, descriptions, requirements and errors. A successful command means the report was generated. Check `initializer_error`, `prepared` and per-owner `error` for the outcome. A prepared owner may still need an image, simulated writes or runtime dependencies. The check never tests actual addresses.

For an AA rejection, the owner’s `aa_blocker` identifies the first rejected operation in source order. It includes `selector`, `phase`, one-based `line` in the decoded AssemblerScript, `operation`, reason `code` and the number of nonempty `lua_blocks`. The top-level `aa_blockers` counts affected bindings by operation. Owners with syntax, ID or input errors may have an error without an AA finding. A supported static layout in `--check-aa` does not imply execution support.

For the root argument, `--allow-record` and `--allow-hotkey`, supply a unique decimal ID or the full selector. For example, `41@2` requires ID 41 at zero-based entry 2, counting groups and nested children in document order. Both coordinates must match. A bare ambiguous ID fails. Selectors stay attached to their original entry during a session. Regenerate them after editing the file, especially when two entries with the same ID have traded positions. This leaves the XML and ambiguous Lua lookups unchanged.

`Table::run_lua_selected` accepts `lua::Session<'_, lua::RecordSelector>`. Use `"41@2".parse()` to construct a selector. When any selector includes an entry, the dependency log includes `record_entry` and, where available, `caller_entry` in original document order.

### Preparing entries with an image

Add `--memory IMAGE.json` to `--capabilities TABLE.CT` to check watch resolution and compare read-only and simulated image plans. Each entry reports its family, syntax, direct-call requirements, hotkeys where present, and separate lifecycle states. Preparation leaves execution untested.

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

### Testing named fields

The [Linux integration test](tests/linux_child.rs) checks the child's named field and pointer target before sending a result through the child's own protocol. The [adapter](tests/fixtures/cooperative.rs) runs Lua on a four-byte snapshot. This test has no public CLI command or library API.
