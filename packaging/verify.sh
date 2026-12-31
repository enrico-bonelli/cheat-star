#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
dest=$(realpath "${1:-dist}")
version=${2:-$(awk -F '"' '/^version =/ {print $2; exit}' Cargo.toml)}
image=$dest/Cheat_Star-$version-x86_64.AppImage
archive=$dest/cheat-star-$version-source.tar.gz
(cd "$dest" && sha256sum --check SHA256SUMS)
testdir=$(mktemp -d)
trap 'rm -rf -- "$testdir"' EXIT
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
export HOME=$testdir XDG_DATA_HOME="$testdir/data space" XDG_CONFIG_HOME="$testdir/config"
unset DISPLAY WAYLAND_DISPLAY
tar -C "$testdir" -xzf "$archive"
src=$testdir/cheat-star-$version
cmp LICENSE "$src/LICENSE"
cmp GUIDE.md "$src/GUIDE.md"
cmp COMPATIBILITY.md "$src/COMPATIBILITY.md"
cmp COMPATIBILITY-IT.md "$src/COMPATIBILITY-IT.md"
cmp packaging/desktop-check.sh "$src/packaging/desktop-check.sh"
for file in x11-check.sh x11-keys.py portal-check.sh chooser.py windows-check.sh matrix.py; do
    cmp "packaging/$file" "$src/packaging/$file"
done
for file in group.xml bytes.xml bytes.json cooperative.xml layout.xml records.xml score.c; do
    cmp "tests/fixtures/$file" "$src/tests/fixtures/$file"
done
cmp GUIDA.md "$src/GUIDA.md"
cmp packaging/check.sh "$src/packaging/check.sh"
cmp packaging/roadmap.py "$src/packaging/roadmap.py"
cmp Cargo.lock "$src/Cargo.lock"
cmp tests/lua_matrix.rs "$src/tests/lua_matrix.rs"
cmp tests/lua_local_memory.rs "$src/tests/lua_local_memory.rs"
cmp examples/local_memory.rs "$src/examples/local_memory.rs"
cmp tests/table_tabs.rs "$src/tests/table_tabs.rs"
cmp tests/linux_child.rs "$src/tests/linux_child.rs"
cmp tests/fixtures/scan_target.rs "$src/tests/fixtures/scan_target.rs"
for file in \
    crates/cheat-star-ptrace/Cargo.toml \
    crates/cheat-star-ptrace/src/lib.rs \
    crates/cheat-star-ptrace/src/sys.rs \
    src/lua/runtime/custom_aa.rs \
    src/desktop/scripts.rs \
    tests/lua_api_parity.rs; do
    cmp "$file" "$src/$file"
done
cargo metadata --offline --locked --no-deps --format-version 1 --manifest-path "$src/Cargo.toml" >/dev/null
(
    cd "$testdir"
    "$image" --appimage-extract 'usr/bin/*' >/dev/null
    "$image" --appimage-extract 'usr/share/doc/cheat-star/GUIDA.md' >/dev/null
    cmp "$src/GUIDA.md" squashfs-root/usr/share/doc/cheat-star/GUIDA.md
    test -x squashfs-root/usr/bin/cheat-star
    test ! -e squashfs-root/usr/bin/cheat-star-fixture
)
cmp src/cli.rs "$src/src/cli.rs"
cmp src/desktop.rs "$src/src/desktop.rs"
cmp tests/lua_mixed.rs "$src/tests/lua_mixed.rs"
cmp tests/lua_local_data.rs "$src/tests/lua_local_data.rs"
cmp tests/fixtures/local-data.xml "$src/tests/fixtures/local-data.xml"
cmp tests/fixtures/lifecycle.xml "$src/tests/fixtures/lifecycle.xml"
cmp src/lua/lifecycle.lua "$src/src/lua/lifecycle.lua"
cmp src/lua/mono.lua "$src/src/lua/mono.lua"
cmp tests/fixtures/mono.cs "$src/tests/fixtures/mono.cs"
cmp src/lua/virtual.lua "$src/src/lua/virtual.lua"
cmp src/lua/custom.lua "$src/src/lua/custom.lua"
cmp src/lua/streams.lua "$src/src/lua/streams.lua"
cmp src/lua/api.lua "$src/src/lua/api.lua"
cmp src/lua/search.lua "$src/src/lua/search.lua"
cmp src/lua/list.lua "$src/src/lua/list.lua"
cmp src/lua/types.lua "$src/src/lua/types.lua"
cmp src/lua/dropdowns.lua "$src/src/lua/dropdowns.lua"
cmp src/lua/addresses.lua "$src/src/lua/addresses.lua"
cmp src/lua/hotkeys.lua "$src/src/lua/hotkeys.lua"
cmp src/lua/timers.lua "$src/src/lua/timers.lua"
[[ $(find "$src" -iname '*.ct') == "$src/examples/tour.CT" ]]
cat > "$testdir/tabs.CT" <<'XML'
<CheatTable><LuaScript>
<LuaScriptEntry Name="first">local a=1
value=42
return</LuaScriptEntry>
<LuaScriptEntry Name="second">assert(a==nil)
print(value)</LuaScriptEntry>
</LuaScript></CheatTable>
XML
cp "$src/examples/tour.CT" "$testdir/tour copy.CT"
run() { "$image" --appimage-extract-and-run "$@"; }
[[ $(run --version) == "Cheat Star $version" ]]
run --capabilities "$src/tests/fixtures/bytes.xml" |
    python3 -c 'import json,sys; assert [e["capability"]["status"] for e in json.load(sys.stdin)["entries"]] == ["image","image"]'
