-- Session-local VK state. Both scripted and replayed edges enter the same queue.
local api, host, env, clock, method, scope, invoke = ...
local stats = {used=false, actions=0, created=0, transitions=0, callbacks=0, suppressed=0}
host.keyStats = stats
local live, held, pending, bindings = {}, {}, {}, {}
api.mrhToggleActivation, api.mrhActivate, api.mrhDeactivate = 0, 3, 4
api.mrhSetValue, api.mrhIncreaseValue, api.mrhDecreaseValue = 5, 6, 7
local busy, submitted, delay = false, 0, 100
local integer, unpack = math.tointeger, table.unpack

local codes = {
  LBUTTON=1, RBUTTON=2, MBUTTON=4, XBUTTON1=5, XBUTTON2=6, BACK=8, TAB=9,
  RETURN=13, ENTER=13, SHIFT=16, CONTROL=17, MENU=18, ALT=18, PAUSE=19,
  CAPITAL=20, ESCAPE=27, SPACE=32, PRIOR=33, NEXT=34, END=35, HOME=36,
  LEFT=37, UP=38, RIGHT=39, DOWN=40, SNAPSHOT=44, INSERT=45, DELETE=46,
  LWIN=91, RWIN=92, APPS=93, MULTIPLY=106, ADD=107, SEPARATOR=108,
  SUBTRACT=109, DECIMAL=110, DIVIDE=111, NUMLOCK=144, SCROLL=145,
  LSHIFT=160, RSHIFT=161, LCONTROL=162, RCONTROL=163, LMENU=164, RMENU=165,
}
for name, code in pairs(codes) do api['VK_'..name] = code end
for i=0,9 do api['VK_'..i], api['VK_NUMPAD'..i] = 48+i, 96+i end
for i=65,90 do api['VK_'..string.char(i)] = i end
for i=1,24 do api['VK_F'..i] = 111+i end

local function vk(value)
  local n = integer(value)
  if not n or n < 1 or n > 255 then error('Invalid virtual key code', 3) end
  return n
end
local function combination(...)
  local list, count = {...}, select('#', ...)
  if count == 1 and type(list[1]) == 'table' then
    list, count = list[1], #list[1]
  end
  if count < 1 or count > 5 then error('Expected 1 to 5 hotkey keys', 3) end
  local keys, seen = {}, {}
  for i=1,count do
    local code = vk(list[i])
    if seen[code] then error('Duplicate hotkey key', 3) end
    keys[i], seen[code] = code, true
  end
  return keys
end
local function interval(value)
  local n = integer(value)
  if not n or n < 0 or n > 0xffffffff then error('Invalid hotkey delay', 3) end
  return n
end
local function callback(fn)
  if type(fn) ~= 'function' and type(fn) ~= 'string' then error('Expected hotkey callback', 3) end
  return fn
end

function api.createHotkey(fn, ...)
  if stats.created >= 256 then error('Lua hotkey creation limit exceeded', 2) end
  local id = stats.created+1
  local creator = scope.context()
  local item = {keys=combination(...), delay=0}
  scope.assign(item, 'fn', callback(fn))
  local function check()
    if not live[id] then error('Hotkey has been destroyed', 3) end
  end
  local methods = {}
  local obj = setmetatable({}, {
    __index=function(_, k)
      if k ~= 'destroy' then check() end
      if k == 'DelayBetweenActivate' then return item.delay end
      if k == 'OnHotkey' or k == 'onHotkey' then return item.fn end
      return methods[k]
    end,
    __newindex=function(_, k, v)
      check()
      if k == 'DelayBetweenActivate' then item.delay = interval(v)
      elseif k == 'OnHotkey' or k == 'onHotkey' then
        if v ~= nil then callback(v) end
        scope.assign(item, 'fn', v)
      else error('Unknown hotkey property', 2) end
    end, __metatable=false,
  })
  methods.destroy = function() live[id], item.fn = nil, nil end
  methods.getKeys = function() check() return {unpack(item.keys)} end
  methods.setKeys = method(obj, function(...) check() item.keys = combination(...) end)
  methods.getOnHotkey = function() return obj.OnHotkey end
  methods.setOnHotkey = method(obj, function(v) obj.OnHotkey = v end)
  scope.own(creator, methods.destroy)
  item.obj, live[id] = obj, item
  stats.used, stats.created = true, id
  return obj
