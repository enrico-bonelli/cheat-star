-- Stable slots belong to Rust, the script plan and timer owners. The public
-- zero-based view is in tree order and can change after any structural edit.
local host, rows, env, proxy, method, version = ...
local move, min, max = table.move, math.min, math.max
local records, nodes, view = {}, {}, {}
local byName, byId, reserved = {}, {}, {}
local tree = {records=records}
local data = {Count=0, LoadedTableVersion=version}
local list = proxy(data, function(i) return view[i] end)
local original, nextSlot, nextId = #rows, #rows, 0
local factory, copyList

local function add(map, key, record)
  if key == nil then return end
  if not map[key] then map[key] = {} end
  map[key][record] = true
end
local function remove(map, key, record)
  if key == nil then return end
  local bucket = map[key]
  bucket[record] = nil
  if not next(bucket) then map[key] = nil end
end
local function unique(bucket)
  if bucket then
    local record = next(bucket)
    if record and not next(bucket, record) then return record end
  end
  return nil
end
function tree.findName(name) return unique(byName[name]) end
local function node(record)
  local n = nodes[record]
  if not n then error('Expected an existing memory record', 3) end
  return n
end
function tree.row(record) return node(record).row end
function tree.slot(record) return node(record).slot end
function tree.rename(record, name)
  local row = node(record).row
  if row.Description == name then return end
  remove(byName, row.Description, record)
  row.Description = name
  add(byName, name, record)
end

local function link(n, parent)
  n.row.Parent = parent
  if parent then
    local p = nodes[parent]
    p.children[p.row.Count] = n.record
    p.row.Count = p.row.Count+1
  end
end
local function unlink(n)
  local parent = n.row.Parent
  if parent then
    local p = nodes[parent]
    local i = 0
    while p.children[i] ~= n.record do i = i+1 end
    p.row.Count = p.row.Count-1
    move(p.children, i+1, p.row.Count, i)
    p.children[p.row.Count] = nil
  end
end
local function last(n)
  while n.row.Count > 0 do n = nodes[n.children[n.row.Count-1]] end
  return n.row.Index
end
local function reindex(first, final)
  for i = first, final do nodes[view[i]].row.Index = i end
end
local function reparent(record, parent)
  local n = node(record)
  if parent ~= nil then node(parent) end
  if parent == n.row.Parent then return end
  local p = nodes[parent]
  local first, final = n.row.Index, last(n)
  if p and p.row.Index >= first and p.row.Index <= final then
    error('Cannot parent a record to its own subtree', 2)
  end
  local delta = (p and p.depth+1 or 0) - n.depth
  local dest = p and last(p)+1 or data.Count
  local block = {}
  for i = first, final do
    if nodes[view[i]].depth + delta > 128 then error('Record depth limit exceeded', 2) end
    block[i-first] = view[i]
  end
  -- Move the whole subtree as a contiguous interval, without moving any
  -- program, callback, pointer override or other record-specific state.
  host.setParent(n.slot, p and p.slot)
  unlink(n)
  link(n, parent)
  local size = final-first+1
  if dest > final then
    move(view, final+1, dest-1, first)
    dest = dest-size
  else
    move(view, dest, first-1, dest+size)
  end
  move(block, 0, size-1, dest, view)
  for i = dest, dest+size-1 do
    local item = nodes[view[i]]
    item.depth = item.depth+delta
  end
  reindex(min(first, dest), max(final, dest+size-1))
end
tree.reparent = reparent

local function checkData(first, final)
  for i = first, final do
    local row = nodes[view[i]].row
    if row.Script or row.Type == 11 then error('Cannot copy or delete a script record', 3) end
  end
end
local function deleted() error('Memory record was deleted', 2) end
local function delete(record)
  local n = node(record)
  local first, final = n.row.Index, last(n)
  checkData(first, final)
  unlink(n)
  for i = first, final do
    local item = nodes[view[i]]
    local row = item.row
    remove(byId, row.ID, item.record)
    remove(byName, row.Description, item.record)
    host.removeRecord(item.slot)
    nodes[item.record], records[item.slot], rows[item.slot+1] = nil, nil, nil
    -- Clear the method backing table too, so a saved reference to a deleted
    -- record can never refer to a successor at the same visible index.
    for key in next, row do row[key] = nil end
    setmetatable(row, {__index=deleted, __newindex=deleted, __metatable=false})
  end
  move(view, final+1, data.Count-1, first)
  local oldCount = data.Count
  data.Count = oldCount-(final-first+1)
  for i = data.Count, oldCount-1 do view[i] = nil end
  reindex(first, data.Count-1)
end

local function allocateId()
  while reserved[nextId] do nextId = (nextId+1) & 0xffffffff end
  local id = nextId
  nextId = (nextId+1) & 0xffffffff
  return id
end
local function capacity(count)
  if nextSlot-original+count > 1024 then error('Memory record creation limit exceeded', 3) end
