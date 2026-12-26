-- DropDownList is always local. The derived fields follow links by description.
local env, proxy, method, rowFor, findName = ...
local find, sub, lower, gsub, gmatch = string.find, string.sub, string.lower, string.gsub, string.gmatch
local insert, remove, concat = table.insert, table.remove, table.concat
local integer = math.tointeger
local maxLines, maxBytes = 16384, 1024*1024

local function number(v)
  if type(v) ~= 'number' or not integer(v) then error('Expected integer', 3) end
  return integer(v)
end
local function line(s)
  if type(s) ~= 'string' or find(s, '[\r\n]') then error('Expected one string line', 3) end
  return s
end

-- The results of a search in a big game need more room than a menu.
local function newList(text, owned, results)
  local maxLines, maxBytes = results and 262144 or maxLines, results and 8*1024*1024 or maxBytes
  local function checkSize(n, bytes)
    if n > maxLines or bytes > maxBytes then
      error((results and 'Search result' or 'Drop-down')..' list limit exceeded', 3)
    end
  end
  local lines, data, bytes = {}, {}, 0
  local api = {Count=0, LineBreak='\n'}
  local function check()
    if not lines then error('StringList has been destroyed', 3) end
  end
  local function position(i, extra)
    check()
    i = number(i)
    if i < 0 or i >= api.Count + (extra or 0) then error('String index out of range', 3) end
    return i+1
  end
  local function load(s, append)
    check()
    if type(s) ~= 'string' then error('Expected string Text', 3) end
    checkSize(0, #s)
    s = gsub(gsub(s, '\r\n', '\n'), '\r', '\n')
    if #s > 0 and sub(s, -1) ~= '\n' then s = s..'\n' end
    local n, size = append and api.Count or 0, (append and bytes or 0) + #s
    local _, added = gsub(s, '\n', '')
    checkSize(n+added, size)
    if not append then lines, data = {}, {} end
    for v in gmatch(s, '([^\n]*)\n') do
      n = n+1
      lines[n], data[n] = v, 0
    end
    api.Count, bytes = n, size
  end
  local function getText()
    check()
    if api.Count == 0 then return '' end
    return concat(lines, api.LineBreak)..api.LineBreak
  end
  local function get(i) return lines[position(i)] end
  local function set(i, v)
    local p, s = position(i), line(v)
    local size = bytes - #lines[p] + #s
    checkSize(api.Count, size)
    lines[p], bytes = s, size
  end
  local function addAt(i, v, value)
    local p, s = position(i, 1), line(v)
    local d = value == nil and 0 or number(value)
    checkSize(api.Count+1, bytes+#s+1)
    insert(lines, p, s)
    insert(data, p, d)
    api.Count, bytes = api.Count+1, bytes+#s+1
    return i
  end
  local function delete(i)
    local p = position(i)
    bytes = bytes - #remove(lines, p) - 1
    remove(data, p)
    api.Count = api.Count-1
  end
  local function indexOf(s)
    check()
    local needle = lower(line(s))
    for i, v in ipairs(lines) do if lower(v) == needle then return i-1 end end
    return -1
  end
  local function getData(i) return data[position(i)] end
  local function setData(i, v) data[position(i)] = number(v) end
  local list = proxy({}, function(k)
    check()
    if api[k] ~= nil then return api[k] end
    if k == 'Text' then return getText() end
    if type(k) == 'number' then return get(k) end
  end, function(_, k, v)
    check()
    if type(k) == 'number' then set(k, v)
    elseif k == 'Text' then load(v)
    elseif k == 'LineBreak' and (v == '\n' or v == '\r\n' or v == '\r') then api.LineBreak = v
    else error('Invalid StringList assignment', 2) end
  end, function() check() return api.Count end)
  api.String = proxy({}, get, function(_, i, v) set(i, v) end)
  api.Data = proxy({}, getData, function(_, i, v) setData(i, v) end)
  api.getCount = function() check() return api.Count end
  api.getText = getText
  api.setText = method(list, function(s) load(s) end)
  api.addText = method(list, function(s) load(s, true) end)
  api.clear = function() load('') end
  api.getString, api.setString = method(list, get), method(list, set)
  api.getData, api.setData = method(list, getData), method(list, setData)
  api.add = method(list, function(s, v) return addAt(api.Count, s, v) end)
  api.insert = method(list, addAt)
  api.delete = method(list, delete)
  api.indexOf = method(list, indexOf)
  api.remove = method(list, function(s)
    local i = indexOf(s)
    if i >= 0 then delete(i) end
  end)
  if owned then
    api.destroy = function()
      check()
      lines, data = nil, nil
    end
  end
  load(text or '')
  return list
end

for _, name in ipairs({'add','clear','delete','getText','setText','indexOf','insert',
                       'getCount','remove','getString','setString','getData','setData'}) do
  env['strings_'..name] = function(list, ...) return list[name](...) end
end

-- Construct the list only on access, including for large XML tables.
local state = setmetatable({}, {__mode='k'})
local flags = {DropDownReadOnly=true, DropDownDescriptionOnly=true, DisplayAsDropDownListItem=true}
local function attach(row)
  state[row] = row.dropdown
  row.dropdown = nil
end
local function own(row)
  if not state[row] then state[row] = {} end
  return state[row]
end
local function localList(row)
  local d = own(row)
  if not d.list then
    d.list = newList(d.text)
    d.text = nil
  end
  return d.list
end
local function target(row)
  local seen = {}
  while state[row] and state[row].DropDownLinked do
    if seen[row] then return nil end
    seen[row] = true
    local name = state[row].DropDownLinkedMemrec
    if not name or name == '' then return nil end
    local linked = findName(name)
    if not linked then return nil end
    row = rowFor(linked)
  end
  return row
end
local function parts(row, i, description)
  local r = target(row)
  if not r or type(i) ~= 'number' or not integer(i) or i < 0 then return '' end
  local list = localList(r)
  if i >= list.Count then return '' end
  local s = list[i]
  local colon = find(s, ':', 1, true)
  if description then return sub(s, (colon or 0)+1) end
  return colon and sub(s, 1, colon-1) or ''
end
local function get(row, k)
  if k == 'DropDownList' then return localList(row) end
  if k == 'DropDownLinked' then return state[row] and state[row][k] or false end
  if k == 'DropDownLinkedMemrec' then return state[row] and state[row][k] or '' end
  if flags[k] then
    local r = target(row)
    return r and state[r] and state[r][k] or false
  end
  if k == 'DropDownCount' then
    local r = target(row)
    return r and localList(r).Count or 0
  end
  if k == 'DropDownValue' or k == 'DropDownDescription' then
    row[k] = proxy({}, function(i) return parts(row, i, k == 'DropDownDescription') end)
    return row[k]
  end
end
local function set(row, k, v)
  if k == 'DropDownLinkedMemrec' then
    if type(v) ~= 'string' then error('Expected linked description', 2) end
  elseif flags[k] or k == 'DropDownLinked' then
    if type(v) ~= 'boolean' then error('Expected boolean '..k, 2) end
  else
    return false
  end
  own(row)[k] = v
  return true
end
-- Copy the local list and link metadata independently of the link target.
local function copy(row)
  local source = state[row]
  if not source then return nil end
  local result = {}
  for k, v in pairs(source) do
    if k ~= 'list' then result[k] = v end
  end
  if source.list then
    local old, list = source.list, newList()
    list.LineBreak = old.LineBreak
    for i = 0, old.Count-1 do list.add(old[i], old.Data[i]) end
    result.list = list
  end
  return result
end
local autoAttachList = newList('', false)
env.getAutoAttachList = function() return autoAttachList end
env.createStringList = function() return newList(nil, true) end
return attach, get, set, copy, function(text, results) return newList(text, true, results) end