if run --cooperative "$src/tests/fixtures/cooperative.xml" 8 score 40 2 2>/dev/null; then exit 1; else test "$?" -eq 2; fi
run --capabilities "$src/tests/fixtures/layout.xml" --memory "$src/tests/fixtures/bytes.json" |
    python3 -c 'import json,sys; m=json.load(sys.stdin); assert not m["executed"] and all(e["image_simulation"]["status"]=="prepared" and e["image_read"]["status"]=="blocked" for e in m["entries"])'
run --session --image "$src/tests/fixtures/bytes.json" >"$testdir/session.jsonl" <<'JSON'
{"op":"first","kind":"I32","value":"40"}
{"op":"next","filter":"unchanged"}
{"op":"add","row":0,"name":"Score"}
{"op":"watch","entry":0}
{"op":"disconnect"}
{"op":"watch","entry":0}
JSON
python3 - "$testdir/session.jsonl" <<'PYTHON'
import json,sys
first,second,added,watch,end,stale=map(json.loads,open(sys.argv[1]))
assert first["rows"]==second["rows"] and first["count"]==1
assert added["entry"]==0 and watch==dict(context="image",address=4100,value="40",editable="40")
assert end["context"]=="disconnected" and "error" in stale
PYTHON
run --check-lua "$testdir/tabs.CT" | python3 -c 'import json,sys; assert json.load(sys.stdin)["table_chunks"]==2'
run --run-lua "$testdir/tabs.CT" | python3 -c 'import json,sys; r=json.load(sys.stdin); assert r["chunks"]==2 and r["output"]==["42"]'
run --check-table "$testdir/tour copy.CT" | grep -Fx 'Entries: 5'
run --check-table "$testdir/tour copy.CT" | grep -Fx 'Lua literal calls: 2'
run --check-table "$testdir/tour copy.CT" | grep -Fx 'Graph targets: 3'
cmp examples/tour.CT "$testdir/tour copy.CT"
cmp examples/tour.json "$src/examples/tour.json"
run --run-lua "$testdir/tour copy.CT" --memory "$src/examples/tour.json" |
    python3 -c 'import json,sys; assert json.load(sys.stdin)["output"] == ["Energy\t100","Movement speed\t1.5"]'
run --run-lua "$testdir/tour copy.CT" --advance-ms 250 --memory "$src/examples/tour.json" |
    python3 -c 'import json,sys; r=json.load(sys.stdin); assert r["timers"]=={"elapsed_ms":250,"callbacks":1} and r["output"][-1]=="250\tEnergy sample\t100"'
run --run-lua "$testdir/tour copy.CT" --memory "$src/examples/tour.json" --advance-ms 500 |
    python3 -c 'import json,sys; r=json.load(sys.stdin); assert r["timers"]=={"elapsed_ms":500,"callbacks":2} and r["output"][-1]=="500\tMovement speed\t3FC00000\t1.5"'
run --run-lua "$testdir/tour copy.CT" --memory "$src/examples/tour.json" --advance-ms 750 |
    python3 -c 'import json,sys; r=json.load(sys.stdin); assert r["timers"]=={"elapsed_ms":750,"callbacks":3} and r["output"][-1]=="750\tNova\t100\tFull"'
run --run-lua "$testdir/tour copy.CT" --simulate-writes --memory "$src/examples/tour.json" --advance-ms 1000 |
    python3 -c 'import json,sys; r=json.load(sys.stdin); assert r["writes"]=={"operations":1,"bytes":2} and r["output"][-1]=="1000\t64 00 00 00\t676"'
run --run-lua "$testdir/tour copy.CT" --memory "$src/examples/tour.json" --advance-ms 1000 |
    python3 -c 'import json,sys; r=json.load(sys.stdin); assert "writes" not in r and r["timers"]["callbacks"]==3 and r["output"][0]=="Energy\t100"'
run --run-lua "$testdir/tour copy.CT" --memory "$src/examples/tour.json" --advance-ms 1250 |
    python3 -c 'import json,sys; r=json.load(sys.stdin); assert r["timers"]=={"elapsed_ms":1250,"callbacks":4} and r["output"][-1]=="1250\tNova\t5" and "writes" not in r'
run --run-lua "$testdir/tour copy.CT" --memory "$src/examples/tour.json" --advance-ms 1500 |
    python3 -c 'import json,sys; r=json.load(sys.stdin); assert r["timers"]=={"elapsed_ms":1500,"callbacks":5} and r["output"][-1]=="1500\t00001400\tNova" and "writes" not in r'
run --run-lua "$testdir/tour copy.CT" --memory "$src/examples/tour.json" --advance-ms 1750 |
    python3 -c 'import json,sys; r=json.load(sys.stdin); assert r["timers"]=={"elapsed_ms":1750,"callbacks":6} and r["output"][-1]=="1750\t1.5\t12\t6\t00001" and "writes" not in r'
run --run-lua "$testdir/tour copy.CT" --memory "$src/examples/tour.json" --advance-ms 1750 --simulate-writes |
    python3 -c 'import json,sys; r=json.load(sys.stdin); assert r["timers"]["callbacks"]==7 and r["output"][-1]=="1750\t1.5\t12\t6\t01010" and r["writes"]=={"operations":1,"bytes":2}'
