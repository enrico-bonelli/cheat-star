-- Only opaque stream offsets and bytes from an explicitly supplied image
-- can be used here. No filesystem, process, or local pointer interface.
local host, env, method = ...
local pool = host.streams
local pack, unpack, byte, char = string.pack, string.unpack, string.byte, string.char
local integer, min, max = math.tointeger, math.min, math.max
local live = {}
local function count(n, limit)
  if type(n)~='number' or not integer(n) or n<0 or n>limit then error('Invalid stream count', 3) end
  return integer(n)
end
local formats = {Byte='<I1',Word='<I2',Dword='<I4',Qword='<i8',Float='<f',Double='<d'}
local function create()
  local object, methods = {}, {}
  local s = {base=pool:allocate(), size=0, pos=0}
  live[object] = s
  local function check()
    if not live[object] then error('MemoryStream has been destroyed', 3) end
  end
  local function resize(n)
    check()
    n=count(n,2097152)
    pool:resize(s.base,n)
    s.size,s.pos=n,min(n,s.pos)
  end
  local function peek(n,offset)
    check()
    local data=pool:read(s.base+s.pos+(offset or 0),count(n,1048576))
    if not data then error('Read past end of stream', 3) end
    return data
  end
  local function take(n)
    local data=peek(n)
    s.pos=s.pos+#data
    return data
  end
  local function write(data)
    check()
    if not pool:write(s.base+s.pos,data,true) then error('Invalid stream destination',3) end
    s.pos=s.pos+#data
    s.size=max(s.pos,s.size)
  end
  methods.destroy=function()
    if live[object] then
      pool:destroy(s.base)
      live[object]=nil
    end
  end
  methods.clear=function() resize(0) end
  methods.getSize=function() check() return s.size end
  methods.setSize=method(object,resize)
  methods.getPosition=function() check() return s.pos end
  methods.setPosition=method(object,function(n) check() s.pos=count(n,s.size) end)
  methods.getMemory=function() check() return s.base end
  methods.read=method(object,function(n)
    local data=take(count(n,4096))
    return {byte(data,1,#data)}
  end)
  methods.write=method(object,function(bytes,n)
    if type(bytes)~='table' then error('Expected byte table',2) end
    n=count(n or #bytes,4096)
    local out={}
    for i=1,n do out[i]=char(count(bytes[i],255)) end
    write(table.concat(out))
  end)
  methods.copyFrom=method(object,function(source,n)
    local from=live[source]
    if not from or source==object then error('Expected another live stream',2) end
    n=count(n,1048576)
    local start=from.pos
    if n==0 then start,n=0,count(from.size,1048576) end
    local data=pool:read(from.base+start,n)
    if not data then error('Read past end of stream',2) end
    write(data)
    from.pos=start+n
  end)
  for suffix,format in pairs(formats) do
    local width=string.packsize(format)
    methods['read'..suffix]=function() return (unpack(format,take(width))) end
    methods['write'..suffix]=method(object,function(value) write(pack(format,value)) end)
  end
  methods.readString=method(object,function(n) return (take(n):match('^[^%z]*')) end)
  methods.writeString=method(object,function(text,zero)
    if type(text)~='string' then error('Expected string',2) end
    write(zero and text..'\0' or text)
  end)
  methods.readAnsiString=function()
    local n=unpack('<I4',peek(4))
    local data=peek(n,4)
    s.pos=s.pos+4+n
    return data
  end
  methods.writeAnsiString=method(object,function(text)
    if type(text)~='string' then error('Expected string',2) end
    write(pack('<s4',text))
  end)
  return setmetatable(object,{
    __index=function(_,k)
      if k~='destroy' then check() end
      if k=='Size' then return s.size end
      if k=='Position' then return s.pos end
      if k=='Memory' then return s.base end
      return methods[k]
    end,
    __newindex=function(_,k,v)
      if k=='Size' then resize(v)
      elseif k=='Position' then methods.setPosition(v)
      else error('Read-only stream property',2) end
    end,
    __metatable=false
  })
end
env.createMemoryStream=create
local function localBytes(at,n)
  if type(at)~='number' or not integer(at) or at<=0 then return nil end
  return pool:read(at,n)
end
for suffix,format in pairs(formats) do
  local width=string.packsize(format)
  local name=({Dword='Integer',Word='SmallInteger',Byte='Byte'})[suffix] or suffix
  env['read'..name..'Local']=function(at,signed)
    local bytes=localBytes(at,width)
    if not bytes then return nil end
    return (unpack(signed and format:gsub('I','i') or format,bytes))
  end
end
env.readShortIntegerLocal=env.readByteLocal
env.readPointerLocal=env.readQwordLocal
env.readBytesLocal=function(at,n,asTable)
  local data=localBytes(at,count(n or 1,4096))
  if not data then return nil end
  if asTable then return {byte(data,1,#data)} end
  return byte(data,1,#data)
end

if host.width then
  env.copyMemory=function(source,n,destination,mode)
    mode=count(mode or 0,3)
    n=count(n,1048576)
    if n==0 or destination==nil then return nil end
    local data
    if mode>=2 then data=localBytes(source,n)
    else
      local at=env.getAddressSafe(source)
      if at and at>0 then data=host.copyBytes(at,n) end
    end
    if not data then return nil end
    if mode%2==1 then
      if type(destination)~='number' or not integer(destination) or destination<=0 then return nil end
      if pool:write(destination,data,false) then return destination end
    else
      if not host.patch then error('Image copying requires simulated writes',2) end
      local at=env.getAddressSafe(destination)
      if at and at>0 and pcall(host.patch,at,data) then return at end
    end
    return nil
  end
end
