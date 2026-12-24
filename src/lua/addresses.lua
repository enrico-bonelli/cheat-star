-- Lua offsets use zero-based properties and one-based getAddress/setAddress lists.
-- Keep the proxies stable when a script replaces or resizes a pointer chain.
local host, proxy, method = ...
local format, integer, min = string.format, math.tointeger, math.mininteger
local function number(n)
  if type(n) ~= 'number' or not integer(n) then error('Expected integer', 3) end
  return integer(n)
end
local function hex(n)
  n = number(n)
  if n == min then error('Offset out of range', 3) end
  if n < 0 then return format('-%X', -n) end
  return format('%X', n)
end
local function count(n)
  n = number(n)
  if n < 0 or n > 32 then error('Expected 0..32 offsets', 3) end
  return n
end
return function(row, record, slot)
  local offsets = row.OffsetText
  local function replace(address, nextOffsets)
    if row.Script ~= nil then error('Script addresses are unsupported', 3) end
    -- Publish to Lua only after validation and a successful update in Rust.
    host.setAddress(slot, address, nextOffsets)
    offsets = nextOffsets
    row.Address, row.AddressString, row.OffsetCount = address, address, #offsets
    if row.IsGroupHeader or row.IsAddressGroupHeader then
      local empty = address == '' or address == '0'
      row.IsGroupHeader, row.IsAddressGroupHeader = empty, not empty
    end
  end
  row.setAddress = method(record, function(address, values)
    if type(address) == 'number' then
      if number(address) < 0 then error('Negative address', 2) end
      address = format('%08X', address)
    end
    if type(address) ~= 'string' then error('Expected address string or integer', 2) end
    local nextOffsets = {}
    if values ~= nil then
      if type(values) ~= 'table' then error('Expected offset list', 2) end
      local n = count(rawlen(values))
      for i in next, values do
        if number(i) < 1 or i > n then error('Expected dense offset list', 2) end
      end
      for i = 1, n do nextOffsets[i] = hex(rawget(values, i)) end
    end
    replace(address, nextOffsets)
  end)
  local function resized(n)
    local result = {}
    for i = 1, count(n) do result[i] = offsets[i] or '0' end
    return result
  end
  row.setOffsetCount = method(record, function(n) replace(row.Address, resized(n)) end)
  local function text(i)
    if type(i) == 'number' and i >= 0 and i < row.OffsetCount then return offsets[i+1] end
    return nil
  end
  local function set(i, value)
    if not text(i) then error('Offset index out of range', 3) end
    if type(value) ~= 'string' or not value:find('%S') then error('Expected offset text', 3) end
    local copy = resized(#offsets)
    copy[i+1] = value
    replace(row.Address, copy)
  end
  row.OffsetText = proxy({}, text, function(_, i, value) set(i, value) end)
  row.Offset = proxy({}, function(i)
    local raw = text(i)
    if raw then return host.offset(raw) end
  end, function(_, i, value) set(i, hex(value)) end)
  row.setOffset = method(record, function(i, value) row.Offset[i] = value end)
  row.getOffset = method(record, function(i) return row.Offset[i] end)
  row.getOffsetCount = function() return #offsets end
  row.getAddress = function()
    if #offsets == 0 then return row.Address end
    local result = {}
    for i = 1, #offsets do result[i] = row.Offset[i-1] end
    return row.Address, result
  end
end