if run --run-lua "$testdir/tour copy.CT" --simulate-writes 2>/dev/null; then exit 1; else [[ $? == 2 ]]; fi
if run --run-lua "$testdir/tour copy.CT" --memory "$src/examples/tour.json" --simulate-writes --simulate-writes 2>/dev/null; then exit 1; else [[ $? == 2 ]]; fi
cmp examples/tour.CT "$testdir/tour copy.CT"
cmp examples/tour.json "$src/examples/tour.json"
if run --run-lua "$testdir/tour copy.CT" --advance-ms -1 2>/dev/null; then exit 1; else [[ $? == 2 ]]; fi
if run --run-lua "$testdir/tour copy.CT" --advance-ms 1 --advance-ms 2 2>/dev/null; then exit 1; else [[ $? == 2 ]]; fi
if run --run-lua "$testdir/tour copy.CT" --memory "$src/examples/tour.CT" 2>/dev/null; then exit 1; fi
if run --run-lua "$testdir/tour copy.CT" --memory 2>/dev/null; then exit 1; else [[ $? == 2 ]]; fi
cat > "$testdir/lua.CT" <<'XML'
<CheatTable><CheatEntries>
<CheatEntry><ID>7</ID><Description>"Demo"</Description><AssemblerScript>[ENABLE]
{$lua}
assert(memrec == AddressList[0])
print(_VERSION, memrec.Description)
registerSymbol('Example', 123)
[DISABLE]
{$lua}
assert(getAddress('Example') == 123)
unregisterSymbol('Example')
</AssemblerScript></CheatEntry></CheatEntries>
<LuaScript>assert(os==nil and io==nil and require==nil)</LuaScript></CheatTable>
XML
cat > "$testdir/audit.CT" <<'XML'
<CheatTable><LuaScript>error("audit must never run this")
WriteInteger(123,ReadInteger(123))
unresolvedExample()
</LuaScript></CheatTable>
XML
run --audit-lua "$testdir/audit.CT" |
    python3 -c 'import json,sys; r=json.load(sys.stdin); assert r["unresolved_calls"]==1 and {g["name"]:g["availability"] for g in r["globals"]}=={"error":"offline","WriteInteger":"simulation","ReadInteger":"memory","unresolvedExample":"unresolved"}'
run --audit-lua "$testdir/tour copy.CT" "$testdir/audit.CT" |
    python3 -c 'import json,sys; r=json.load(sys.stdin); assert r["calls"]==38 and r["unresolved_calls"]==1 and r["unresolved"][0]["first_table"]==1'
cat > "$testdir/virtual.CT" <<'XML'
<CheatTable><LuaScript>
local f=createForm(false)
local b=createButton(f)
b.OnClick=function() writeToClipboard(inputQuery("Example","Text","") or "cancelled") end
local timer=createTimer(f)
timer.Interval=5
timer.OnTimer=function() b.doClick() print(readFromClipboard()) f.destroy() end
</LuaScript></CheatTable>
XML
echo '{"dialogs":[{"input":"reply"}]}' > "$testdir/replies.json"
run --audit-lua "$testdir/virtual.CT" |
    python3 -c 'import json,sys; r=json.load(sys.stdin); assert r["virtual_calls"]==5 and r["unresolved_calls"]==0'
run --run-lua "$testdir/virtual.CT" --advance-ms 10 |
    python3 -c 'import json,sys; r=json.load(sys.stdin); assert r["output"]==["cancelled"] and r["timers"]["callbacks"]==1'
run --run-lua "$testdir/virtual.CT" --advance-ms 10 --responses "$testdir/replies.json" |
    python3 -c 'import json,sys; r=json.load(sys.stdin); assert r["output"]==["reply"] and r["virtual_ui"]=={"components":2,"events":1,"dialogs":1,"clipboard_writes":1}'
cat > "$testdir/keys.CT" <<'XML'
<CheatTable><LuaScript>
createHotkey(function() print("pressed",getTickCount()) end,VK_F5)
createTimer(10,function() print(isKeyPressed(VK_F5)) end)
</LuaScript></CheatTable>
XML
echo '{"keys":[{"at_ms":5,"key":116,"down":true},{"at_ms":10,"key":116,"down":false}]}' > "$testdir/keys.json"
run --audit-lua "$testdir/keys.CT" |
    python3 -c 'import json,sys; r=json.load(sys.stdin); assert r["virtual_calls"]==2 and r["unresolved_calls"]==0'
run --run-lua "$testdir/keys.CT" --advance-ms 10 --responses "$testdir/keys.json" |
    python3 -c 'import json,sys; r=json.load(sys.stdin); assert r["output"]==["pressed\t5","false"] and r["keyboard"]=={"created":1,"callbacks":1,"transitions":2,"suppressed":0}'
cat > "$testdir/duplicate.CT" <<'XML'
<CheatTable><CheatEntries>
<CheatEntry><ID>41</ID><Description>"Other"</Description></CheatEntry>
<CheatEntry><ID>41</ID><Description>"Selected"</Description>
<Hotkeys><Hotkey><ID>0</ID><Keys><Key>116</Key></Keys><Action>Activate</Action></Hotkey></Hotkeys>
<AssemblerScript>[ENABLE]
{$lua}
print(memrec.Description)
</AssemblerScript></CheatEntry>
</CheatEntries></CheatTable>
XML
run --check-hotkeys "$testdir/duplicate.CT" |
    python3 -c 'import json,sys; r=json.load(sys.stdin); assert r["prepared"]==r["ambiguous_bindings"]==1 and r["owners"][0]["selector"]=="41@1"'
