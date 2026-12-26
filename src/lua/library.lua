-- Replacements for library functions that can loop inside one C call, where
-- the watchdog hook never runs. Method calls on strings see them too.
local host, integer = ...
local find, match = host.findString, host.matchString
local step, replace = host.nextMatch, host.replacePattern
local rep, sub, move, concat, pack = string.rep, string.sub, table.move, table.concat, table.pack
local maxMove = 1 << 24

-- Each check sits exactly two frames below the script that made the call.
local function text(value, position, name)
  local kind = type(value)
  if kind == 'string' then return value end
  if kind == 'number' then return tostring(value) end
  error("bad argument #"..position.." to '"..name.."' (string expected, got "
    ..(value == nil and 'no value' or kind)..')', 3)
end

local function whole(value, position, name)
  local number = integer(tonumber(value))
  if number then return number end
  error("bad argument #"..position.." to '"..name.."' (number expected, got "..type(value)..')', 3)
end

local function result(err, ...)
  if err then error(err, 2) end
  return ...
end

-- The tail call drops this frame, so errors point at the script.
function string.find(s, pattern, init, plain)
  return result(find(s, pattern, init, plain))
end

function string.match(s, pattern, init)
  return result(match(s, pattern, init))
end

function string.gmatch(s, pattern)
  s, pattern = text(s, 1, 'gmatch'), text(pattern, 2, 'gmatch')
  local from, last = 0, nil
  local function advance(err, first, stop, ...)
    if err then error(err, 2) end
    from, last = stop, stop
    return ...
  end
  return function()
    if not from then return nil end
    return advance(step(s, pattern, from, true, last))
  end
end

function string.gsub(s, pattern, value, limit)
  s, pattern = text(s, 1, 'gsub'), text(pattern, 2, 'gsub')
  local kind = type(value)
  limit = limit == nil and #s+1 or math.max(whole(limit, 4, 'gsub'), 0)
  if kind == 'string' or kind == 'number' then
    local err, result, count = replace(s, pattern, tostring(value), limit)
    if err then error(err, 2) end
    return result, count
  elseif kind ~= 'table' and kind ~= 'function' then
    error("bad argument #3 to 'gsub' (string/function/table expected, got "
      ..(value == nil and 'no value' or kind)..')', 2)
  end
  local anchored = sub(pattern, 1, 1) == '^'
  local out, from, last, count = {}, 0, nil, 0
  while count < limit do
    local found = pack(step(s, pattern, from, false, last))
    if found[1] then error(found[1], 2) end
    if not found[2] then break end
    local first, stop = found[2], found[3]
    local whole = sub(s, first, stop)
    local result
    if kind == 'table' then
      result = value[found[4]]
    else
      result = value(table.unpack(found, 4, found.n))
    end
    if not result then
      result = whole
    elseif type(result) ~= 'string' and type(result) ~= 'number' then
      error('invalid replacement value (a '..type(result)..')', 2)
    end
    out[#out+1] = sub(s, from+1, first-1)
    out[#out+1] = result
    count, from, last = count+1, stop, stop
    if anchored then break end
  end
  out[#out+1] = sub(s, from+1)
  return concat(out), count
end

-- Repeating nothing would still loop once per repetition.
function string.rep(s, n, separator)
  if s == '' and (separator == nil or separator == '') then
    whole(n, 2, 'rep')
    return ''
  end
  return rep(s, n, separator)
end

function table.move(from, first, last, ...)
  if integer(first) and integer(last) and last >= first
    and (last-first < 0 or last-first >= maxMove) then
    error('too many elements to move', 2)
  end
  return move(from, first, last, ...)
end