end

local function matches(keys, code)
  local member = false
  for _, key in ipairs(keys) do
    if not held[key] then return false end
    if key == code then member = true end
  end
  return member
end
-- The host selects XML slots before user code runs. A duplicate inherits
-- metadata only. Lifecycle callbacks run in the context that installed them.
local function arm(obj, state, index, exists, apply)
  local data = state.data
  local item = {keys=obj.Keys, data=data, exists=exists}
  local label = 'Record #'..obj.Owner.ID..' hotkey #'..tostring(obj.ID)..' ['..obj.Owner.ID..'@'..index..']'
  local function event(name)
    if data[name] then invoke(scope.owner(data, name), data[name], obj, name) end
  end
  local function execute()
    event('OnHotkey')
    if not exists() then error('Memory record was deleted', 0) end
    if apply() then event('OnPostHotkey') end
  end
  local function fire()
    scope.check()
    if not exists() then error('Memory record was deleted', 2) end
    if not data.Active then return end
    if item.running then error('Recursive XML hotkey', 2) end
    if stats.actions >= 4096 then error('XML hotkey action limit exceeded', 2) end
    stats.used, stats.actions, item.running = true, stats.actions+1, true
    local now = clock:now()
    local ok, err = pcall(execute)
    item.running = false
    if not ok then
      scope.raise(label..' at '..now..' ms', err, true)
    end
  end
  state.assign = function(k, v)
    if not exists() then error('Memory record was deleted', 2) end
    if k == 'Active' then
      if type(v) ~= 'boolean' then error('Expected boolean Active', 2) end
    elseif k == 'OnHotkey' or k == 'OnPostHotkey' then
      if v ~= nil and type(v) ~= 'function' then error('Expected callback or nil', 2) end
      return scope.assign(data, k, v)
    else error('Read-only XML hotkey property', 2) end
    data[k] = v
  end
  data.Active, data.doHotkey = true, fire
  bindings[#bindings+1] = item
end

local function transition(code, down)
  if (held[code] == true) == down then return end
  held[code] = down
  stats.transitions = stats.transitions+1
  if not down then return end
  -- Freeze the registration range. A callback can still destroy a later binding.
  local last = stats.created
  for _, item in ipairs(bindings) do
    if item.exists() and item.data.Active and matches(item.keys, code) then
      local now = clock:now()
      if item.last and now-item.last < delay then
        stats.suppressed = stats.suppressed+1
      else
        item.last = now
        item.data.doHotkey()
      end
    end
  end
  for id=1,last do
    local item = live[id]
    if item and item.fn and matches(item.keys, code) then
      local now = clock:now()
      local wait = item.delay > 0 and item.delay or delay
      if item.last and now-item.last < wait then
        stats.suppressed = stats.suppressed+1
      else
        if stats.callbacks >= 4096 then error('Lua hotkey callback limit exceeded', 0) end
        stats.callbacks, item.last = stats.callbacks+1, now
        local fn = item.fn
        if type(fn)=='string' then fn = env[fn] end
        local ok, err = pcall(invoke, scope.owner(item, 'fn'), fn, item.obj, 'OnHotkey')
        if not ok then scope.raise('Hotkey #'..id..' at '..now..' ms', err, true) end
      end
    end
  end
end

local function drain()
  local i = 1
  while i <= #pending do
    local event = pending[i]
    transition(event[1], event[2])
    i = i+1
  end
end
local function emit(code, down)
  scope.allowMutation()
  scope.check()
  code = vk(code)
  if submitted >= 4096 then error('Lua keyboard event limit exceeded', 2) end
  submitted, stats.used = submitted+1, true
  pending[#pending+1] = {code, down}
  if busy then return end
  busy = true
  local ok, err = pcall(drain)
  busy, pending = false, {}
  if not ok then scope.failure = scope.failure or tostring(err) end
  scope.check()
end
function api.keyDown(key) emit(key, true) end
function api.keyUp(key) emit(key, false) end
function api.isKeyPressed(key) return held[vk(key)] == true end
function api.setGlobalDelayBetweenHotkeyActivation(ms) delay = interval(ms) end

return {arm=arm, emit=emit, busy=function() return busy end}