if run --run-lua "$testdir/duplicate.CT" --allow-hotkey 41 2>/dev/null; then exit 1; else [[ $? == 1 ]]; fi
run --run-lua "$testdir/duplicate.CT" --allow-hotkey 41@1 --advance-ms 10 --responses "$testdir/keys.json" |
    python3 -c 'import json,sys; r=json.load(sys.stdin); assert r["output"]==["Selected"] and r["dependencies"][0]["record_entry"]==1'
python3 "$src/packaging/roadmap.py" --binary "$image" --appimage "$testdir/duplicate.CT" |
    python3 -c 'import json,sys; r=json.load(sys.stdin); assert r["totals"]["prepared"]==r["totals"]["duplicate_id_bindings"]==1'
cat > "$testdir/blocked.CT" <<'XML'
<CheatTable><CheatEntries>
<CheatEntry><ID>41</ID><Hotkeys><Hotkey><Action>Activate</Action><Keys><Key>65</Key></Keys></Hotkey></Hotkeys>
<AssemblerScript>[ENABLE]
aobscanmodule(Example,fictional.bin,01 02 ??)
</AssemblerScript></CheatEntry>
<CheatEntry><ID>41</ID><Hotkeys><Hotkey><Action>Activate</Action><Keys><Key>66</Key></Keys></Hotkey></Hotkeys>
<AssemblerScript>[ENABLE]
{$lua}
error('unexpected block')
{$asm}
alloc(Sample,8)
opaqueOp ignored
</AssemblerScript></CheatEntry>
</CheatEntries><LuaScript>error('unexpected initializer')</LuaScript></CheatTable>
XML
run --check-mixed "$testdir/blocked.CT" > "$testdir/mixed.json"
python3 - "$testdir/mixed.json" <<'PYTHON'
import json, sys
with open(sys.argv[1]) as f:
    report = json.load(f)
assert report["partial_records"] == 1 and report["prepared_records"] == 0
row, = report["records"]
assert row["selector"] == "41@1" and row["preflight"]["status"] == "aa_rejected"
review = row["allocation_review"]
assert review["first_declaration_valid"] and review["class"] == "opaque"
assert review["next_blocker"] == row["static_finding"]
assert review["locals"] == [dict(line=5, bytes=8, dealloc_line=None, data_end=None)]
assert row["static_finding"] == dict(phase="Enable", line=6, operation="opaqueop", code="unsupported")
assert row["preflight"]["finding"] == dict(phase="Enable", line=5, operation="alloc", code="unsupported")
PYTHON
run --check-hotkeys "$testdir/blocked.CT" > "$testdir/blocked.json"
python3 - "$testdir/blocked.json" <<'PYTHON'
import json, sys
with open(sys.argv[1]) as f:
    r = json.load(f)
assert r["prepared"] == 0 and r["aa_blockers"] == {"aobscanmodule":1, "alloc":1}
assert [(o["aa_blocker"]["line"],o["aa_blocker"]["lua_blocks"]) for o in r["owners"]] == [(2,0),(5,1)]
PYTHON
if run --run-lua "$testdir/blocked.CT" --allow-hotkey 41@1 2>"$testdir/rejected"; then exit 1; else [[ $? == 1 ]]; fi
grep -Fq 'Record #41@1: Auto Assembler Enable line 5: unsupported (alloc)' "$testdir/rejected"
python3 "$src/packaging/roadmap.py" --binary "$image" --appimage "$testdir/blocked.CT" "$testdir/duplicate.CT" |
    python3 -c '
import json, sys
r = json.load(sys.stdin)
assert r["aa_blockers"] == {"alloc":1, "aobscanmodule":1} and r["totals"]["prepared"] == 1
assert r["tables"][0]["blocked"][1]["aa_blocker"]["selector"] == "41@1"
assert r["tables"][0]["mixed_check"]["records"][0]["selector"] == "41@1"
assert r["mixed_summary"]["partial_first_aa_rejections"] == {"alloc":1}
assert r["mixed_summary"]["partial_rejected_earlier"] == 1
review = r["mixed_summary"]["allocations"]
assert review["classes"] == {"opaque":1} and review["next_blockers"] == {"opaqueop":1}
assert review["declared_bytes"] == 8 and review["explicit_releases"] == 0
'
cp "$src/tests/fixtures/local-data.xml" "$testdir/allocations.CT"
run --run-lua "$testdir/allocations.CT" 41 --local-data 41@0 |
    python3 -c 'import json,sys; assert json.load(sys.stdin)["output"] == ["1\t2"]'
