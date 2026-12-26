-- Synchronous scans of the explicit MemoryImage. Rust owns the candidate
-- snapshots. Scripts receive only strings, scalar values and proxy objects.
local env, host, proxy, method, stringList = ...
local integer, format, concat = math.tointeger, string.format, table.concat
local resolve = env.getAddress
local states = setmetatable({}, {__mode='k'})

env.soUnknownValue, env.soExactValue, env.soValueBetween = 0, 1, 2
env.soBiggerThan, env.soSmallerThan = 3, 4
env.soIncreasedValue, env.soDecreasedValue = 5, 7
env.soIncreasedValueBy, env.soDecreasedValueBy = 6, 8
env.soChanged, env.soUnchanged = 9, 10
env.fsmNotAligned, env.fsmAligned, env.fsmLastDigits = 0, 1, 2
env.rtRounded, env.rtExtremerounded, env.rtTruncated = 0, 1, 2

local function number(n)
  if type(n) ~= 'number' or not integer(n) then error('Expected integer scan argument', 3) end
  return integer(n)
end
local function address(v)
  if type(v)=='string' then return resolve(v) end
  return number(v)
end
local function input(s)
  if s == nil then return '' end
  if type(s)=='number' then return tostring(s) end
  if type(s)~='string' then error('Expected scan string', 3) end
  return s
end

local function aobPattern(pattern, ...)
  local flags, mode, param
  if type(pattern)=='string' then
    flags, mode, param = ...
  else
    local n = select('#', ...)+1
    if n > 4096 or (n==1 and pattern==nil) then error('Expected 1..4096 bytes', 3) end
    local items = {pattern, ...}
    for i=1,n do
      local v=items[i]
      items[i]=type(v)=='number' and integer(v) and v>=0 and v<=255 and format('%02X',v) or '??'
    end
    pattern=concat(items,' ')
  end
  return pattern, flags, mode, param
end

env.AOBScan = function(pattern, ...)
  local pat, flags, mode, param = aobPattern(pattern, ...)
  local hits=host.scan({option=1,kind=8,low=pat,high='',start=0,stop=-1,
    flags=input(flags),mode=number(mode or 0),param=input(param),hex=true})
  if hits:count()==0 then return nil end
  return stringList(hits:text(), true)
end

env.AOBScanUnique = function(pattern, ...)
  local pat, flags, mode, param = aobPattern(pattern, ...)
  return host.aobUnique({option=1,kind=8,low=pat,high='',start=0,stop=-1,
    flags=input(flags),mode=number(mode or 0),param=input(param),hex=true})
end

env.AOBScanModule = function(module, pattern, protection)
  if type(module)~='string' or #module==0 then error('Expected module name', 2) end
  if type(pattern)~='string' then error('Expected AOB pattern string', 2) end
  local hits=host.aobModule(module, pattern, input(protection))
  if hits:count()==0 then return nil end
  return stringList(hits:text(), true)
end

env.AOBScanModuleUnique = function(module, pattern, protection)
  if type(module)~='string' or #module==0 then error('Expected module name', 2) end
  if type(pattern)~='string' then error('Expected AOB pattern string', 2) end
  return host.aobModuleUnique(module, pattern, input(protection))
end

local function scanner(ms)
  local s=states[ms]
  if not s then error('Expected a live MemScan', 3) end
  return s
end