end
local duplicate
local function attach(row, slot, parent)
  local n = {slot=slot, row=row, children={}, depth=parent and nodes[parent].depth+1 or 0}
  row.Index, row.Count, row.Active = data.Count, 0, false
  local record = factory(row, slot, n.children)
  n.record, nodes[record], records[slot] = record, n, record
  view[data.Count], data.Count = record, data.Count+1
  link(n, parent)
  add(byId, row.ID, record)
  add(byName, row.Description, record)
  if row.ID then reserved[row.ID] = true end
  -- With a single argument, r.appendToEntry(r) is an invalid self-link,
  -- not an implicit colon call with a missing parent.
  row.appendToEntry = function(first, ...)
    if first == record and select('#', ...) > 0 then return reparent(record, ...) end
    return reparent(record, first)
  end
  row.delete = function() delete(record) end
  row.destroy = row.delete
  row.duplicate = method(record, function(deep) return duplicate(record, deep) end)
  return record
end
local function append(row, parent)
  local slot = nextSlot
  host.setAddress(slot, row.Address, row.OffsetText)
  if parent then host.setParent(slot, nodes[parent].slot) end
  row.ID, row.AddressString = allocateId(), row.Address
  rows[slot+1], nextSlot = row, slot+1
  return attach(row, slot, parent)
end
local function create()
  capacity(1)
  return append({
    Description='Plugin Address', Address='0', VarType='4 Bytes',
    OffsetCount=0, OffsetText={}, ShowAsHex=false, ShowAsSigned=false,
    IsGroupHeader=false, IsAddressGroupHeader=false, Color=0, NoCheckbox=false,
  })
end

local fields = {'Description','Address','VarType','OffsetCount','ShowAsHex','ShowAsSigned',
                'ShowAsBinary','CustomTypeName','IsGroupHeader','IsAddressGroupHeader','Color','NoCheckbox','Collapsed','AlwaysHideChildren','ManualFold','RecursiveSetValue'}
local function snapshot(row)
  local copy = {OffsetText={}, dropdown=copyList(row)}
  if row.HotkeyCount > 0 then
    copy.bindings = {}
    for i=0,row.HotkeyCount-1 do copy.bindings[i+1] = row.Hotkey[i] end
  end
  for _, k in ipairs(fields) do copy[k] = row[k] end
  if #row.Address > 1024 or row.OffsetCount > 32 then error('Oversized record address', 3) end
  for i = 0, row.OffsetCount-1 do
    local offset = row.OffsetText[i]
    if #offset > 64 then error('Oversized record offset', 3) end
    copy.OffsetText[i+1] = offset
  end
  if row.String then
    copy.String = {Size=row.String.Size, Unicode=row.String.Unicode, Codepage=row.String.Codepage}
  elseif row.Binary then
    copy.Binary = {Size=row.Binary.Size, Startbit=row.Binary.Startbit}
  elseif row.Aob then
    copy.Aob = {Size=row.Aob.Size}
  end
  return copy
end
duplicate = function(record, deep)
  if deep ~= nil and type(deep) ~= 'boolean' then error('Expected boolean for recursive copy', 2) end
  local n = node(record)
  local first, final = n.row.Index, deep == false and n.row.Index or last(n)
  capacity(final-first+1)
  checkData(first, final)
  local copies, mapped = {}, {}
  for i = first, final do copies[i] = snapshot(nodes[view[i]].row) end
  -- Build a new root at the end, then place the whole copy under the
  -- original parent once. A failed validation above has no side effects.
  for i = first, final do
    local old = view[i]
    mapped[old] = append(copies[i], mapped[nodes[old].row.Parent])
  end
  local result = mapped[record]
  if n.row.Parent then reparent(result, n.row.Parent) end
  return result
end

function tree.start(makeRecord, copyDropdown)
  factory, copyList = makeRecord, copyDropdown
  for i, row in ipairs(rows) do
    local parent = row.Parent
    if row.ID and row.ID >= nextId then nextId = row.ID+1 end
    attach(row, i-1, records[parent])
  end
  nextId = nextId & 0xffffffff
end

data.MemoryRecord = proxy({}, function(i) return view[i] end, nil, function() return data.Count end)
data.getCount = function() return data.Count end
data.getMemoryRecord = method(list, function(i) return view[i] end)
data.getMemoryRecordByID = method(list, function(id) return unique(byId[tonumber(id)]) end)
data.getMemoryRecordByDescription = method(list, tree.findName)
data.createMemoryRecord = create
data.duplicateMemoryRecord = method(list, duplicate)
data.deleteMemoryRecord = method(list, delete)
env.AddressList = list
env.getAddressList = function() return list end
env.getMemoryRecordByID = data.getMemoryRecordByID
env.getMemoryRecordByDescription = data.getMemoryRecordByDescription
env.addresslist_getCount = data.getCount
env.addresslist_getMemoryRecord = data.getMemoryRecord
env.addresslist_getMemoryRecordByID = data.getMemoryRecordByID
env.addresslist_getMemoryRecordByDescription = data.getMemoryRecordByDescription
env.addresslist_createMemoryRecord = create
env.memoryrecord_appendToEntry = reparent
env.memoryrecord_delete = delete
return tree