if run --run-lua "$testdir/allocations.CT" 41 2>"$testdir/rejected"; then exit 1; else [[ $? == 1 ]]; fi
grep -q 'alloc' "$testdir/rejected"
if run --run-lua "$testdir/allocations.CT" 41 --local-data 41 --memory "$src/examples/tour.json" 2>"$testdir/rejected"; then exit 1; else [[ $? == 2 ]]; fi
grep -q -- '--local-data' "$testdir/rejected"
run --check-mixed "$testdir/allocations.CT" | python3 -c '
import json, sys
r = json.load(sys.stdin)
assert r["prepared_records"] == 0 and r["partial_records"] == 0
row, = r["records"]
assert row["preflight"]["finding"]["operation"] == "alloc"
assert "local_prepared_records" not in r and "local_preflight" not in row and "local_api" not in row
review = row["allocation_review"]
assert review["class"] == "data"
assert review["locals"] == [dict(line=2, bytes=8, dealloc_line=13, data_end=8)]
model = row["local_model"]
assert model["status"] == "ready" and model["declared_bytes"] == model["initialized_bytes"] == 8
assert model["integer_values"] == 2 and model["float_values"] == 0
assert model["exports"] == [dict(allocation_line=2, offset=0, register_line=4, unregister_line=12)]
assert review["next_blocker"]["operation"] == "label" and review["next_blocker"]["line"] == 3
'
sed "s/^print(.*/local =/" "$testdir/allocations.CT" > "$testdir/local-error.CT"
run --check-mixed "$testdir/local-error.CT" --local-data | python3 -c '
import json, sys
r = json.load(sys.stdin)
assert r["local_prepared_records"] == 0
row, = r["records"]
assert row["local_model"]["status"] == "ready"
assert row["preflight"]["finding"]["operation"] == "alloc"
check = row["local_preflight"]
assert check["status"] == "lua_error" and "local_api" not in row
assert check["finding"]["code"] == "syntax_error" and check["finding"]["line"] == 9
'
sed '/^Item: dd 1,2$/a Pool+2: db 0' "$testdir/allocations.CT" > "$testdir/overlap.CT"
python3 "$src/packaging/roadmap.py" --binary "$image" --appimage "$testdir/allocations.CT" "$testdir/overlap.CT" |
    python3 -c '
import json, sys
r = json.load(sys.stdin)
assert r["totals"]["mixed_prepared"] == 0
assert r["totals"]["mixed_local_prepared"] == r["totals"]["mixed_prepared_either"] == 1
assert r["mixed_summary"]["local_preflight"] == dict(checked=1, prepared_lua_blocks=1, statuses={"prepared":1}, lua_errors={})
first, second = [t["mixed_check"] for t in r["tables"]]
assert first["records"][0]["local_preflight"] == dict(status="prepared", requires_memory=False)
assert second["local_prepared_records"] == 0 and "local_preflight" not in second["records"][0]
assert "local_api" not in second["records"][0]
api = r["mixed_summary"]["local_api"]
assert api["records"] == api["with_calls"] == 1
assert api["calls"] == api["available_calls"] == 5
assert api["calls_by_mode"] == {"offline":2,"local_data":3}
assert api["globals_by_mode"]["local_data"] == {"readInteger":2, "readByte":1}
summary = r["mixed_summary"]["local_models"]
assert summary["ready"] == 1 and summary["candidates"] == 2 and summary["exports"] == 1
assert summary["rejections"] == {"overlapping_data": 1}
model = r["tables"][1]["mixed_check"]["records"][0]["local_model"]
assert model == dict(status="rejected", line=7, code="overlapping_data")
'
cat > "$testdir/local-api.CT" <<'XML'
<CheatTable><CheatEntries>
<CheatEntry><ID>41</ID><AssemblerScript>[ENABLE]
alloc(Pool,8)
registersymbol(Pool)
{$lua}
error('do not run')
ReadByte('Pool')
readString('Pool')
writeInteger('Pool',0)
anotherRoot()
missingHelper()
{$asm}
[DISABLE]
unregistersymbol(*)
dealloc(*)
</AssemblerScript></CheatEntry>
<CheatEntry><ID>41</ID><AssemblerScript>{$lua}
function anotherRoot() end
</AssemblerScript></CheatEntry>
</CheatEntries></CheatTable>
XML
python3 "$src/packaging/roadmap.py" --binary "$image" --appimage "$testdir/local-api.CT" |
    python3 -c '
import json, sys
r = json.load(sys.stdin)
summary = r["mixed_summary"]["local_api"]
assert summary["calls_by_mode"] == dict(offline=1, local_data=1, memory=1, simulation=1, unresolved=2)
assert summary["assigned_elsewhere"] == {"anotherRoot":1}
row, = r["tables"][0]["mixed_check"]["records"]
assert row["selector"] == "41@0"
api = row["local_api"]
assert api["calls"] == 6 and api["available_calls"] == 2
assert api["image_calls"] == api["simulation_calls"] == 1
assert api["unresolved_calls"] == 2 and api["assigned_calls"] == 0
'
cat > "$testdir/actions.CT" <<'XML'
<CheatTable><CheatEntries>
<CheatEntry><ID>9</ID><VariableType>4 Bytes</VariableType><Address>1100</Address>
<Hotkeys><Hotkey><ID>0</ID><Keys><Key>116</Key></Keys><Action>Set Value</Action><Value>123</Value></Hotkey></Hotkeys></CheatEntry>
<CheatEntry><ID>3</ID><AssemblerScript>define(Energy,"demo"+100)
[ENABLE]
assert(Energy,7B 00 00 00)
{$lua}
print(readInteger("Energy"))
{$asm}
[DISABLE]
assert(Energy,7? 00 ?? 00)
{$lua}
print("disabled")
</AssemblerScript>
<Hotkeys><Hotkey><ID>1</ID><Keys><Key>116</Key></Keys><Action>Activate</Action></Hotkey></Hotkeys></CheatEntry>
</CheatEntries></CheatTable>
XML
run --run-lua "$testdir/actions.CT" --allow-hotkey 3 --allow-hotkey 9 --memory "$src/examples/tour.json" --simulate-writes --responses "$testdir/keys.json" --advance-ms 10 |
    python3 -c 'import json,sys; r=json.load(sys.stdin); assert r["output"]==["123","disabled"] and r["keyboard"]["record_actions"]==2 and r["writes"]["bytes"]==4 and r["dependencies"][-1]["cleanup"]'
