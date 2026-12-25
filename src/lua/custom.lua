-- Lua converters belong to the current VM. Calls restore the declaring
-- record's aliases and never hold a borrowed image across user code.
local host, env, proxy, method, scope, invoke = ...
local registry, total, depth = {}, 0, 0
local integer, huge = math.tointeger, math.huge
local pack, unpack, lower = table.pack, table.unpack, string.lower
local char, byte, spack, sunpack = string.char, string.byte, string.pack, string.unpack
local function truncDiv(a, b)
  local q = a // b
  if a < 0 and (a % b) ~= 0 then q = q + 1 end
  return q
end
local function udivrem64(raw, scale)
  if raw >= 0 then return raw // scale, raw % scale end
  local q = ((raw >> 1) // scale) * 2
  local r = raw - q * scale
  if not math.ult(r, scale) then
    q = q + 1
    r = r - scale
  end
  return q, r
end
local function roundNearestEven(x)
  local f = math.floor(x)
  local diff = x - f
  if diff < 0.5 then return f end
  if diff > 0.5 then return f + 1 end
  return (f % 2 == 0) and f or (f + 1)
end
local function intFmt(size, signed)
  if size == 1 then return signed and '<i1' or '<I1' end
  if size == 2 then return signed and '<i2' or '<I2' end
  if size == 4 then return signed and '<i4' or '<I4' end
  if size == 8 then return '<i8' end
  error('Unsupported custom integer width', 3)
end
local function floatFmt(size)
  if size == 4 then return '<f' end
  if size == 8 then return '<d' end
  error('Unsupported custom float width', 3)
end
local function reverseStr(s)
  local out = {}
  local n = #s
  for i = 1, n do out[i] = byte(s, n - i + 1) end
  return char(unpack(out, 1, n))
end
local function makeAaConverters(spec)
  local name, size, usesFloat, mode, scale = spec.name, spec.byteSize, spec.usesFloat, spec.mode, spec.scale
  local function firstBytes(...)
    local args = pack(...)
    return char(unpack(args, 1, size))
  end
  if mode == 'fixed_int' then
    local divKind = spec.divKind or 'idiv'
    local preserveRemainder = not not spec.preserveRemainder
    local function readExistingRaw(at, fmt)
      if not at or at <= 0 or not host.bytes then
        error('Auto Assembler custom type "'..name..'" preserves the existing memory remainder and requires a readable target address', 3)
      end
      local prev = host.bytes(at, size)
      if not prev or #prev ~= size then
        error('Auto Assembler custom type "'..name..'" preserves the existing memory remainder and requires a readable target address', 3)
      end
      return (sunpack(fmt, prev))
    end
    if divKind == 'idiv' then
      local fmt = intFmt(size, true)
      local maxRaw = size == 1 and 127 or size == 2 and 32767 or size == 4 and 2147483647 or math.maxinteger
      local minRaw = size == 1 and -128 or size == 2 and -32768 or size == 4 and -2147483648 or math.mininteger
      local maxV = maxRaw // scale
      local minV = truncDiv(minRaw, scale)
      local function dec(...)
        local raw = firstBytes(...)
        return truncDiv((sunpack(fmt, raw)), scale)
      end
      local function enc(v, at)
        local rem = 0
        if preserveRemainder then
          local oldRaw = readExistingRaw(at, fmt)
          rem = oldRaw - truncDiv(oldRaw, scale) * scale
        end
        if v < minV or v > maxV then
          error('Custom fixed-point value out of range', 2)
        end
        local scaled = v * scale
        if (rem > 0 and scaled > maxRaw - rem) or (rem < 0 and scaled < minRaw - rem) then
          error('Custom fixed-point value out of range', 2)
        end
        local raw = spack(fmt, scaled + rem)
        return byte(raw, 1, size)
      end
      return dec, enc
    elseif divKind == 'div' then
      local fmt = intFmt(size, false)
      local function dec(...)
        local raw = firstBytes(...)
        local q = udivrem64((sunpack(fmt, raw)), scale)
        return q
      end
      local function enc(v, at)
        local rem = 0
        if preserveRemainder then
          local oldRaw = readExistingRaw(at, fmt)
          local _, r = udivrem64(oldRaw, scale)
          rem = r
        end
        if size < 8 then
          local maxRaw = (1 << (size * 8)) - 1
          local maxV = maxRaw // scale
          if v < 0 or v > maxV then
            error('Custom fixed-point value out of range', 2)
          end
          local scaled = v * scale
          if scaled > maxRaw - rem then
            error('Custom fixed-point value out of range', 2)
          end
          local raw = spack(fmt, scaled + rem)
          return byte(raw, 1, size)
        else
          local maxV = udivrem64(-1, scale)
          if math.ult(maxV, v) then
            error('Custom fixed-point value out of range', 2)
          end
          local scaled = v * scale
          if math.ult(-1 - rem, scaled) then
            error('Custom fixed-point value out of range', 2)
          end
          local raw = spack(fmt, scaled + rem)
          return byte(raw, 1, size)
        end
      end
      return dec, enc
    elseif divKind == 'sar' then
      local fmt = intFmt(size, true)
      local maxRaw = size == 1 and 127 or size == 2 and 32767 or size == 4 and 2147483647 or math.maxinteger
      local minRaw = size == 1 and -128 or size == 2 and -32768 or size == 4 and -2147483648 or math.mininteger
      local maxV = maxRaw // scale
      local minV = minRaw // scale
      local function dec(...)
        local raw = firstBytes(...)
        return (sunpack(fmt, raw)) // scale
      end
      local function enc(v)
        if v < minV or v > maxV then
          error('Custom fixed-point value out of range', 2)
        end
        local raw = spack(fmt, v * scale)
        return byte(raw, 1, size)
      end
      return dec, enc
    elseif divKind == 'shr' then
      local fmt = intFmt(size, false)
      local shift, s = 0, scale
      while s > 1 do
        s = s >> 1
        shift = shift + 1
      end
      local maxV = size < 8 and (((1 << (size * 8)) - 1) >> shift) or ((-1) >> shift)
      local function dec(...)
        local raw = firstBytes(...)
        return (sunpack(fmt, raw)) >> shift
      end
      local function enc(v)
        if v < 0 or v > maxV then
          error('Custom fixed-point value out of range', 2)
        end
        local raw = spack(fmt, v << shift)
        return byte(raw, 1, size)
      end
      return dec, enc
    else
      local msg = 'Auto Assembler custom type "'..name..'" uses an unsupported integer scaling mode'
      local function fail() error(msg, 2) end
      return fail, fail
    end
  elseif mode == 'fixed_float' then
    local integerBacked = spec.integerBacked
    local rounding = spec.rounding or 'none'
    local fmt = integerBacked and intFmt(size, true) or floatFmt(size)
    local minRaw = size == 4 and -2147483648 or math.mininteger
    local maxRaw = size == 4 and 2147483647 or math.maxinteger
    local function dec(...)
      local raw = firstBytes(...)
      return (sunpack(fmt, raw)) / scale
    end
    local function enc(v)
      local scaled = v * scale
      if scaled ~= scaled or scaled == huge or scaled == -huge then
        error('Custom fixed-point value out of range', 2)
      end
      if integerBacked then
        if rounding == 'trunc_toward_zero' then
          scaled = scaled >= 0 and math.floor(scaled) or math.ceil(scaled)
        elseif rounding == 'round_nearest_even' then
          scaled = roundNearestEven(scaled)
        else
          error('Unsupported custom float rounding mode', 2)
        end
        scaled = integer(scaled)
        if not scaled or scaled < minRaw or scaled > maxRaw then
          error('Custom fixed-point value out of range', 2)
        end
      end
      local raw = spack(fmt, scaled)
      return byte(raw, 1, size)
    end
    return dec, enc
  elseif mode == 'byteswap' then
    local fmt = usesFloat and floatFmt(size) or intFmt(size, false)
    local function dec(...)
      local raw = reverseStr(firstBytes(...))
      return (sunpack(fmt, raw))
    end
    local function enc(v)
      local raw = reverseStr(spack(fmt, v))
      return byte(raw, 1, size)
    end
    return dec, enc
  elseif mode == 'identity' then
    local fmt = usesFloat and floatFmt(size) or intFmt(size, false)
    local function dec(...)
      local raw = firstBytes(...)
      return (sunpack(fmt, raw))
    end
    local function enc(v)
      local raw = spack(fmt, v)
      return byte(raw, 1, size)
    end
    return dec, enc
  else
    local msg = 'Auto Assembler custom type "'..name..'" uses an unsupported native conversion routine'
    local function fail() error(msg, 2) end
    return fail, fail
  end
end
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
  t.props.CustomTypeType,t.props.script,t.props.functiontypename=1,'',''
  return t.object
end
env.registerCustomTypeAutoAssembler=function(script)
  if type(script)~='string' or not script:find('%S') then
    error('Expected Auto Assembler custom type script string',2)
  end
  local spec=host.parseCustomTypeAA(script)
  local name,size,float=spec.name,spec.byteSize,not not spec.usesFloat
  local read,write=makeAaConverters(spec)
  local key=lower(name)
  local owner=scope.context()
  local t=registry[key]
  if not t then
    if total>=256 then error('Custom type limit exceeded',2) end
    local props={CustomTypeType=0, script=script, functiontypename=''}
    t={props=props,object=proxy(props)}
    props.byteTableToValue=method(t.object,function(data,at) return decode(t,data,at) end)
    props.valueToByteTable=method(t.object,function(v,at) return encode(t,v,at) end)
    total=total+1
  end
  if t.busy then error('Cannot replace an active converter',2) end
  scope.assign(registry,key,t,function()
    t.expired,t.decode,t.encode,t.owner=true,nil,nil,nil
  end)
  t.size,t.float,t.decode,t.encode,t.owner=integer(size),float,read,write,owner
  t.props.name,t.props.Name,t.props.ByteSize,t.props.scriptUsesFloat=name,name,t.size,t.float
  t.props.CustomTypeType,t.props.script,t.props.functiontypename=0,script,''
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
