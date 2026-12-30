//! Names, arguments and descriptions of the tools an agent can call.
use cheat_star::scan::Kind;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Key {
    pub keys: Vec<u8>,
    pub action: String,
    #[serde(default)]
    pub value: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Apply {
    #[default]
    Nothing,
    Found,
    FoundAndLikely,
}

#[derive(Deserialize)]
#[serde(
    tag = "name",
    content = "arguments",
    rename_all = "snake_case",
    deny_unknown_fields
)]
pub(super) enum Tool {
    ListGames {},
    Connect {
        pid: u32,
    },
    Status {},
    ListModules {
        filter: Option<String>,
        #[serde(default)]
        offset: usize,
    },
    FirstScan {
        kind: Kind,
        value: Option<String>,
        max: Option<String>,
        limit_mib: Option<usize>,
        #[serde(default)]
        every_byte: bool,
    },
    NextScan {
        filter: String,
        value: Option<String>,
        max: Option<String>,
    },
    UndoScan {},
    ScanResults {
        #[serde(default)]
        offset: usize,
    },
    GroupScan {
        group: String,
        #[serde(default)]
        refine: bool,
    },
    FindBytes {
        pattern: String,
        module: Option<String>,
    },
    ReadMemory {
        address: String,
        kind: Option<Kind>,
        count: Option<usize>,
    },
    ReadStructure {
        address: String,
        size: Option<usize>,
    },
    Disassemble {
        address: String,
        count: Option<usize>,
    },
    StartWatch {
        address: String,
        access: String,
        size: u8,
    },
    StartInstructionWatch {
        address: String,
    },
    WatchResults {
        #[serde(default)]
        keep_watching: bool,
    },
    SetBreakpoints {
        addresses: Vec<String>,
    },
    DebuggerState {
        #[serde(default)]
        wait_seconds: u64,
    },
    DebuggerRun {
        action: String,
        address: Option<String>,
        count: Option<usize>,
    },
    SetRegister {
        register: String,
        value: String,
    },
    StopDebugger {},
    CompareGroups {
        group1: Vec<String>,
        group2: Vec<String>,
        size: Option<usize>,
        #[serde(default)]
        follow_pointers: bool,
    },
    PointerScan {
        address: String,
        max_depth: Option<usize>,
        max_offset: Option<u64>,
    },
    PointerRescan {
        address: String,
    },
    InjectionTemplate {
        address: String,
        kind: Option<String>,
    },
    CheckScript {
        script: String,
        enable: Option<bool>,
    },
    OpenTable {
        path: PathBuf,
    },
    ReadTable {
        entry: Option<usize>,
        #[serde(default)]
        offset: usize,
        #[serde(default)]
        comments: bool,
    },
    CompareTables {
        before: PathBuf,
        after: PathBuf,
    },
    RepairTable {
        #[serde(default)]
        apply: Apply,
        program: Option<PathBuf>,
        #[serde(default)]
        offset: usize,
    },
    AddAddress {
        name: String,
        address: String,
        kind: Kind,
        #[serde(default)]
        offsets: Vec<String>,
        length: Option<usize>,
    },
    AddPointer {
        index: usize,
        name: String,
        kind: Kind,
        length: Option<usize>,
    },
    AddScript {
        name: String,
        script: String,
    },
    EditEntry {
        entry: usize,
        name: Option<String>,
        script: Option<String>,
        address: Option<String>,
        kind: Option<Kind>,
        offsets: Option<Vec<String>>,
        length: Option<usize>,
        hotkeys: Option<Vec<Key>>,
    },
    GroupEntries {
        entries: Vec<usize>,
        name: String,
    },
    MoveEntries {
        entries: Vec<usize>,
        group: Option<usize>,
    },
    DeleteEntries {
        entries: Vec<usize>,
    },
    TableLua {
        script: Option<String>,
        #[serde(default)]
        offset: usize,
    },
    SaveTable {
        path: PathBuf,
    },
    WriteValue {
        value: String,
        entry: Option<usize>,
        address: Option<String>,
        kind: Option<Kind>,
    },
    Freeze {
        entry: usize,
        value: Option<String>,
    },
    Unfreeze {
        entry: Option<usize>,
    },
    ActivateScript {
        entry: usize,
        #[serde(default)]
        despite_different_code: bool,
    },
    DeactivateScript {
        entry: usize,
    },
    RunLua {
        code: String,
    },
    SetSpeed {
        speed: f64,
    },
    ListClasses {
        filter: Option<String>,
        assembly: Option<String>,
        #[serde(default)]
        offset: usize,
    },
    ReadClass {
        class: String,
        object: Option<String>,
        filter: Option<String>,
        #[serde(default)]
        offset: usize,
    },
    FindObjects {
        class: String,
        #[serde(default)]
        offset: usize,
    },
    MethodCode {
        class: String,
        method: String,
        count: Option<usize>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Effect {
    Read,
    Table,
    /// Changes the running game. Only with `--allow-write`.
    Game,
}

pub(super) struct Definition {
    pub name: &'static str,
    pub effect: Effect,
    about: &'static str,
    /// Properties as in JSON Schema.
    arguments: Value,
    required: &'static [&'static str],
}

impl Definition {
    pub fn schema(&self) -> Value {
        let mut about = self.about.to_owned();
        if self.effect == Effect::Game {
            about += " Needs the user's permission to change the game.";
        }
        json!({
            "name": self.name,
            "description": about,
            "inputSchema": {"type":"object","properties":self.arguments,"required":self.required,"additionalProperties":false},
            "annotations": {
                "readOnlyHint": self.effect == Effect::Read && !TOUCHES_GAME.contains(&self.name),
                "destructiveHint": self.effect == Effect::Game || REPLACES.contains(&self.name),
                "openWorldHint": false,
            },
        })
    }
}

/// Allowed without the permission to change the game, since they change nothing
/// in it. But a watch stops its threads for a moment and uses their debug
/// registers, and connecting ends what was active in the previous game.
const TOUCHES_GAME: [&str; 5] = [
    "connect",
    "start_watch",
    "start_instruction_watch",
    "watch_results",
    "stop_debugger",
];

/// Replace or remove parts of the open table, though never of a file.
const REPLACES: [&str; 4] = ["edit_entry", "delete_entries", "table_lua", "repair_table"];

pub(super) fn definitions() -> Vec<Definition> {
    use Effect::{Game, Read, Table};
    let text = |about: &str| json!({"type":"string","description":about});
    let number = |about: &str| json!({"type":"integer","minimum":0,"description":about});
    let flag = |about: &str| json!({"type":"boolean","description":about});
    let list = |about: &str| json!({"type":"array","items":{"type":"string"},"description":about});
    let kinds: Vec<Value> = Kind::ALL.iter().map(|k| json!(k)).collect();
    let kind = json!({"type":"string","enum":kinds,"description":"I32 is Cheat Engine's 4 Bytes, F32 its Float. Health is often F32, money I32."});
    let address =
        text("Hexadecimal address such as 7F3A10 or module and offset such as game.exe+1A2B");
    let offset = number("How many items to skip");
    let entry = number("Index of the entry in the table");
    let entries = json!({"type":"array","items":{"type":"integer","minimum":0},"minItems":1,"description":"Indices of entries. Groups include what is in them"});
    let offsets = list(
        "For pointers: hexadecimal offsets in the order in which they are followed, the last one leading to the value",
    );
    let length = json!({"type":"integer","minimum":1,"description":"Characters of a text"});
    let class =
        text("Class with its namespace, such as Game.Player. Nested classes as Outer+Inner");
    let whole_script = text("Whole script with [ENABLE] and [DISABLE]");
    let tool = |name, effect, about, arguments, required| Definition {
        name,
        effect,
        about,
        arguments,
        required,
    };
    vec![
        tool(
            "list_games",
            Read,
            "List the running games that can be opened.",
            json!({}),
            &[],
        ),
        tool(
            "connect",
            Read,
            "Open a game by the pid from list_games. Forgets the previous scan and keeps the table.",
            json!({"pid":{"type":"integer","minimum":1}}),
            &["pid"],
        ),
        tool(
            "status",
            Read,
            "Show the open game, the current scan, an active watch, the open table, active scripts, frozen entries, the speed, and messages of scripts since the last call.",
            json!({}),
            &[],
        ),
        tool(
            "list_modules",
            Read,
            "List the program files and libraries of the game with their addresses.",
            json!({"filter":text("Part of a name, such as .exe"),"offset":offset}),
            &[],
        ),
        tool(
            "first_scan",
            Read,
            "Search the memory of the game for a value and start a new scan. With value: that number or text; decimal numbers also match values that are displayed rounded. With value and max: everything between them. Without value: remember everything, for values that the game shows only as a bar. This can take some seconds.",
            json!({"kind":kind,"value":text("Decimal number or text"),"max":text("Upper end of a range"),
                "limit_mib":{"type":"integer","minimum":1,"maximum":4096,"description":"Memory to remember without a value, 512 if missing. Raise it when the answer reports skipped_bytes"},
                "every_byte":flag("Also find numbers at odd addresses. Slower")}),
            &["kind"],
        ),
        tool(
            "next_scan",
            Read,
            "Keep only the results of the last scan that pass the filter now. exact and between need value, between also max. The others compare with the previous scan.",
            json!({"filter":{"type":"string","enum":["exact","between","changed","unchanged","increased","decreased"]},"value":text("Decimal number or text"),"max":text("Upper end of a range")}),
            &["filter"],
        ),
        tool(
            "undo_scan",
            Read,
            "Return to the results before the last first_scan or next_scan. Works once.",
            json!({}),
            &[],
        ),
        tool(
            "scan_results",
            Read,
            "Show more results of the last scan, with the values it found.",
            json!({"offset":offset}),
            &[],
        ),
        tool(
            "group_scan",
            Read,
            "Find several values that are near each other, in Cheat Engine's group syntax: 4:100 F:1.5 W:8 is a 4-byte 100, a float 1.5 and 8 bytes to skip, in this order. 2R:1-50 is a range, 4:* any value. Keeps its own results, apart from first_scan.",
            json!({"group":text("Such as 4:100 4:200 F:1.5"),"refine":flag("Search only the previous results of group_scan")}),
            &["group"],
        ),
        tool(
            "find_bytes",
            Read,
            "Find a byte pattern in one module or in all memory, for example to see whether a signature is unique. Does not replace the current scan.",
            json!({"pattern":text("Hexadecimal bytes with ?? for any byte, such as 48 8B ?? 10"),"module":text("Module name, such as game.exe. All memory if missing")}),
            &["pattern"],
        ),
        tool(
            "read_memory",
            Read,
            "Read consecutive values, or bytes when kind is missing.",
            json!({"address":address,"kind":kind,"count":{"type":"integer","minimum":1,"maximum":256,"description":"How many values or bytes, 16 if missing. For a text its characters"}}),
            &["address"],
        ),
        tool(
            "read_structure",
            Read,
            "Show the memory of a structure in steps of 4 bytes, each as integer, as float where plausible, and with the target where it is a pointer.",
            json!({"address":address,"size":{"type":"integer","minimum":4,"maximum":1024,"description":"Bytes, 256 if missing"}}),
            &["address"],
        ),
        tool(
            "disassemble",
            Read,
            "Show the machine code from an address on.",
            json!({"address":address,"count":{"type":"integer","minimum":1,"maximum":200,"description":"How many instructions, 20 if missing"}}),
            &["address"],
        ),
        tool(
            "start_watch",
            Read,
            "Record which instructions write to an address, or use it at all. Then ask the user to change the value in the game and call watch_results. This changes nothing in the game, but it pauses its threads for a moment and uses their debug registers: the game is slower while a watch is active, and games with protection against debuggers may close.",
            json!({"address":address,"access":{"type":"string","enum":["write","access"]},"size":{"type":"integer","enum":[1,2,4,8],"description":"Size of the value in bytes"}}),
            &["address", "access", "size"],
        ),
        tool(
            "start_instruction_watch",
            Read,
            "Record every address that one instruction uses. Affects the game like start_watch. If watch_results then shows several, the code is shared, for example by player and enemies: use compare_groups to tell them apart.",
            json!({"address":address}),
            &["address"],
        ),
        tool(
            "watch_results",
            Read,
            "Show what start_watch or start_instruction_watch recorded, with the registers of the last use, then stop the watch.",
            json!({"keep_watching":flag("Leave the watch active")}),
            &[],
        ),
        tool(
            "set_breakpoints",
            Game,
            "Start the debugger: the whole game pauses when it reaches one of these instructions. Replaces earlier breakpoints. Leave the list empty to only use debugger_run with pause. Then ask the user to do what runs the instruction, and call debugger_state. If the game is paused for 2 minutes without a call, it goes on and the debugger ends. Games with protection against debuggers may close. Watches, scripts, Lua, the speed and the classes of Unity games are not available until stop_debugger.",
            json!({"addresses":{"type":"array","items":{"type":"string"},"maxItems":3,"description":"Up to 3 addresses of instructions, such as game.exe+1A2B"}}),
            &["addresses"],
        ),
        tool(
            "debugger_state",
            Game,
            "Show whether the game is paused, and then where, with the next instructions, the registers and the stack. return_address marks where a function returns to, so these show who called it.",
            json!({"wait_seconds":{"type":"integer","minimum":0,"maximum":30,"description":"How long to wait for a pause, 0 if missing"}}),
            &[],
        ),
        tool(
            "debugger_run",
            Game,
            "Move the paused game on. into runs one instruction, over also a called function as a whole, out runs until the current function returns, to runs until an address, continue until the next breakpoint. pause stops a running game anywhere. into and over list each instruction with the registers that it changed.",
            json!({"action":{"type":"string","enum":["into","over","out","to","continue","pause"]},"address":text("Only for to: where to stop"),"count":{"type":"integer","minimum":1,"maximum":100,"description":"Only for into and over: how many steps, 1 if missing. A breakpoint ends them early"}}),
            &["action"],
        ),
        tool(
            "set_register",
            Game,
            "Change a register of the paused thread, for example to test what a value does. A wrong one can crash the game.",
            json!({"register":text("Such as rax, r8, rip or flags, in 32-bit code eax or eip"),"value":text("Hexadecimal number")}),
            &["register", "value"],
        ),
        tool(
            "stop_debugger",
            Read,
            "Remove the breakpoints, let the game go on and end the debugger.",
            json!({}),
            &[],
        ),
        tool(
            "compare_groups",
            Read,
            "Find fields that tell two groups of structures apart, such as the player and the enemies. Give the start of each structure, for example the base values from watch_results. The hint of a result is code to compare the field in a script.",
            json!({"group1":list("Addresses of the structures of one side"),"group2":list("Addresses of the structures of the other side"),
                "size":{"type":"integer","minimum":1,"maximum":16384,"description":"Bytes to compare, 1024 if missing"},"follow_pointers":flag("Also compare what pointers in the structures lead to")}),
            &["group1", "group2"],
        ),
        tool(
            "pointer_scan",
            Read,
            "Find pointer paths that start in a module and lead to an address, for values that should be found again after a restart. This can take a minute. To be sure of a path, restart the game, find the value again and call pointer_rescan.",
            json!({"address":address,"max_depth":{"type":"integer","minimum":1,"maximum":7,"description":"4 if missing"},"max_offset":{"type":"integer","minimum":0,"maximum":1048576,"description":"4096 if missing"}}),
            &["address"],
        ),
        tool(
            "pointer_rescan",
            Read,
            "Keep only the paths of the last pointer_scan that lead to this address now. Works after a restart of the game.",
            json!({"address":address}),
            &["address"],
        ),
        tool(
            "injection_template",
            Read,
            "Create a complete Auto Assembler script that redirects the instruction at an address to code of your own and restores it when disabled. Edit the part after the comment that marks your code.",
            json!({"address":address,"kind":{"type":"string","enum":["aob","code"],"description":"aob, the default, finds the place by its bytes and often survives game updates. code uses the fixed address."}}),
            &["address"],
        ),
        tool(
            "check_script",
            Read,
            "Assemble an Auto Assembler script without writing anything, and show what it would write. Scripts with Lua cannot be checked. Success does not mean that the script has the desired effect.",
            json!({"script":whole_script,"enable":flag("false checks the [DISABLE] part. While the script is not active, that part may fail to find its symbols")}),
            &["script"],
        ),
        tool(
            "open_table",
            Table,
            "Open an existing .CT table to read or extend it. Runs nothing.",
            json!({"path":text("Path of the .CT file")}),
            &["path"],
        ),
        tool(
            "read_table",
            Read,
            "List the entries of the open table, or show one entry with its script or its current value and the names of its possible values, or show the comments of the author. Comments often explain how to use the table, so read them first in a table by others.",
            json!({"entry":entry,"comments":flag("Show the comments instead"),"offset":number("Entries, possible values, or characters of the script or comments to skip")}),
            &[],
        ),
        tool(
            "compare_tables",
            Read,
            "Show the differences between two .CT files.",
            json!({"before":text("Path of the older .CT file"),"after":text("Path of the newer .CT file")}),
            &["before", "after"],
        ),
        tool(
            "repair_table",
            Table,
            "For a table made for another version of the game: find where the code of its scripts and the start of its pointers are now. Load a saved game first. Shows a report and changes the open table only if apply says so.",
            json!({"apply":{"type":"string","enum":["nothing","found","found_and_likely"],"description":"nothing if missing. likely results are guesses among several places"},"program":text("Path of the game's .exe or .dll file to search instead of the open game. Then pointers are not searched"),"offset":offset}),
            &[],
        ),
        tool(
            "add_address",
            Table,
            "Add a value to the table. If a game is open, it must be readable there. Creates a table if none is open.",
            json!({"name":text("Description shown in the table"),"address":address,"kind":kind,"offsets":offsets,"length":length}),
            &["name", "address", "kind"],
        ),
        tool(
            "add_pointer",
            Table,
            "Add a path of pointer_scan or pointer_rescan to the table.",
            json!({"index":number("Index of the path"),"name":text("Description shown in the table"),"kind":kind,"length":length}),
            &["index", "name", "kind"],
        ),
        tool(
            "add_script",
            Table,
            "Add an Auto Assembler script to the table. Creates a table if none is open. Check it first with check_script.",
            json!({"name":text("Description shown in the table"),"script":whole_script}),
            &["name", "script"],
        ),
        tool(
            "edit_entry",
            Table,
            "Change parts of an entry. What is missing stays as it is.",
            json!({"entry":entry,"name":text("New description"),"script":text("New whole script, for script entries"),"address":text("New start address, such as game.exe+1A2B"),"kind":kind,"offsets":offsets,"length":length,
                "hotkeys":{"type":"array","description":"Replaces all hotkeys. An empty list removes them","items":{"type":"object","additionalProperties":false,"required":["keys","action"],"properties":{
                    "keys":{"type":"array","items":{"type":"integer","minimum":1,"maximum":255},"minItems":1,"maxItems":5,"description":"Windows virtual key codes pressed together, such as 112 for F1"},
                    "action":{"type":"string","enum":ACTIONS},"value":text("For the actions that need a value")}}}}),
            &["entry"],
        ),
        tool(
            "group_entries",
            Table,
            "Put entries into a new group. The indices of entries change: call read_table again.",
            json!({"entries":entries,"name":text("Name of the group")}),
            &["entries", "name"],
        ),
        tool(
            "move_entries",
            Table,
            "Move entries to the end of a group, or of the table if group is missing. The indices of entries change: call read_table again.",
            json!({"entries":entries,"group":number("Index of the group")}),
            &["entries"],
        ),
        tool(
            "delete_entries",
            Table,
            "Delete entries with everything in them from the open table. The file does not change. The indices of entries change: call read_table again.",
            json!({"entries":entries}),
            &["entries"],
        ),
        tool(
            "table_lua",
            Table,
            "Show the Lua script of the table itself with the names and first lines of its tabs, or replace it. A script with tabs cannot be replaced. An empty text removes it. Cheat Star runs it when a script of the table that needs Lua is activated.",
            json!({"script":text("New Lua script"),"offset":number("Characters to skip when reading")}),
            &[],
        ),
        tool(
            "save_table",
            Table,
            "Save the table to a new .CT file. Existing files are never overwritten. In the window this is a copy: the user still sees the table as unsaved there.",
            json!({"path":text("Path of the new .CT file")}),
            &["path"],
        ),
        tool(
            "write_value",
            Game,
            "Write a value once, to an entry of the table or to an address with kind.",
            json!({"value":text("Decimal number or text"),"entry":entry,"address":address,"kind":kind}),
            &["value"],
        ),
        tool(
            "freeze",
            Game,
            "Keep an entry of the table at a value until unfreeze.",
            json!({"entry":entry,"value":text("The current value if missing")}),
            &["entry"],
        ),
        tool(
            "unfreeze",
            Game,
            "Stop keeping an entry at its value, or all entries.",
            json!({"entry":entry}),
            &[],
        ),
        tool(
            "activate_script",
            Game,
            "Run the [ENABLE] part of a script entry in the game. Ask the user to save the game first, and afterwards what they see. Refuses if the game has other code than the script expects.",
            json!({"entry":entry,"despite_different_code":flag("Activate although the game's code differs. This can crash the game: ask the user first")}),
            &["entry"],
        ),
        tool(
            "deactivate_script",
            Game,
            "Run the [DISABLE] part of an active script.",
            json!({"entry":entry}),
            &["entry"],
        ),
        tool(
            "run_lua",
            Game,
            "Run Lua code with Cheat Engine's functions once, such as print(readInteger('game.exe+10')). Every call starts afresh and does not see the open table. Nothing undoes what the code changes: for changes that should be undone, activate a script.",
            json!({"code":text("Lua code. print shows results")}),
            &["code"],
        ),
        tool(
            "set_speed",
            Game,
            "Change how fast the game runs. Only Windows games.",
            json!({"speed":{"type":"number","minimum":0,"maximum":1000,"description":"1 is normal"}}),
            &["speed"],
        ),
        tool(
            "list_classes",
            Game,
            "For Unity games (Mono and IL2CPP): list the classes of the game's own code. The first call starts a helper thread in the game. Usually much faster than scanning for values.",
            json!({"filter":text("Part of a class name, such as player"),"assembly":text("Another library, such as UnityEngine.CoreModule"),"offset":offset}),
            &[],
        ),
        tool(
            "read_class",
            Game,
            "Show fields and methods of a class, with the values of static fields, and of the others if object is given.",
            json!({"class":class,"object":text("Address of an object of this class"),"filter":text("Part of the name of a field or method, such as health"),"offset":number("Fields and methods to skip")}),
            &["class"],
        ),
        tool(
            "find_objects",
            Game,
            "Find the objects of exactly this class. Some may be no longer in use.",
            json!({"class":class,"offset":offset}),
            &["class"],
        ),
        tool(
            "method_code",
            Game,
            "Show where the machine code of a method is, and the code. Scripts can use Class:Method as an address, which also works after a restart.",
            json!({"class":class,"method":text("Name of the method"),"count":{"type":"integer","minimum":1,"maximum":200,"description":"How many instructions, 20 if missing"}}),
            &["class", "method"],
        ),
    ]
}

/// In the order of Cheat Engine's action codes.
pub(super) const ACTIONS: [&str; 8] = [
    "toggle",
    "toggle_allow_increase",
    "toggle_allow_decrease",
    "activate",
    "deactivate",
    "set_value",
    "increase_value",
    "decrease_value",
];