if run --run-lua "$testdir/actions.CT" --allow-hotkey 9 --memory "$src/examples/tour.json" 2>/dev/null; then exit 1; else [[ $? == 1 ]]; fi
if run --run-lua "$testdir/actions.CT" --allow-hotkey 3 --memory "$src/examples/tour.json" --responses "$testdir/keys.json" --advance-ms 10 2>"$testdir/mismatch"; then exit 1; else [[ $? == 1 ]]; fi
grep -q 'Pattern mismatch' "$testdir/mismatch"
if run --run-lua "$testdir/virtual.CT" --responses "$testdir/replies.json" 2>/dev/null; then exit 1; else [[ $? == 1 ]]; fi
run --check-lua "$testdir/lua.CT" | python3 -c 'import json,sys; r=json.load(sys.stdin); assert r["embedded_chunks"]==2 and not r["errors"]'
run --run-lua "$testdir/lua.CT" 7 | python3 -c 'import json,sys; r=json.load(sys.stdin); assert r=={"output":["Lua 5.3\tDemo"],"chunks":3,"symbols":{}}'
run --run-lua "$testdir/lua.CT" 7 --memory "$src/examples/tour.json" |
    python3 -c 'import json,sys; assert json.load(sys.stdin)["chunks"]==3'
if run --run-lua "$testdir/lua.CT" 99 2>/dev/null; then exit 1; fi
run --compare-tables examples/tour.CT "$testdir/tour copy.CT" |
    python3 -c 'import json,sys; assert json.load(sys.stdin) == {"changes": [], "unchanged": 5}'
