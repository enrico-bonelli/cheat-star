-- Timer objects and their callbacks are local to a single offline run.
local env, clock, method, scope, invoke, timerOwner, keys, host = ...
local live = {}
local pack, unpack, integer = table.pack, table.unpack, math.tointeger

local function interval(value)
  local n = integer(value)
  if not n or n < 0 or n > 0xffffffff then error('Invalid timer interval', 3) end
  return n
end

local function create(owner, enabled, ...)
  local once = type(owner) == 'number'
  local delay, callback = 1000, nil
  local owned
  if once then
    delay = interval(owner)
    if delay == 0 or type(enabled) ~= 'function' then error('Expected positive delay and callback', 2) end
    local fn, args = enabled, pack(...)
    callback = function() return fn(unpack(args, 1, args.n)) end
    enabled = true
  else
    if owner ~= nil then owned = timerOwner(owner) end
    if enabled == nil then enabled = true end
    if type(enabled) ~= 'boolean' then error('Expected boolean Enabled', 2) end
  end
  local creator = scope.context()
  local id = clock:allocate()
  local data = {Interval=delay, Enabled=enabled, OnTimer=callback, Owner=owned and owner or nil}
  local function check()
    if not live[id] then error('Timer has been destroyed', 3) end
  end
  local function schedule()
    clock:schedule(id, data.Enabled and data.OnTimer and data.Interval or nil)
  end
  local function cleared()
    if live[id] then schedule() end
  end
  local function assign(_, key, value)
    scope.allowMutation()
    check()
    if key == 'Interval' then
      value = interval(value)
    elseif key == 'Enabled' then
      if type(value) ~= 'boolean' then error('Expected boolean Enabled', 2) end
    elseif key == 'OnTimer' then
      if value ~= nil and type(value) ~= 'function' then error('Expected timer callback or nil', 2) end
      local changed = data.OnTimer ~= value
      scope.assign(data, key, value, cleared)
      if changed then schedule() end
      return
    else
      error('Unknown timer property', 2)
    end
    if data[key] ~= value then
      data[key] = value
      schedule()
    end
  end
  local timer = setmetatable({}, {
    __index = function(_, k)
      if k ~= 'destroy' then check() end
      return data[k]
    end,
    __newindex = assign, __metatable = false,
  })
  for _, key in ipairs({'Enabled', 'Interval', 'OnTimer'}) do
    data['get'..key] = function() return timer[key] end
    data['set'..key] = method(timer, function(v) timer[key] = v end)
  end
  data.destroy = function()
    scope.allowMutation()
    if live[id] then
      clock:schedule(id, nil)
      live[id], data.OnTimer, data.Enabled = nil, nil, false
      if owned then owned[timer] = nil end
    end
  end
  if owned then owned[timer] = true end
  scope.own(creator, timer.destroy)
  if callback then scope.assign(data, 'OnTimer', callback, cleared) end
  live[id] = {timer=timer, data=data, once=once, schedule=schedule}
  schedule()
  return timer
end

env.createTimer = create
env.sleep = function(delay)
  scope.allowMutation()
  local ms = interval(delay)
  if host and host.liveSleep then host.liveSleep(ms) end
  clock:sleep(ms)
end
env.getTickCount = function() return clock:now() end
env.timer_getEnabled = function(t) return t.Enabled end
env.timer_setEnabled = function(t,v) t.Enabled = v end
env.timer_setInterval = function(t,v) t.Interval = v end
env.timer_onTimer = function(t,v) t.OnTimer = v end

local function fire(id)
  local item = live[id]
  local timer = item.timer
  local now = clock:now()
  local ok, err = pcall(invoke, scope.owner(item.data, 'OnTimer'), timer.OnTimer, timer, 'OnTimer')
  if item.once then timer.destroy()
  elseif live[id] then item.schedule() end
  if not ok then
    scope.raise('Timer #'..(id+1)..' at '..now..' ms', err, true)
  end
end

local function drain(pump)
  while true do
    local id, code, down = clock:next_due(pump)
    if code then keys.emit(code, down)
    elseif id then fire(id)
    else return end
  end
end

-- processMessages services only overdue work, never a nested event loop.
local busy, closed
local function pump()
  scope.allowMutation()
  scope.check()
  if closed or busy or keys.busy() then return end
  busy = true
  local ok, err = pcall(drain, true)
  busy = false
  if not ok then
    scope.failure = scope.failure or tostring(err)
    scope.check()
  end
end
local function dispatch()
  scope.check()
  if clock:begin_dispatch() then
    busy = true
    drain(false)
    busy = false
  end
  closed = true
end

return dispatch, pump
