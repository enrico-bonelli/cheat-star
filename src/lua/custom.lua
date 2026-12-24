-- Lua converters belong to the current VM. Calls restore the declaring
-- record's aliases and never hold a borrowed image across user code.
local host, env, proxy, method, scope, invoke = ...
local registry, total, depth = {}, 0, 0
local integer, huge = math.tointeger, math.huge
local pack, unpack, lower = table.pack, table.unpack, string.lower
local char, byte = string.char, string.byte
local function number(v, float)
  local n = tonumber(v)
  if not n or n~=n or n==huge or n==-huge then error('Expected finite custom value', 3) end
  if float then return n end
  return integer(n) or error('Expected integer custom value',3)
end
local function bytes(t, size)
  if type(t)~='table' or rawlen(t)~=size then error('Wrong custom byte count',3) end
  for k,v in next,t do
    if type(k)~='number' or not integer(k) or k<1 or k>size or type(v)~='number'
        or not integer(v) or v<0 or v>255 then error('Invalid custom byte table',3) end
  end
  for i=1,size do
    if rawget(t,i)==nil then error('Sparse custom byte table',3) end
  end
  return t
end
local function callback(fn)
  if type(fn)=='string' then fn=env[fn] end
  if type(fn)~='function' then error('Expected custom conversion callback',3) end
  return fn
end
local function convert(t, fn)
  if t.expired then error('Custom type registration has expired',3) end
  if t.busy or depth>=16 then error('Recursive custom type conversion',3) end
  t.busy, depth = true, depth+1
  local ok, result = pcall(invoke,t.owner,fn,nil,'Custom type conversion')
  t.busy, depth = false, depth-1
  if not ok then error(result,0) end
  return result
end
local function decode(t, data, at)
  local args=bytes(data,t.size)
  local address=number(at or 0,false)
  return convert(t,function()
    local values={unpack(args,1,t.size)}
    values[t.size+1]=address
    return number(t.decode(unpack(values,1,t.size+1)),t.float)
  end)
end
local function encode(t, value, at)
  local n, address=number(value,t.float), number(at or 0,false)
  return convert(t,function()
    local result=pack(t.encode(n,address))
    if result.n~=t.size then error('Wrong custom byte count',2) end
    result.n=nil
    return bytes(result,t.size)
  end)
end
env.getCustomType=function(name)
  local t=type(name)=='string' and registry[lower(name)]
  if t then return t.object end
  return nil
end
env.registerCustomTypeLua=function(name,size,decodeFn,encodeFn,float)
  if type(name)~='string' or not name:find('%S') or #name>256 or name:find('%z') then
    error('Expected custom type name',2)
  end
  if type(size)~='number' or not integer(size) or size<1 or size>16 then
    error('Expected 1..16 custom bytes',2)
  end
  if float~=nil and type(float)~='boolean' then error('Expected boolean isFloat',2) end
  local read,write=callback(decodeFn),callback(encodeFn)
  local key=lower(name)
  local owner=scope.context()
  local t=registry[key]
  if not t then
    if total>=256 then error('Custom type limit exceeded',2) end
    local props={CustomTypeType=1, script='', functiontypename=''}
    t={props=props,object=proxy(props)}
    props.byteTableToValue=method(t.object,function(data,at) return decode(t,data,at) end)
    props.valueToByteTable=method(t.object,function(v,at) return encode(t,v,at) end)
    total=total+1
  end
  if t.busy then error('Cannot replace an active converter',2) end
  scope.assign(registry,key,t,function()
    t.expired,t.decode,t.encode,t.owner=true,nil,nil,nil
  end)
  t.size,t.float,t.decode,t.encode,t.owner=integer(size),not not float,read,write,owner
  t.props.name,t.props.Name,t.props.ByteSize,t.props.scriptUsesFloat=name,name,t.size,t.float
  return t.object
end
local function lookup(row)
  if row.Type==13 and row.CustomTypeName then return registry[lower(row.CustomTypeName)] end
end
local function read(index,row)
  local t=lookup(row)
  if not t then return host.value(index,row) end
  local at=host.current(index,false)
  local data=host.bytes(at,t.size)
  if not data then error('Unreadable custom value',2) end
  local result=decode(t,{byte(data,1,#data)},at)
  return tostring(result),result
end
local function write(index,row,value,recursive)
  local t=lookup(row)
  if not t then return nil end
  -- Discard incompatible input before resolving a child address.
  if recursive and not pcall(number,value,t.float) then return false end
  local at=host.current(index,false)
  local ok,data=pcall(encode,t,value,at)
  if not ok then
    host.check()
    scope.check()
    if recursive then return false end
    error(data,0)
  end
  return char(unpack(data,1,t.size)),at
end
return read,write
