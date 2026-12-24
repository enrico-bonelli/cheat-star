-- Only data records can change their interpretation. No type change creates
-- a program or alters the set of precompiled scripts in this run.
local env, proxy, method, width = ...
local names = {
  [0]='Byte', '2 Bytes', '4 Bytes', '8 Bytes', 'Float', 'Double', 'String',
  [8]='Array of byte', [9]='Binary', [11]='Auto Assembler Script', [13]='Custom',
}
local ids = {}
for id, name in pairs(names) do ids[name] = id end
-- The address list can remove records while a session is still running.
local function state() return setmetatable({}, {__mode='k'}) end
local strings, custom = state(), state()
local integer = math.tointeger

local function stringOptions(row, options)
  options = options or {Size=1, Unicode=false, Codepage=false}
  local function check()
    if row.Type ~= 6 then error('Not a string record', 3) end
  end
  local function key(k)
    if k == 'CodePage' then return 'Codepage' end
    return k
  end
  local view = proxy({}, function(k)
    check()
    return options[key(k)]
  end, function(_, k, v)
    check()
    k = key(k)
    if k == 'Size' then
      if type(v) ~= 'number' or not integer(v) or v < 1 or v > (options.Unicode and 2048 or 4096) then
        error('String must occupy 1..4096 bytes', 2)
      end
      options.Size = integer(v)
    elseif k == 'Unicode' or k == 'Codepage' then
      if type(v) ~= 'boolean' then error('Expected boolean '..k, 2) end
      if v and k == 'Unicode' and options.Size > 2048 then error('UTF-16 string too long', 2) end
      if v then options[k == 'Unicode' and 'Codepage' or 'Unicode'] = false end
      options[k] = v
    else
      error('Unknown string property', 2)
    end
  end)
  return {view=view, options=options}
end

-- Keep a separate view per type so old references cannot modify the
-- active layout after a conversion. Bit zero is the least significant bit.
local arrays, fields = state(), state()
local function packedOptions(row, id, options)
  local function check()
    if row.Type ~= id then error('Inactive record type', 3) end
  end
  local function key(k)
    if k == 'StartBit' then return 'Startbit' end
    return k
  end
  return proxy({}, function(k)
    check()
    return options[key(k)]
  end, function(_, k, v)
    check()
    k = key(k)
    local low, high
    if k == 'Size' then low, high = 1, id == 8 and 4096 or 64
    elseif id == 9 and k == 'Startbit' then low, high = 0, 7
    else error('Unknown layout property', 2) end
    if type(v) ~= 'number' or not integer(v) or v < low or v > high then
      error('Invalid '..k..', expected '..low..'..'..high, 2)
    end
    options[k] = integer(v)
  end)
end
local function packed(row, id)
  if id == 8 then
    arrays[row] = arrays[row] or packedOptions(row, 8, row.Aob or {Size=1})
  elseif id == 9 then
    fields[row] = fields[row] or packedOptions(row, 9, row.Binary or {Size=1, Startbit=0})
  end
  row.Aob = id == 8 and arrays[row] or nil
  row.Binary = id == 9 and fields[row] or nil
end

local function setType(row, k, v)
  if row.Script or row.VarType == 'Group' or row.Type == 11 then
    error('Cannot convert groups or scripts', 2)
  end
  if k == 'CustomTypeName' then
    if row.Type ~= 13 or type(v) ~= 'string' or #v == 0 or #v > 256 then
      error('Expected a custom record and a type name', 2)
    end
    custom[row], row.CustomTypeName = v, v
    return
  end
  local id = v
  if k ~= 'Type' then id = ids[v] end
  local pointer = id == 12
  if pointer then
    if not width then error('Pointer type requires an image', 2) end
    id = width == 8 and 3 or 2
  elseif id == 7 or id == 16 then
    local props = strings[row] or stringOptions(row)
    if id == 7 and props.options.Size > 2048 then error('UTF-16 string too long', 2) end
    props.options.Unicode, props.options.Codepage = id == 7, id == 16
    strings[row], id = props, 6
  end
  if not names[id] or id == 11 then error('Unsupported record type', 2) end
  if id == 6 and not strings[row] then strings[row] = stringOptions(row) end
  if pointer then row.ShowAsHex, row.ShowAsSigned = true, false end
  if row.Type == id then return end
  row.Type, row.VarType, row.VariableType = id, names[id], names[id]
  packed(row, id)
  row.String = id == 6 and strings[row].view or nil
  row.CustomTypeName = id == 13 and custom[row] or nil
  if id > 3 then row.ShowAsSigned = false end
  if id > 5 and id ~= 8 then row.ShowAsHex = false end
end

env.memoryrecord_setType = function(r, id) r.Type = id end
env.memoryrecord_string_getSize = function(r) return r.String.Size end
env.memoryrecord_string_setSize = function(r, size) r.String.Size = size end
env.memoryrecord_string_getUnicode = function(r) return r.String.Unicode end
env.memoryrecord_string_setUnicode = function(r, wide) r.String.Unicode = wide end

env.memoryrecord_aob_getSize = function(r) return r.Aob.Size end
env.memoryrecord_aob_setSize = function(r, n) r.Aob.Size = n end
env.memoryrecord_binary_getSize = function(r) return r.Binary.Size end
env.memoryrecord_binary_setSize = function(r, n) r.Binary.Size = n end
env.memoryrecord_binary_getStartbit = function(r) return r.Binary.Startbit end
env.memoryrecord_binary_setStartbit = function(r, n) r.Binary.Startbit = n end

local function attach(row, record)
  if row.Script and row.VarType == 'Unknown' then row.VarType = names[11] end
  row.Type = ids[row.VarType] or (row.Script and 11 or nil)
  row.VariableType = row.VarType
  packed(row, row.Type)
  if row.ShowAsBinary == nil then row.ShowAsBinary = false end
  if row.Type == 6 then
    strings[row] = stringOptions(row, row.String)
    row.String = strings[row].view
  end
  if row.CustomTypeName then custom[row] = row.CustomTypeName end
  row.getType = function() return row.Type end
  row.setType = method(record, function(id) setType(row, 'Type', id) end)
end
return attach, setType