if run --compare-tables examples/tour.CT "$testdir/missing.CT" 2>/dev/null; then exit 1; fi
cat > "$testdir/defines.CT" <<'XML'
<CheatTable><CheatEntries><CheatEntry><ID>15</ID>
<AssemblerScript>define(Stride,#16)
[ENABLE]
define(Energy,"demo"+Stride*10)
{$lua}
print(readInteger("Energy"))
{$asm}
[DISABLE]
{$lua}
assert(getAddressSafe("Energy")==nil and getAddress("Stride")==16)
</AssemblerScript></CheatEntry></CheatEntries></CheatTable>
XML
run --check-aa "$testdir/defines.CT" | python3 -c '
import json,sys
r=json.load(sys.stdin)["records"][0]
assert r["mixed"] and r["defines_only"] and r["definitions"][0]["number"]==16
'
run --run-lua "$testdir/defines.CT" 15 --memory "$src/examples/tour.json" |
    python3 -c 'import json,sys; assert json.load(sys.stdin)=={"chunks":2,"output":["100"],"symbols":{}}'
cat > "$testdir/cycles.CT" <<'XML'
<CheatTable><CheatEntries>
<CheatEntry><ID>1</ID><AssemblerScript>[ENABLE]
{$lua}
local child=AddressList[1]
child.OnActivate=function()
  createTimer(1,function() error('vetoed timer') end)
  createHotkey(function() error('vetoed key') end,VK_F1)
  return false
end
assert(not child.setActive(true))
keyDown(VK_F1)
child.OnActivate=nil
child.Active=true
createTimer(1,function()
  child.Active=false
  button.click()
  child.Active=true
  button.click()
end)
</AssemblerScript></CheatEntry>
<CheatEntry><ID>2</ID><AssemblerScript>[ENABLE]
{$lua}
generation=(generation or 0)+1
local n=generation
print('start',n)
button.OnClick=function() print('click',n) end
createTimer(2,function() print('tick',n,getTickCount()) end)
[DISABLE]
{$lua}
print('stop',generation)
</AssemblerScript></CheatEntry>
</CheatEntries><LuaScript>button=createButton(MainForm)</LuaScript></CheatTable>
XML
run --run-lua "$testdir/cycles.CT" 1 --allow-record 2 --advance-ms 4 > "$testdir/cycles.json"
python3 - "$testdir/cycles.json" <<'PYTHON'
import json, sys
with open(sys.argv[1]) as f:
    run = json.load(f)
assert run["output"] == ["start\t1", "stop\t1", "start\t2", "click\t2", "tick\t2\t3", "stop\t2"]
assert run["timers"] == {"elapsed_ms": 4, "callbacks": 2}
assert run["keyboard"]["callbacks"] == 0 and run["virtual_ui"]["events"] == 1
assert [(d["active"], d["cleanup"]) for d in run["dependencies"]] == [
    (True, False), (False, False), (True, False), (False, True)]
PYTHON
cat > "$testdir/cleanup-error.CT" <<'XML'
<CheatTable><CheatEntries>
<CheatEntry><ID>41</ID><AssemblerScript>[ENABLE]
{$lua}
AddressList[1].Active=true</AssemblerScript></CheatEntry>
<CheatEntry><ID>41</ID><AssemblerScript>[ENABLE]
{$lua}
print("active")
[DISABLE]
{$lua}
error("first problem")</AssemblerScript></CheatEntry>
</CheatEntries><LuaScript>
function onMemRecPostExecute(record,wanted,ok)
  if not ok then error("post failed") end
end
</LuaScript></CheatTable>
XML
if run --run-lua "$testdir/cleanup-error.CT" 41@0 --allow-record 41@1 2> "$testdir/cleanup.err"; then
    exit 1
else
    [[ $? == 1 ]]
fi
python3 - "$testdir/cleanup.err" <<'PYTHON'
from pathlib import Path
import sys
message = Path(sys.argv[1]).read_text()
for part in ("Cleanup Record #41@1 Disable", "Disable block at line 6", "first problem",
             "Also failed", "onMemRecPostExecute", "post failed"):
    assert part in message, (part, message)
    message = message.split(part, 1)[1]
PYTHON
cat > "$testdir/dependencies.CT" <<'XML'
<CheatTable><CheatEntries>
<CheatEntry><ID>7</ID><AssemblerScript>[ENABLE]
{$lua}
local dep = getMemoryRecordByID(8)
dep.OnActivate = function(record, before, state)
  assert(record == dep and state == record.Active)
  return true
end
dep.Active = true
assert(dep.Active and memrec.ID == 7)
[DISABLE]
{$lua}
print('root off')
</AssemblerScript></CheatEntry>
<CheatEntry><ID>8</ID><AssemblerScript>[ENABLE]
{$lua}
print(readInteger("demo+100"))
[DISABLE]
{$lua}
print('dependency off')
</AssemblerScript></CheatEntry>
</CheatEntries></CheatTable>
XML
if run --run-lua "$testdir/dependencies.CT" 7 --memory "$src/examples/tour.json" 2>"$testdir/error"; then exit 1; fi
grep -Fq 'not an allowed Lua dependency' "$testdir/error"
run --run-lua "$testdir/dependencies.CT" 7 --allow-record 8 --memory "$src/examples/tour.json" |
    python3 -c 'import json,sys; assert json.load(sys.stdin)=={"chunks":4,"output":["100","root off","dependency off"],"symbols":{},"dependencies":[{"caller_id":7,"record_id":8,"active":True,"cleanup":False},{"caller_id":None,"record_id":8,"active":False,"cleanup":True}]}'
if run --run-lua "$testdir/dependencies.CT" --allow-record 8 2>/dev/null; then exit 1; else [[ $? == 2 ]]; fi
cat > "$testdir/lookup.CT" <<'XML'
<CheatTable><LuaScript><![CDATA[
assert(errorOnLookupFailure(false))
assert(getAddress('absent')==0 and getAddressSafe('absent')==nil)
assert(not errorOnLookupFailure(true))
assert(getAddress('(#2048+8)*2')==0x1010)
local m=enumModules()[1]
assert(m.Name=='demo' and m.Size==0x500 and m.Is64Bit)
m.Name='other'
assert(enumModules()[1].Name=='demo')
assert(inModule(0x1100) and not inModule(0x1500))
local r=getMemoryRegion('demo+100')
assert(r.BaseAddress==0x1100 and r.RegionSize==4 and r.Protect==4)
assert(getMemoryRegion('demo+104')==nil)
registerSymbol('TestValue','demo+100')
print(getNameFromAddress(0x1100))
unregisterSymbol('testvalue')
print(getNameFromAddress(0x1100))
]]></LuaScript></CheatTable>
XML
run --audit-lua "$testdir/lookup.CT" | python3 -c '
import json,sys
report=json.load(sys.stdin)
kinds={g["name"]:g["availability"] for g in report["globals"]}
assert report["unresolved_calls"]==0 and kinds["getNameFromAddress"]=="offline" and kinds["getMemoryRegion"]=="memory"
'
run --run-lua "$testdir/lookup.CT" --memory "$src/examples/tour.json" |
    python3 -c 'import json,sys; assert json.load(sys.stdin)["output"]==["TestValue","demo+100"]'
cat > "$testdir/conversion.CT" <<'XML'
<CheatTable><CheatEntries>
<CheatEntry><ID>1</ID><VariableType>Custom</VariableType><CustomType>Tenths</CustomType><Address>1100</Address></CheatEntry>
</CheatEntries><LuaScript><![CDATA[
registerCustomTypeLua('Tenths',1,function(b) return b/10 end,function(v) return v*10 end,true)
local r=getMemoryRecordByID(1)
assert(r.NumericalValue==10 and getCustomType('tenths').ByteSize==1)
local s=createMemoryStream()
s.Size=4
assert(copyMemory(0x1100,4,s.Memory,1)==s.Memory and s.readDword()==100)
s.destroy()
if cheatStarSimulation then r.NumericalValue=2.5 end
print(readByte(0x1100))
]]></LuaScript></CheatTable>
XML
run --audit-lua "$testdir/conversion.CT" |
    python3 -c 'import json,sys; r=json.load(sys.stdin); assert r["unresolved_calls"]==0 and r["record_references"]["1"]["matching_entries"]==[0]'
run --run-lua "$testdir/conversion.CT" --memory "$src/examples/tour.json" --simulate-writes |
    python3 -c 'import json,sys; r=json.load(sys.stdin); assert r["output"]==["25"] and r["writes"]=={"operations":1,"bytes":1}'
run --run-lua "$testdir/conversion.CT" --memory "$src/examples/tour.json" |
    python3 -c 'import json,sys; assert json.load(sys.stdin)["output"]==["100"]'
cat > "$testdir/declared.CT" <<'XML'
<CheatTable><CheatEntries>
<CheatEntry><AssemblerScript>[ENABLE]
{$lua}
error('the checker must not run this')
{$asm}
alloc(pool,16)
label(demoValue)
registersymbol(demoValue)
pool:
dq 0
demoValue:
dd 0 0
[DISABLE]
unregistersymbol(demoValue)
dealloc(pool)</AssemblerScript></CheatEntry>
<CheatEntry><VariableType>4 Bytes</VariableType><Address>demoValue</Address></CheatEntry>
</CheatEntries></CheatTable>
XML
run --check-table "$testdir/declared.CT" | grep -Fx 'AA possible dependent entries: 1'
run --check-aa "$testdir/declared.CT" | python3 -c '
import json,sys
report=json.load(sys.stdin)
assert report["mixed_records"]==1 and report["partial_records"]==0
r=report["records"][0]
assert r["labels"]["demovalue"]["position"]=={"base":"pool","offset":8}
assert r["allocations"]["pool"]["dealloc_line"]==14
'
sed 's/alloc(pool,16)/alloc(pool,12)/' "$testdir/declared.CT" > "$testdir/overflow.CT"
if run --check-aa "$testdir/overflow.CT" > "$testdir/report.json"; then exit 1; else [[ $? == 1 ]]; fi
python3 -c 'import json,sys; assert json.load(sys.stdin)["records"][0]["findings"][0]["code"]=="allocation_overflow"' < "$testdir/report.json"
cat > "$testdir/checks.CT" <<'XML'
<CheatTable><CheatEntries><CheatEntry><AssemblerScript>
define(Energy,"demo"+100)
[ENABLE]
assert(Energy,64 0? ?? 00)
Energy: db FF
align 4
readmem(Energy,4)
{$lua}
error('must not run')
{$asm}
</AssemblerScript></CheatEntry></CheatEntries></CheatTable>
XML
run --check-aa "$testdir/checks.CT" --memory "$src/examples/tour.json" | python3 -c '
import json,sys
report=json.load(sys.stdin)
assert report["verification"]["matched"]==1 and report["verification"]["readable"]==1
assert report["records"][0]["alignments"][0]["padding"]==3
'
sed 's/64 0? ?? 00/64 FF ?? 00/' "$testdir/checks.CT" > "$testdir/mismatch.CT"
if run --check-aa "$testdir/mismatch.CT" --memory "$src/examples/tour.json" > "$testdir/report.json"; then exit 1; else [[ $? == 1 ]]; fi
python3 -c 'import json,sys; assert json.load(sys.stdin)["records"][0]["checks"][0]["mismatch_offset"]==1' < "$testdir/report.json"
cat > "$testdir/lifecycle.CT" <<'XML'
<CheatTable><CheatEntries><CheatEntry><AssemblerScript>[ENABLE]
alloc(one,4)
alloc(two,4)
registersymbol(one)
{$lua}
registerSymbol("shared", 1)
error("must not run")
{$asm}
[DISABLE]
unregistersymbol(*)
unregistersymbol(ONE)
dealloc(One, TWO)
anchor-4: db 0</AssemblerScript></CheatEntry></CheatEntries></CheatTable>
XML
run --check-aa "$testdir/lifecycle.CT" | python3 -c '
import json,sys
report=json.load(sys.stdin)
assert report["lifecycle_warnings"]=={"duplicate_unregister":1}
r=report["records"][0]
assert r["coverage"]["Disable"]["unsupported"]==0 and r["data"][0]["position"]["offset"]==-4
assert r["lifecycle"]["warnings"][0]["previous_line"]==10
assert r["lifecycle"]["lua_symbols"]["shared"]["register_line"]==6
assert r["allocations"]["one"]["dealloc_line"]==r["allocations"]["two"]["dealloc_line"]==12
'
if run --check-aa 2>/dev/null; then exit 1; else [[ $? == 2 ]]; fi
if run --check-table "$testdir/missing.CT" 2>/dev/null; then exit 1; fi
if run --check-table 2>/dev/null; then exit 1; fi
entry=$XDG_DATA_HOME/applications/cheat-star.desktop
dir=$XDG_DATA_HOME/cheat-star
mkdir -p "$XDG_DATA_HOME/applications"
echo "existing launcher" > "$entry"
if run --install-desktop 2>/dev/null; then exit 1; fi
if run --uninstall-desktop 2>/dev/null; then exit 1; fi
grep -Fxq 'existing launcher' "$entry"
rm "$entry"
run --install-desktop
run --install-desktop
desktop-file-validate "$entry"
grep -Fxq "Exec=\"$dir/cheat-star\" %f" "$entry"
grep -Fxq "Icon=$dir/cheat-star.png" "$entry"
cmp packaging/cheat-star.png "$dir/cheat-star.png"
cmp LICENSE "$dir/LICENSE"
grep -Fq 'epaint_default_fonts' "$dir/THIRD-PARTY.txt"
grep -Fq 'iced-x86' "$dir/THIRD-PARTY.txt"
grep -Fq 'rustix' "$dir/THIRD-PARTY.txt"
for doc in LICENSE README.md CHANGELOG.md GUIDE.md GUIDA.md REFERENCE.md RIFERIMENTO.md COMPATIBILITY.md COMPATIBILITY-IT.md RELEASE.md; do
    cmp "$src/$doc" "$dir/$doc"
done
[[ $("$dir/cheat-star" --version) == "Cheat Star $version" ]]
[[ ! -e $XDG_CONFIG_HOME ]]
mkdir -p "$XDG_CONFIG_HOME/cheat-star"
touch "$XDG_CONFIG_HOME/cheat-star/settings.json"
run --uninstall-desktop
[[ ! -e $entry && ! -e $dir && -f $XDG_CONFIG_HOME/cheat-star/settings.json ]]
echo 'Package checks passed'
