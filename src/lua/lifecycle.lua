-- Each activation attempt has its own lifetime, even if a callback disables
-- and re-enables its record before returning. Only the adapter sees these tables.
local current, raiseHost = ...
local scope = {}
local assigned = setmetatable({}, {__mode='k'})

-- A failed transition or dispatch ends this run even if a script catches it.
-- Add each enclosing frame as it unwinds. Ordinary callback errors remain
-- catchable until they cross one of those boundaries.
function scope.raise(frame, err, fatal)
  local raw = scope.failure_err or err
  local message = frame..': '..(scope.failure or tostring(err))
  if fatal or scope.failure then
    scope.failure = message
    scope.failure_err = raw
  end
  if raiseHost then raiseHost(message, raw) end
  error(message, 0)
end

function scope.check()
  if scope.failure then
    if raiseHost then raiseHost(scope.failure, scope.failure_err) end
    error(scope.failure, 0)
  end
end

function scope.new()
  return {resources={}, bindings={}}
end

function scope.context()
  local owner = current()
  if owner and owner.cycle.closed then error('Record activation has ended', 3) end
  return owner
end

-- Resources and callbacks can have different owners. For example, an
-- initializer may create a timer whose handler is installed by a dependency.
function scope.own(owner, destroy)
  if owner then owner.cycle.resources[destroy] = true end
end

function scope.disown(owner, destroy)
  if owner then owner.cycle.resources[destroy] = nil end
end

function scope.owner(target, key)
  local fields = assigned[target]
  local binding = fields and fields[key]
  return binding and binding.owner
end

function scope.unbind(target, key)
  local fields = assigned[target]
  local old = fields and fields[key]
  if old then
    old.owner.cycle.bindings[old] = nil
    fields[key] = nil
  end
  return fields
end

function scope.assign(target, key, value, cleared)
  local owner = scope.context()
  local fields = scope.unbind(target, key)
  if owner and value ~= nil then
    if not fields then
      fields = {}
      assigned[target] = fields
    end
    local binding = {owner=owner, target=target, key=key, cleared=cleared}
    fields[key] = binding
    owner.cycle.bindings[binding] = true
  end
  rawset(target, key, value)
end

function scope.close(cycle)
  cycle.closed = true
  -- Clearing handlers first lets shared timers drop their pending deadlines.
  -- No user callbacks are dispatched during release. A row may be deleted.
  for binding in pairs(cycle.bindings) do
    local target, key = binding.target, binding.key
    assigned[target][key] = nil
    rawset(target, key, nil)
    if binding.cleared then binding.cleared() end
  end
  for destroy in pairs(cycle.resources) do destroy() end
  cycle.bindings, cycle.resources = nil, nil
end

return scope
