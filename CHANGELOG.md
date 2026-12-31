# Changelog

[README](README.md) · [User guide](GUIDE.md) · [Guida italiana](GUIDA.md)

Dates are those of the commits that set the version.

## 0.9.4 (2026-12-30)

- **Debugger:** Pause a game at up to three instructions, look at code, registers and stack, change registers, and step into, over or out of functions. The code of the game stays unchanged. See [Debugger](GUIDE.md#debugger).
- **Debugger for agents:** With the permission to change the game, an agent can use it too. A game that it has paused goes on after 2 minutes without a call, and when the agent leaves or loses the permission.
- **Stop and permissions:** Taking a permission back also counts for calls that are still waiting. Agents can cancel a running call.
- **Leaving the game as it was:** `cheat-star --mcp` also restores the game when it is ended by a signal. The window removes the watches of agents before it closes.
- **Your table stays yours:** What an agent saves from the window is a copy. Your table keeps its undo history and stays unsaved until you save it.
- **Scripts for another version of the game** are explained to the agent, and running one anyway counts only for that time.
- **Fixes** for output of scripts that got lost between calls, for timers that went on after another table was opened, and for malformed or very long messages.

## 0.9.3 (2026-12-29)

- **Accessed addresses** ([guide](GUIDE.md#find-the-code-that-uses-a-value)): From a watchpoint hit or a disassembly row, list every address an instruction uses, with live values, and compare up to four structures.
- **Differences between groups:** Mark the rows of the player and of the enemies to find the registers and fields that tell them apart, with a `cmp` ready to copy.
- **Injection templates:** Generate an AOB or Code Injection script from an instruction. Each one has its own name, so several can be active together.
- **AI agents:** `cheat-star --mcp` lets an agent examine a game and write a table. With `--allow-write` it can also change values, try scripts and read the classes of Unity games. See [the guide](GUIDE.md#let-an-ai-agent-build-a-table). Switch on **AI** in the window to let it work there on the open game and table, where you can watch, undo and stop it.
- **`luacall`** now runs after the patches of its script instead of before, and only if every `assert` passed. If it fails while the script is being enabled, the script is undone. This also works when the script has run out of time on a busy computer.
- **Undo** refuses to change a script while it is active.
- **Fixes** in the Mono and IL2CPP class window, in the repair of tables for another version, whose search now stops when you close it, and in Lua forms.

## 0.9.2 (2026-12-26)

- **Version warning:** Scripts that check the changed code in `[DISABLE]` are no longer refused as made for another version of the game.
- **Values chosen by scripts:** `OnGetDisplayValue` sets the text shown in the **Value** column ([reference](REFERENCE.md#memoryrecord-state-and-dependencies)).
- **Large games:** In the desktop, up to 60 seconds of memory searches per command no longer count towards the Lua time limit. A search can return 262,144 results to a script, and a command can run 100 million instructions.

## 0.9.1 (2026-12-26)

- **Several rows at once:** Every script and value has a box. Select rows with the mouse or the keyboard, then activate, deactivate, edit, group, duplicate or delete them together ([guide](GUIDE.md#organize-a-table)).
- **A tidier window:** One bar holds the game and its permissions, empty scan results take one line, and the row menu is grouped.
- **Language:** The app starts in English, or in Italian on an Italian system. **Preferences** can fix either one.
- **Game classes** no longer misses the right object when the game collects garbage during the search.

## 0.9.0 (2026-12-26)

- **Unity games on Mono and IL2CPP:** **Game classes** in the scanner lists the classes of the running game with their fields, current values and methods. Lua has Cheat Engine's `mono_*` functions, and Auto Assembler accepts `Class:Method` as an address ([guide](GUIDE.md#classes-of-mono-and-il2cpp-games)). Programs on Microsoft's CoreCLR or .NET Framework are not covered.
- **More original Cheat Engine tables:** Auto Assembler has `align` with a fill byte and `aobscanregion`. Lua has `os.date`, `os.time` and `os.difftime`. `{$lua}` blocks may write to memory and wait when a script is really executed.
- **Native Linux games on Mono** are no longer taken for 32-bit programs.

## 0.8.4 (2026-12-26)

- **Warning before a script runs on another game version:** The code at its fixed addresses is compared with the original instructions in `[DISABLE]` and `assert`. Nothing is written if they differ, unless you insist.
- **Repair for this game version:** **Organize → Repair for this game version…** and `--repair-table` find moved code and pointer chains and propose new addresses ([guide](GUIDE.md#tables-for-another-game-version)).
- **Safer watchpoints:** Detaching while the game touches the watched address no longer leaves a signal behind that could close the game.

## 0.8.3 (2026-12-26)

- The values of visible table rows appear as soon as a game is connected. An unavailable value shows its reason when you point at the row.
- A double-click in the **Value** column, or **Change value**, opens a dialog for the new value.
- The desktop can change and freeze values in old games, whose data Wine makes executable (`rwxp`).

## 0.8.2 (not committed separately, included in 0.8.3)

- `createThread` in Windows games and in native 64-bit games, and `luacall` in Auto Assembler scripts.
- `alloc` in 32-bit games. Under Wine and Proton the game allocates the memory itself, so Wine never hands it out again.
- Speedhack, from the desktop, the terminal and Lua (`speedhack_setSpeed`).
- Group scans.
- Real windows for Lua forms, at most 32 at a time.
- Scripts that use `alloc` while the game is paused.
- A signal that reaches the game while memory is allocated or freed no longer makes a finished operation look failed.

## 0.8.1 (2026-12-26)

- **Scripts:** active scripts are offered for deactivation before you close or switch, `[DISABLE]` is rolled back completely on failure, and each entry owns its allocations.
- **Auto Assembler:** the templates of Cheat Engine work, with `nop N`, implicit `dword ptr`, `(float)`, `(double)` and `(int)`, x87, SSE, AVX and FMA3, implicit labels and first-match `aobscan`.
- **Scanner:** numeric scans use several threads and Cheat Engine's rounded comparison for floats. Pointer scans handle large games.
- **Memory viewer:** `NOP` and `Assemble` also work in read-only code pages.
- **Tables:** saved entries can be deleted with undo. Added the script editor, **Array of byte**, **Binary** and **Pointer** rows, drop-down lists, editing of several rows, the structure window and global hotkeys.
- Values at symbols and allocations of scripts can be changed and frozen, and Lua timers go on while the window is minimized.

## 0.8.0 (2026-12-25)

- Many more Cheat Engine Lua functions.
- Up to four hardware watchpoints at once.
- Scripts can be run from the desktop, after you allow it.
- AppImage packages.

## Earlier versions

Versions up to 0.7.2 (2026-12-24) are described only in the commit history.
