# Cheat Star · User guide

[README](README.md) · [Command line and scripting reference](REFERENCE.md) · [Guida italiana](GUIDA.md) · [Compatibility](COMPATIBILITY.md) · [Changelog](CHANGELOG.md)

This guide covers the desktop app. Command-line reports, terminal sessions and the Lua and Auto Assembler details are in the [reference](REFERENCE.md). Use Cheat Star only with single-player games.

## Contents

**First steps:** [Install and start](#install-and-start) · [Your first scan](#your-first-scan) · [Keyboard shortcuts](#keyboard-shortcuts) · [Troubleshooting](#troubleshooting)

**Find values:** [Value scanner](#value-scanner) · [Pointer scan](#pointer-scan) · [From a scan to a table](#from-a-scan-to-a-table) · [Edit a value and its pointers](#edit-a-value-and-its-pointers)

**Look into the game:** [Memory viewer](#memory-viewer) · [Find the code that uses a value](#find-the-code-that-uses-a-value) · [Debugger](#debugger) · [Mono and IL2CPP classes](#classes-of-mono-and-il2cpp-games)

**Work with tables:** [Scripts](#scripts-of-a-table) · [Hotkeys](#hotkeys) · [Organize a table](#organize-a-table) · [Tables for another game version](#tables-for-another-game-version) · [Compatibility report](#check-table-compatibility)

**More:** [Game speed](#game-speed) · [AI agents](#let-an-ai-agent-build-a-table) · [Projects](#game-projects) · [Library](#table-library) · [Compare tables](#comparing-saved-tables) · [Preferences](#preferences-and-recent-tables) · [Files and limits](#files-and-limits)

## Install and start

The [README](README.md#install) explains how to get the program. You need a Wayland or X11 desktop with OpenGL, and a desktop file chooser portal for the Open and Save dialogs.

Open a table with **Ctrl+O**, drop it on the window, or pass its path as the first argument. The bundled `examples/tour.CT` uses fictional addresses and needs no running game. **Explore the example** on the start screen opens it too.

The scanner opens above the address table. The left column shows results and entries, and the right column shows scan controls and the selected entry. Drag either divider to resize the panes. Double-click a divider to reset it. Toggle **Scanner** to give the table the full height or bring the results back. Hiding the scanner keeps the current search and any edits.

- Use **Ctrl+F** to filter by description, ID, address or variable type. The counter and arrows navigate direct matches. Parent groups remain visible for context. While the filter is focused, **Enter** and **Shift+Enter** cycle in either direction. **Esc** or **×** clears the filter and expands the selected entry's ancestors. Press **Ctrl+F** again to replace the query.
- Use the triangle or double-click a group to fold it. Select a row to inspect its fields and offsets.
- Press **F2** on a selected entry or double-click its description to rename it in the inspector. Right-click a row to rename it, edit its script or hotkeys, dissect its structure in memory, copy its address or live value, delete it (saved or new, with **Ctrl+Z** undo), or toggle watches/freezes. **Copy** and **Memory** open submenus.
- Tick the box in front of a row to run a script or freeze a value. Untick it to stop the script or release the value.
- Select several rows with **Ctrl+click**, **Shift+click** or **Ctrl+A**. The bar under the list activates, deactivates, edits, groups, duplicates or deletes them together, and so does a right-click. A click on the box of a selected row switches all selected rows.
- Scripts start one at a time from top to bottom and stop in reverse order of activation. If one fails, the others go on and a message names the failed ones. Deactivate scripts before you delete them.
- Edit existing plain descriptions, addresses, types (**Standard**, **Array of byte**, **Binary**), pointer chains, `<AssemblerScript>` entries, Table `<LuaScript>`, `<Hotkeys>`, and `<DropDownList>` selections in the inspector and dedicated dialogs. **Revert entry** resets all unsaved edits on the selected entry together.
- Use **Ctrl+S** to save under a fresh filename. The copy becomes the current document. Existing files are never replaced. Validation errors identify the exact entry ID and description.

## Your first scan

This example looks for a number that the game shows, such as money.

1. Start the game and load a saved game. In Cheat Star press **Ctrl+K**, type part of the game's name and choose it. Cheat Star connects in read-only mode.
2. Press **Ctrl+L**, type the number that the game shows and press **Enter**.
3. Change the number in the game, for example by buying something. Press **Ctrl+L**, type the new number and press **Enter**. Repeat this until few results remain.
4. Double-click the address of a result to add it to the table.
5. Double-click the entry in the **Value** column to enter a new number. Cheat Star asks once whether it may write to the game. **Freeze value** keeps the number from changing.
6. Press **Ctrl+S** to save the table.

The address is only valid until the game restarts. To find the value again later, look for a [pointer](#pointer-scan) or write a [script](#find-the-code-that-uses-a-value).

If the value is shown only as a bar, tick **Unknown initial value**, start with **Float**, then use **Decreased**, **Increased** and **Unchanged**.

## Keyboard shortcuts

| Keys | Action |
| --- | --- |
| **Ctrl+O**, **Ctrl+N**, **Ctrl+S** | Open a table, start a new one, save a copy |
| **Ctrl+K** | Choose a process |
| **Ctrl+Shift+D** | Disconnect |
| **Ctrl+L** | Go to the value field of the scanner |
| **F5**, **F6**, **Esc** | First scan, next scan, cancel the running scan |
| **Ctrl+Enter** | Add the checked results, or the only one, to the table and watch them |
| **Ctrl+R** | Range scan, byte patterns and groups |
| **Ctrl+M** | Memory browser |
| **Ctrl+F** | Search the table |
| **Ctrl+E** | Edit the type and pointer of the selected entry, or its script |
| **F2** | Rename the selected entry. In the memory browser: edit a byte |
| **Space** | Activate or deactivate the selected rows |
| **Ctrl+A**, **Ctrl+D**, **Ctrl+G**, **Delete** | Select all rows, duplicate, group, delete |
| **Alt+Up**, **Alt+Down** | Move the selected rows |
| **Ctrl+Z** | Undo a table edit |
| **Ctrl+I** | Compatibility report |
| **Ctrl+B**, **Ctrl+P**, **Ctrl+,** | Library, projects, preferences |
| **F7**, **F8**, **Shift+F8** | Debugger: step into, step over, step out |
| **F4**, **F9** | Debugger: run to here, continue |

## Troubleshooting

| Problem | What to do |
| --- | --- |
| **Permission denied** when connecting | Many distributions do not let one program read another. `sudo sysctl kernel.yama.ptrace_scope=0` allows it until you restart the computer. It then applies to all your programs. To avoid this, let a terminal session start the program with [`--launch`](REFERENCE.md#terminal-sessions). |
| The game is not in the list | Only processes of your own user are listed. Choose **Refresh** in the **Process** menu. A Windows game often has several processes: choose the one named after the game's `.exe`, not the launcher. |
| A value is **Unavailable** | Point at the row to read the reason. Pointers often lead nowhere until a saved game is loaded. |
| No results | Check the type. Try **Float** or **Double** for numbers that can have decimals, and **Unaligned** for packed data. |
| The table stopped working after an update | See [Tables for another game version](#tables-for-another-game-version). |
| A script runs out of time | Raise **Preferences → Lua timeout** and see [Lua errors and profiler](#lua-errors-and-profiler). |
| Something reports **busy** | Watchpoints, the debugger and scripts cannot change the game at the same time. Close the watchpoint window or the debugger. |
| The file dialog does not open | Install a desktop portal for your desktop, such as `xdg-desktop-portal-gtk`. |
| The AppImage reports a FUSE error | Add `--appimage-extract-and-run` as the first argument. |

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

### Value types

- Signed and unsigned 1, 2, 4 and 8 byte integers use decimal input. Float and Double use a decimal point. Numeric searches run in parallel across up to 8 threads for scans ≥ 8 MiB and use little-endian values. Float and Double **Exact** scans default to Cheat Engine's **Rounded** decimal matching (e.g. searching `100` matches `[99.5, 100.5)`); untick **Rounded** for exact IEEE matching (which still accepts either sign of zero). Changed and Unchanged compare the stored bytes in the standard scanner. Range queries use numeric equality for floats. Increased and Decreased compare numeric values.
- UTF-8 and UTF-16LE searches match case-sensitive substrings, including spaces, at any byte offset. No terminator is required. Input length is 1–4096 encoded bytes. Text supports **Exact**, **Changed** and **Unchanged**. Exact refinements need the original encoded length. Use a new first scan for a different length.
- Address table rows also support **Array of byte** (`ByteLength`, hex/decimal display, `??` wildcards on write), **Binary** (`BitStart` 0–7, `BitLength` 1–64, read-modify-write), **Pointer** chains (with `P→` indicator), and **DropDownList** / **DropDownListLink** presets.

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

### Range scan and byte patterns

**Ctrl+R** opens **Range scan**, which searches a part of the memory. It also finds byte patterns (AOB) such as `A? 71 ?? C4`, bit fields and groups. Choose an image or connect an authorized process. Enter hexadecimal start and exclusive end addresses, or use **Modules** to fill the full span of a live module or an image module with a declared size. **Regions** lists readable mappings in a connected process. Live queries stream across multiple readable mappings without a 4 MiB cap. **Protection** offers presets (`Any`, `+X`, `+X-W`, `+W`) and accepts custom filters such as `+X-W`. Click a result to copy the address. For live results, choose **Browse memory** or **Add to table**. AOB and bit hits open or add the first byte as U8. Image results are labeled as simulated and remain separate.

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

**Next scan** accepts another group of the same size and alignment. In Lua use `vtGrouped` with `createMemScan`, in a [terminal query](REFERENCE.md#range-queries) `"vartype":14`. Pointers (`P:`) and custom types are not supported.

### Scan history

- **Undo** restores the previous completed scan, even after starting over with **First scan**. **History** lists earlier scans for the selected process, newest first. Selecting a scan restores its results, type, input fields and alignment, then discards later steps. An unknown baseline opens with **Changed** ready for the next scan.
- Restoring a scan uses the recorded values in RAM. It does not read or change the game. **Next scan** compares the game with that snapshot. Checked rows are cleared whenever the results change.
- **Cancel** and failed scans leave history intact. **Clear history** keeps the displayed result. Switching processes or disconnecting clears all snapshots. No search history is written to disk.
- Cheat Star keeps up to 12 earlier scans. The most recent one is always available for undo. Older snapshots share an estimated 128 MiB budget. Shared pages count toward each snapshot's estimate, so large scans can shorten history.

### Memory and limits

The scanner runs on background worker threads and searches readable writable mappings, including shared and executable pages. It skips device paths under `/dev/`. Only processes owned by the current user are listed. Linux may deny a read even when the game is visible. Use only with games you are authorized to inspect. Scanning never changes the memory of the game. Writing and freezing need **Enable writes** and reach only private memory that the game itself can write (`rw-p`, and `rwxp`, where old games under Wine keep their data) and memory that scripts have allocated.

The snapshot limit defaults to 512 MiB and can be set up to 4096 MiB. **Unknown initial value** counts eligible mappings. Above the selected limit the Linux scanner uses pagemap to skip private anonymous pages that are neither present nor swapped. It keeps eligible shared and file-backed mappings in full, reports skipped bytes and applies the limit to the retained ranges. **Between** and **Rounded** float scans share a strict atomic page budget across all worker threads and stop immediately once retained pages reach the configured limit. The limit covers candidate data per snapshot. The current search, history, overlapping bytes and bookkeeping require additional RAM. The scanner shares unchanged and zero-filled pages when possible. A running game can change its mappings or values during a scan.

Numeric searches with more than one million candidates keep a compact set of matching slots. Use further filters to see individual rows. Exact numeric searches support up to 4 GiB of pages containing matches. Text searches stop at one million matches, with a 64 MiB limit on text content per refinement. Failed scans keep the previous results. Unreadable bytes and unavailable candidates are reported separately.

## Pointer scan

The address of a value usually changes with every start of the game. A pointer scan looks for chains that start at a fixed place in the game's program and lead to the value.

1. Find the value with the scanner. Right-click it and choose **Find pointers to address**, or open **Pointer scan** in the scanner.
2. Start with the default depth and maximum offset. Raise them if nothing useful is found. Addresses and offsets in this window are hexadecimal.
3. Restart the game, find the value again and rescan with its new address. Only the chains that still lead there remain. Repeat this if many are left.
4. Add a chain to the table.

Chains with a fixed start come first, then the shorter ones and those with smaller offsets. Tick **Check every byte** if pointers may be stored at unaligned places. The window shows the indexing progress first, then how much of the search budget is used. If a limit was reached, a warning says so: a partial search without results may have missed valid chains. The [reference](REFERENCE.md#pointer-scanning) lists all limits.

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

## Edit a value and its pointers

Select one supported data entry and press **Ctrl+E** or click **Edit type & pointer** in the inspector. The dialog also works on unsaved scan results and manually added addresses.

1. Choose one of the 15 value types. For text, specify the length in UTF-8 bytes or UTF-16LE code units. The limit is 4096 encoded bytes.
2. Enter the base expression. Use **Add offset** for each pointer read. Enter signed offsets or numeric expressions in the order the game data is read, starting at the base. Use **Up**, **Down** or **Remove** to adjust the chain.
3. Check the preview. With base `player` and steps `8`, `-20`, it shows `[[player]+8]-20`. The inspector and saved CT show offsets in the reverse order used by Cheat Engine.
4. Choose **Apply** to validate and save the draft in the current document. Invalid expressions leave the dialog open. **Cancel** or **Esc** discards the draft. **Ctrl+Z** undoes an applied edit in one step.

Editing the entry changes how its data is read. It never writes to the game. Watches stop if their read plan changes. The editor checks expressions without connecting to a process. A valid expression can still refer to an unavailable symbol or inaccessible memory.

Groups, scripts, unsupported types and addresses with protected markup have no type editor. A type conversion replaces the old type-specific flags. Changes to pointers alone preserve the imported type, including supported custom names. Cheat Star rejects edits that would discard attributes or nested markup inside the fields being replaced.

## Memory viewer

The bar under the toolbar stays visible while a game is connected. It holds **Memory browser** (**Ctrl+M**), **Enable writes** and **Allow scripts**. Without a selected address the browser opens at a readable place in the game. **Memory** and **Ctrl+M** use the single checked result, the only match or the last clicked result. You can also right-click an address or table row and choose **Browse memory**.

- Enter a hexadecimal address and press **Enter** or **Go**. Scroll through a page of 16-byte rows. Choose a page size from 1 to 64 KiB (default 4 KiB). **Previous page** and **Next page** keep the position within the page. Signed hexadecimal offsets are relative to the address you opened.
- Select a byte in the hex or ASCII column. The address column selects the first byte of a row. Type changes update the highlighted range and little-endian preview. Click the preview to copy its value. **Copy address** or **Ctrl+C** with the grid focused copies the exact address.
- **Auto · 1 s** refreshes once per second. Turn it off to inspect a snapshot or use **Refresh** for one sample. Amber marks changes. Unreadable bytes appear as `??`. A number must fit in one readable mapping and one page. Use **Go** to reposition the page at the selection.
- **Add to table** creates an absolute record with the selected type and preview length. Double-click a byte or use **Add as…** to set a description, type and text length while keeping the browser open. A resolved pointer address is a snapshot. Use the pointer scanner to save the chain itself.
- Choose **Enable writes** explicitly before editing. **F2** focuses the hex byte field. Use **Value** for the selected type. Confirm with **Enter**, **Write byte** or **Write value**. **Esc** restores the field being edited. Text writes are limited to the preview length of up to 16 bytes. Configure longer fields in the table.

To change a value without the browser, double-click **Current** in the scan results or **Value** in the table, or choose **Change value** in the right-click menu. If the session is read-only, a window asks whether to enable writes. In the table you can also tick **Freeze value**. In the inspector use **Write** for a single change or **Freeze** to hold the value. Disconnecting or switching games closes the browser.

### Disassembly

Switch between **Hex** and **Disassembly** in the toolbar to see the x86 or x86-64 instructions at the current address.

- Select an instruction to **Copy instruction** or **Copy bytes**. **Follow target** goes to the target of a call, jump or data reference and **Back** returns.
- With writes enabled, **NOP instruction** removes an instruction and **Assemble** replaces it. A shorter replacement is filled up with `NOP`. A longer one is refused, because it would damage the next instruction. This also works in read-only code pages (`r-xp`). Cheat Star checks that no thread is running there.
- Hover over a row to see the full instruction. The decoder reads across adjacent readable mappings and stops at gaps. A red `db` row represents one invalid byte, which cannot be replaced with `NOP`. Incomplete instructions at the end are omitted.
- **Previous page** returns to a previously decoded page. **Back** remains available after a failed read.
- The viewer checks the selected bytes again before writing. If they have changed, it refreshes the sample and asks you to select the instruction again. This check is not atomic. Pausing the viewer only pauses sampling, and the game can still change its memory.

### Structure dissect

Right-click a resolved table row and choose **Memory → Dissect structure**, or click **Dissect structure** in the memory browser. The window guesses the types of the fields (pointers, floats, text, integers), expands nested pointers up to 4 levels, compares up to 4 addresses side by side, lets you change values and adds fields or pointer chains to the table.

## Find the code that uses a value

Right-click a scan result, or a resolved table row and then **Memory**, and choose **Find what writes to this address** or **Find what accesses this address**. Then change the value in the game. The **Hardware watchpoint** window lists each instruction that used the address, with its module and the **Registers** at that moment. **Open in Disassembly** shows the code around it. Closing the window, disconnecting or switching processes removes the watchpoint.

This works in all threads of the game, including new ones. It uses the debug registers of the processor (`DR0–DR3`), so the code of the game stays unchanged. Lua scripts can use up to four at once with `debug_setBreakpoint`.

- **Find out what addresses this instruction accesses** is in the right-click menu of a watchpoint hit or of a disassembly row. Each address the instruction uses becomes a row with its count, base register value and live value. Only one hardware watchpoint window runs at a time, so starting one stops the other. `lea` and `nop` access no memory, and gather or scatter instructions use several addresses at once, so both are refused.
  - Select up to four rows and choose **Dissect structure** to compare them side by side. **Use base** starts from the base register instead of the field.
  - To tell the player from the enemies, mark rows as **Group 1** and **Group 2** and choose **Scan commonalities**. Unmarked rows count as the other group if you mark only one. The window lists the registers and fields that separate the groups and suggests a `cmp` to paste in a script. Mark at least two rows per group: with one, almost every difference looks constant. A note appears when a structure is unreadable or shorter than the chosen size.
- **AOB Injection template** and **Code Injection template**, in the same menus, open a ready script in the editor. Your code goes under `newmem:`. Each template registers its own name, such as `INJECT_game_1A2B`, so several can be active together. If no unique signature exists, the script uses the fixed address with an `assert` and says so in a comment. An instruction less than five bytes before the end of its function is refused, because the jump would overwrite the next function.

## Debugger

**Breakpoint** in the disassembly, or **Set breakpoint** in the right-click menu there and in the watchpoint list, opens the **Debugger**. When the game reaches the instruction, all of it pauses. You see the code, the registers and the stack at that moment.

- **Step into** (**F7**) runs one instruction. **Step over** (**F8**) runs a called function as a whole. **Step out** (**Shift+F8**) runs until the current function returns. **Run to here** (**F4**) runs to the selected instruction and **Continue** (**F9**) to the next breakpoint. **Pause** stops the game wherever it is.
- Double-click an instruction, or click at its left edge, to set or remove a breakpoint. Up to three are possible. They use the debug registers of the processor, so the code of the game stays unchanged. They have no conditions.
- Registers changed since the last pause are yellow. Click a value to change it. This needs **Enable writes**. In the stack, ↩ marks where a function returns to. Double-click a line to open its address in the memory viewer.
- A step runs only the selected thread. If it takes longer, for example because it waits for another thread, the others run too.
- Use the game in a window: a paused full-screen game may keep the mouse. Closing the debugger lets the game go on. While it is open, watchpoints and scripts cannot change the game and say that it is busy.

## Scripts of a table

Opening a table never runs its scripts, and Cheat Star always connects in read-only mode. **Only run scripts that you trust.** The limits on scripts are no protection against a hostile table.

1. Connect to the game and save your progress in the game.
2. Click the box of a script. If necessary, a window asks whether to enable writes and allow scripts. Nothing runs before you confirm.
3. Untick the box to stop the script. Its `[DISABLE]` part restores the game's code.

- **Edit script** in the inspector, or **Ctrl+E** on a script, opens the editor with a syntax check. **Edit Table Lua** does the same for the Lua of the whole table. **Organize → New script** creates a script.
- Groups can activate and deactivate their children and hide them, as in Cheat Engine. If one child fails, those that were just started are stopped in reverse order.
- Lua and mixed scripts share one Lua 5.3 engine per connected game and table. Global variables, functions of the table script and `createTimer` timers stay alive while you switch scripts on and off, also while the window is minimized.
- Windows and questions of a script (`createForm`, `inputQuery`, `messageDialog`, `showSelectionList`) appear as real windows. What a script prints appears under **Lua output** in the inspector.
- `writeToClipboard` copies text to the system clipboard. Each `readFromClipboard` call opens an empty field. Use **Paste** or **Ctrl+V**, review the text and click **Share**. **Cancel** returns an empty string.
- Disconnecting, switching processes, returning to read-only, unticking **Allow scripts** or reloading the table ends the Lua engine. It continues a paused game and removes watchpoints.

Checkboxes follow changes made by Lua and timers. If an activation fails, the VM runs `[DISABLE]` for every other entry it had just enabled, newest first, then releases their timers. An entry whose `[DISABLE]` fails stays checked. Effects of the entry that failed may persist. Opening another table, switching project or process, disconnecting, switching to read-only and closing the window first offer to disable the entries that are still active. To run `[DISABLE]`, turn entries off before revoking **Allow scripts**. Revoking permission closes the VM without running more table code and flags entries that were still active.

The [reference](REFERENCE.md#live-lua) describes the supported Lua functions and Auto Assembler commands.

### Lua errors and profiler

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

## Hotkeys

Right-click any entry or click **Hotkeys** in the inspector to view, record and edit `<Hotkeys>` (`Toggle Activation`, `Activate`, `Deactivate`, `Set Value`, `Increase Value`, `Decrease Value`) and keep the rest of the table unchanged.

Hotkeys never run until explicitly enabled in the live session bar on a writable session. Once enabled, global hotkeys work even while Cheat Star is minimized or covered by a game, and are automatically suppressed while typing in Cheat Star's own input fields. Toggles cover Lua scripts and groups with their children as well. A script that asks for input waits until you reopen the window. On Wayland, hotkeys outside Cheat Star's window need read access to `/dev/input/event*`, which on many distributions means that your user is in the `input` group. That group can read every key you press, in all programs. On X11 no extra permission is needed.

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

## Game speed

**Speed** in the scanner lets the clocks of the game run faster or slower, from 0 to 1000 times.

- It works in 64-bit and 32-bit Windows games under Wine and Proton and needs a writable session. `QueryPerformanceCounter`, `GetTickCount`, `GetTickCount64` and `timeGetTime` are changed. Games that measure time in another way, such as with the processor's `rdtsc`, do not react. Native Linux games are not supported.
- The speed remains when you disconnect. Set it to 1 first. A new session recognizes the speed that an earlier one left.
- Do not use it in online games.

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

**Check entry** in the inspector shows for a single entry whether it can be watched, compiled or tried offline. It runs no scripts, and later steps may still fail.

### Auto Assembler declarations

For tables with scripts, **Ctrl+I → Auto Assembler** shows script entries and literal declarations. Search by script description, ID or declared name. Hover over the script title for section markers. Click the title to open its inspector preview, or click a name to see the scripts that declare it and the supported entries using it. Line numbers start at 1 in the decoded script. The index covers the full script even when the preview is truncated.

- The report indexes literal names in single-line `registersymbol` lists and the first argument of `globalalloc` before the disable section. It looks for corresponding `unregistersymbol` lines in `[DISABLE]`, including wildcard cleanup. Names are ASCII case insensitive and repeated declarations within a script count once.
- Links use the compiled external base, including aliases and relative child addresses. Table definitions keep priority and quoted modules stay separate. If multiple scripts declare the same name, all candidates are shown. These links indicate potential dependencies only. The report never assigns an address, starts a watch, activates a script or runs Lua.
- The Auto Assembler index skips comments and delegates embedded Lua blocks to a separate static reader. It does not evaluate conditions, expand macros, load includes or infer dynamically generated symbols. The **!** marker indicates an incomplete index, for example a malformed directive or the 32,768 declaration limit per table. A missing link does not rule out a runtime dependency.

### Lua references and dependency graph

Open **Ctrl+I → Lua** for table-level Lua and embedded Lua blocks in Auto Assembler. Each recognized call shows the script, function, line and target. Click its source for a preview or the target to open **Graph**. The report scans beyond the inspector’s 8 KiB preview limit. Line numbers are relative to the decoded script element, including the surrounding assembler lines for embedded Lua.

- The reader indexes simple literal calls to `registerSymbol`, `unregisterSymbol`, `getAddress`, `getAddressSafe` and decimal `getMemoryRecordByID`. It accepts a bare name or quoted module in a short Lua string, optionally with one pair of brackets and a hex offset. A quoted module and a bare symbol have separate nodes.
- **Graph** shows one target at a time. Search by name or `#ID`, select from the menu, or step through the filtered targets. Each side shows up to four nodes per page. Click an outer node to inspect it. Click a central symbol with a compatibility entry for its details. **View graph** returns to the graph from that entry.
- For symbols the left side lists table definitions or candidate declarations and the right side lists compiled CT entries and Lua references. Table definitions take priority. Registrations in disable sections are excluded as sources. For IDs the left side shows Lua references and the right side shows all matching entries. Ambiguous sources or IDs and missing IDs are flagged. Nothing is selected automatically to resolve a conflict.
- This is a lexical index. Calls in branches or function bodies may never execute. Comments and string contents are opaque. Dynamic arguments, escaped names, long strings and unsupported expressions are skipped. The skipped count covers recognized calls with unsupported arguments. The reader does not resolve variables or run code. A partial index can indicate incomplete input or the 32,768-call limit per table.

## Start screen

The last project you used appears as a preview. Select another game to browse its linked tables and recent files. Clicking a file activates its project only after the table loads successfully. **Open project** restores the workspace without opening a table. **No project** shows global recent files. Use **Manage projects** or **Ctrl+P** to organize links.

The quick actions **Open a table** (**Ctrl+O**), **New table** (**Ctrl+N**), **Value scanner** (**Ctrl+L**) and **Explore the example** start outside the previewed project. Dropping a file on the start screen does the same. A valid table path on the command line opens directly. Press **Esc** or choose **Workspace** to skip the start screen. Clear **Show start screen at launch** to skip it permanently. Change this setting at any time in **Preferences**.

## Preferences and recent tables

The desktop app starts in English, or in Italian when that is the language of your system. To choose one yourself, press **Ctrl+,** or click **⚙** and select **English**, **Italiano** or **Automatic**. The language changes immediately. This guide uses the English control names. Table content, custom types, module names and script text keep their original spelling. Some technical diagnostics and native file dialogs use the underlying library or system language. Enter decimal numbers with a dot in either language.

- **Recent** lists up to ten successfully opened or saved tables. Hover over a name for its path. Selecting a file uses the usual unsaved changes prompt. **×** removes one entry. **Clear recent tables** clears the list. Turning off **Remember recent tables** clears it and stops recording new paths.
- **Restore window and panel layout** remembers window size, maximization, both dividers and scanner visibility. On desktops that report a window position, the app requests a position within the available screen. Wayland normally controls placement. **Reset layout** restores the default size and dividers and shows the scanner.
- **Snapshot limit** shares the scanner's 1–4096 MiB setting. The default is 512 MiB.
- Preferences are saved locally in `$XDG_CONFIG_HOME/cheat-star/settings.json` or `~/.config/cheat-star/settings.json` when the variable is missing or relative. The file is replaced atomically with owner-only permissions. Recent paths are stored in plain text where possible. No process IDs, memory, scan inputs, results, watch bindings or CT contents are saved in preferences. Restarting never reopens a table or attaches to a process automatically.

## Game projects

Open **Projects** with **Ctrl+P**. Enter a game name and choose **Create project**. Creating a project from the global workspace keeps the current table and scan, including unsaved edits. Use **Link current table**, **Browse…** or **Link** in **Recent files** to pin a file by path. Clicking a linked file opens it. Hover for its full path. Saving a copy leaves the original link in place. Unlinking a file or deleting a project leaves the files on disk.

Each project remembers its value type, **Exact** or **Between**, alignment, snapshot limit and, when enabled, panel layout. The optional **Process filter** pre-fills the game picker. Choosing a process keeps the range mode and alignment. The language and window geometry apply across projects. The ten most recent files are separate for each project and the global workspace. Disabling **Remember recent tables** clears all histories while preserving explicit links.

Wait for any scan to finish before switching. Switching, leaving or deleting a project closes the table, disconnects the game and clears scan results and watches. Cancel the discard prompt to save a copy first. Every launch starts outside a project. You can also choose a project and open a linked table from **Ctrl+P**.

The catalog lives in `projects.json` next to `settings.json`. Both files use atomic replacement and owner-only permissions. Project names, filters and paths are local and unencrypted. The catalog excludes table contents, scan inputs, results, memory and the selected process ID. If the catalog is unreadable or has an unknown format, the manager reports the problem and leaves the file untouched.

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

## Files and limits

The editor keeps the source XML in memory. It escapes changes to field contents and reuses the original XML of each moved entry. Comments and extension nodes between entries keep their positions in the original container. New groups use the Cheat Engine `GroupHeader` format. The result is parsed again before writing. Unknown tags, hotkeys, embedded data and scripts outside the edited fields keep their original bytes. Fields containing nested markup or attributes are read-only.

Lua and Auto Assembler inspector previews display up to 8 KiB; click **Edit script** (or **Ctrl+E** on a script entry) or **Edit Table Lua** to open the full resizable script editor with syntax validation and lossless XML saving. Opening a table never executes scripts automatically; you allow it per session in the desktop app, or with `--run-lua` or `run_lua` in a terminal. Encrypted and binary tables are outside the current scope. Input limits are 64 MiB, one million XML nodes and 128 nested entry levels. DTDs are disabled.