env.createMemScan = function(owner)
  if owner~=nil then error('Progress bar unavailable offline', 2) end
  local api, s = {}, {only=false}
  local function check()
    if s.dead then error('MemScan has been destroyed', 3) end
  end
  local function only(v)
    check()
    if type(v)~='boolean' then error('Expected boolean OnlyOneResult', 2) end
    s.only=v
  end
  local function result()
    check()
    if s.single and s.hits then return s.hits:first() end
  end
  local ms=proxy({},function(k)
    check()
    if k=='OnlyOneResult' then return s.only end
    if k=='FoundList' then return s.list end
    if k=='Result' then return result() end
    if k=='ResultBit' and result() then return s.hits:bit(0) end
    return api[k]
  end,function(_,k,v)
    if k~='OnlyOneResult' then error('Invalid MemScan assignment',2) end
    only(v)
  end)
  states[ms]=s
  api.getOnlyResult=result
  api.setOnlyOneResult=method(ms,only)
  api.getAttachedFoundlist=function() check() return s.list end
  api.newScan=function()
    check()
    s.hits,s.kind,s.single=nil,nil,nil
  end
  api.destroy=function()
    api.newScan()
    states[ms],s.list,s.dead=nil,nil,true
  end
  -- Commit only on success. A rejected request leaves any initialized
  -- FoundList and the previous comparison data intact.
  local function run(params,previous)
    params.only=s.only
    local hits=host.scan(params,previous)
    s.hits,s.kind,s.single,s.wide=hits,params.kind,s.only,params.wide
    if not previous then
      s.start,s.stop,s.flags,s.mode,s.param=params.start,params.stop,params.flags,params.mode,params.param
    end
  end
  api.firstScan=method(ms,function(option,kind,rounding,lo,hi,start,stop,flags,mode,param,hex,binary,wide,sensitive)
    check()
    run({option=number(option),rounding=number(rounding or 0),decimal=binary,kind=number(kind),low=input(lo),high=input(hi),
      start=address(start),stop=address(stop),flags=input(flags),mode=number(mode or 0),
      param=input(param),hex=hex,wide=wide,sensitive=sensitive})
  end)
  api.nextScan=method(ms,function(option,rounding,lo,hi,hex,binary,wide,sensitive,percent,saved)
    check()
    if not s.hits then error('Call firstScan before nextScan', 2) end
    if percent or (saved~=nil and saved~='') then error('Percentage and saved scans unavailable', 2) end
    if wide==nil then wide=s.wide end
    run({option=number(option),rounding=number(rounding or 0),decimal=binary,kind=s.kind,low=input(lo),high=input(hi),
      start=s.start,stop=s.stop,flags=s.flags,mode=s.mode,param=s.param,hex=hex,wide=wide,sensitive=sensitive},s.hits)
  end)
  api.waitTillDone=check
  return ms
end

env.createFoundList=function(ms)
  local s=scanner(ms)
  local api,dead,view={},false,nil
  local function check()
    if dead then error('FoundList has been destroyed',3) end
  end
  local function current()
    check()
    if not view or view~=s.hits then error('Initialize FoundList after scanning',3) end
    return view
  end
  local function count() return current():count() end
  local function at(i) return current():address(number(i)) end
  local function bit(i) return current():bit(number(i)) end
  local function value(i) return host.hitValue(current(),number(i)) end
  local list=proxy({},function(k)
    check()
    if k=='Count' then return count() end
    if type(k)=='number' then return at(k) end
    return api[k]
  end,nil,count)
  api.Address=proxy({},at,nil,count)
  api.BitStart=proxy({},bit,nil,count)
  api.getBitStart=method(list,bit)
  api.Value=proxy({},value,nil,count)
  api.getAddress,api.getValue,api.getCount=method(list,at),method(list,value),count
  api.initialize=function()
    check()
    if not s.hits then error('No scan results available',2) end
    view=s.hits
  end
  api.deinitialize=function() check() view=nil end
  api.destroy=function()
    check()
    dead,view=true,nil
    if s.list==list then s.list=nil end
  end
  s.list=list
  return list
end

for _,name in ipairs({'initialize','deinitialize','getCount','getAddress','getValue'}) do
  env['foundlist_'..name]=function(fl,...) return fl[name](...) end
end
for _,name in ipairs({'firstScan','nextScan','waitTillDone','getAttachedFoundlist','getOnlyResult'}) do
  env['memscan_'..name]=function(ms,...) return ms[name](...) end
end
env.memscan_returnOnlyOneResult=function(ms,value) ms.OnlyOneResult=value end
