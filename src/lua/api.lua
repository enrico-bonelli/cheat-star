-- Cheat Star's offline CE adapter. Private construction helpers never enter _ENV.
local host, rows, version, lifecycle, timers, clock, addresses, types, addressList, dropdowns, virtual, search, custom, hotkeys, streams, library = ...
local env = {
  _VERSION = _VERSION, assert = assert, error = error, ipairs = ipairs,
  pairs = pairs, next = next, select = select, tonumber = tonumber,
  tostring = tostring, type = type, rawequal = rawequal, rawget = rawget,
  math = math, table = table, string = string, utf8 = utf8,
  syntaxcheck = false,
  vtByte = 0, vtWord = 1, vtDword = 2, vtQword = 3, vtSingle = 4,
  vtDouble = 5, vtString = 6, vtUnicodeString = 7, vtByteArray = 8, vtBinary = 9,
  vtAutoAssembler = 11, vtPointer = 12, vtCustom = 13, vtGrouped = 14, vtCodePageString = 16,
  bptExecute = 0, bptAccess = 1, bptWrite = 2,
  bpmInt3 = 0, bpmDebugRegister = 1, bpmException = 2,
  process = host.processName,
}
string.dump = nil
-- The static audit builds this environment without running any script.
if host.findString then library(host, math.tointeger) end
local rawCollectGarbage = collectgarbage
env.collectgarbage = function(opt, arg)
  host.check()
  if opt == nil or opt == 'collect' then
    return rawCollectGarbage('collect')
  elseif opt == 'count' then
    return rawCollectGarbage('count')
  elseif opt == 'isrunning' then
    return rawCollectGarbage('isrunning')
  elseif opt == 'step' then
    local step = 0
    if arg ~= nil then
      if type(arg) ~= 'number' then
        error('Expected integer step size in 0..65536', 2)
      end
      step = math.tointeger(arg)
      if not step or step < 0 or step > 65536 then
        error('Expected integer step size in 0..65536', 2)
      end
    end
    return rawCollectGarbage('step', step)
  else
    error('Unsupported or restricted collectgarbage option: '..tostring(opt), 2)
  end
end
env.load = function(chunk, chunkname, mode, customEnv)
  if type(chunk) ~= 'string' then error('Expected string chunk in load()', 2) end
  if chunkname ~= nil and type(chunkname) ~= 'string' then error('Expected string chunkname in load()', 2) end
  if mode ~= nil and type(mode) ~= 'string' then error('Expected string mode in load()', 2) end
  if customEnv ~= nil and type(customEnv) ~= 'table' then error('Expected table env in load()', 2) end
  local fn, err = host.load(chunk, chunkname, mode, customEnv)
  if fn then return fn end
  return nil, err
end
if host.extendedStdlib then
  -- Finalizers run with the watchdog disabled, so a loop in one never ends.
  -- Lua only honours a __gc that is present when the metatable is set.
  env.setmetatable = function(object, meta)
    if type(meta) == 'table' and rawget(meta, '__gc') ~= nil then
      error('__gc finalizers are not supported', 2)
    end
    return setmetatable(object, meta)
  end
  env.getmetatable = getmetatable
  env.rawset = rawset
  env.rawlen = rawlen
  local dates = host.dates()
  env.os = setmetatable({}, {
    __index = {
      clock = host.clockSeconds, date = dates.date, time = dates.time, difftime = dates.difftime,
    },
    __newindex = function() error('Read-only os table', 2) end,
    __metatable = false,
  })
  local toInt = math.tointeger
  local function u32(v)
    local n = toInt(v)
    if not n then error('Expected integer bit32 operand', 3) end
    return n & 0xFFFFFFFF
  end
  local function shiftAmt(d)
    local n = toInt(d)
    if not n then error('Expected integer shift amount', 3) end
    return n
  end
  local b32 = {}
  function b32.bnot(x) return (~u32(x)) & 0xFFFFFFFF end
  function b32.band(...)
    local acc = 0xFFFFFFFF
    for i = 1, select('#', ...) do acc = acc & u32(select(i, ...)) end
    return acc
  end
  function b32.bor(...)
    local acc = 0
    for i = 1, select('#', ...) do acc = acc | u32(select(i, ...)) end
    return acc
  end
  function b32.bxor(...)
    local acc = 0
    for i = 1, select('#', ...) do acc = acc ~ u32(select(i, ...)) end
    return acc
  end
  function b32.btest(...) return b32.band(...) ~= 0 end
  function b32.lshift(x, disp)
    x = u32(x)
    disp = shiftAmt(disp)
    if disp >= 32 or disp <= -32 then return 0 end
    if disp < 0 then return x >> (-disp) end
    return (x << disp) & 0xFFFFFFFF
  end
  function b32.rshift(x, disp)
    x = u32(x)
    disp = shiftAmt(disp)
    if disp >= 32 or disp <= -32 then return 0 end
    if disp < 0 then return (x << (-disp)) & 0xFFFFFFFF end
    return x >> disp
  end
  function b32.arshift(x, disp)
    x = u32(x)
    disp = shiftAmt(disp)
    if disp < 0 then return b32.lshift(x, -disp) end
    if disp >= 32 then return (x >= 0x80000000) and 0xFFFFFFFF or 0 end
    if x >= 0x80000000 then
      return ((x >> disp) | (~(0xFFFFFFFF >> disp))) & 0xFFFFFFFF
    end
    return x >> disp
  end
  function b32.lrotate(x, disp)
    x = u32(x)
    disp = shiftAmt(disp) & 31
    if disp == 0 then return x end
    return ((x << disp) | (x >> (32 - disp))) & 0xFFFFFFFF
  end
  function b32.rrotate(x, disp)
    x = u32(x)
    disp = shiftAmt(disp) & 31
    if disp == 0 then return x end
    return ((x >> disp) | (x << (32 - disp))) & 0xFFFFFFFF
  end
  function b32.extract(n, field, width)
    n = u32(n)
    field = shiftAmt(field)
    width = width == nil and 1 or shiftAmt(width)
    if field < 0 or field > 31 or width < 1 or width > 32 or field + width > 32 then
      error('bit32.extract field out of range', 2)
    end
    if width == 32 then return n end
    return (n >> field) & ((1 << width) - 1)
  end
  function b32.replace(n, v, field, width)
    n, v = u32(n), u32(v)
    field = shiftAmt(field)
    width = width == nil and 1 or shiftAmt(width)
    if field < 0 or field > 31 or width < 1 or width > 32 or field + width > 32 then
      error('bit32.replace field out of range', 2)
    end
    if width == 32 then return v end
    local m = (1 << width) - 1
    return ((n & ~(m << field)) | ((v & m) << field)) & 0xFFFFFFFF
  end
  env.bit32 = setmetatable({}, {
    __index = b32,
    __newindex = function() error('Read-only bit32 table', 2) end,
    __metatable = false,
  })
end
env._G = env
local function checked(ok, ...)
  host.check(not ok and (...))
  return ok, ...
end
env.pcall = function(...) return checked(pcall(...)) end
env.xpcall = function(...) return checked(xpcall(...)) end
-- Keep the standard Lua globals case-sensitive. CE registers its own
-- functions under both first-letter spellings, including legacy names.
local standard = {}
for k in pairs(env) do standard[k] = true end
env.getOpenedProcessID = function() return host.pid or 0 end
env.getCEVersion = function() return 7.5 end
env.getProcesslist = function(strings)
  local procs = host.processList()
  if strings ~= nil then
    if type(strings) ~= 'table' or type(strings.add) ~= 'function' or type(strings.clear) ~= 'function' then
      error('getProcesslist expects a StringList or nil', 2)
    end
    strings.clear()
    for pid, name in pairs(procs) do
      strings.add(string.format('%08X-%s', pid, name))
    end
    return
  end
  return procs
end
env.getProcessList = env.getProcesslist
env.getProcessIDFromProcessName = function(name)
  if type(name) ~= 'string' then error('Expected process name string', 2) end
  return host.processIdByName(name)
end
env.openProcess = function(target)
  if type(target) ~= 'number' and type(target) ~= 'string' then
    error('openProcess expects a process ID integer or process name string', 2)
  end
  if type(target) == 'number' and not math.tointeger(target) then
    error('openProcess expects an integer process ID', 2)
  end
  return host.openProcess(target)
end
do
  local toInt = math.tointeger
  local function intArg(v, name)
    if type(v) ~= 'number' then error(name..' expects integer operand', 3) end
    local n = toInt(v)
    if not n then error(name..' expects integer operand', 3) end
    return n
  end
  local function arity(expected, name, ...)
    if select('#', ...) ~= expected then
      error(name..' expects exactly '..expected..' argument'..(expected == 1 and '' or 's'), 3)
    end
  end
  env.bAnd = function(...) arity(2, 'bAnd', ...); local a, b = ...; return intArg(a, 'bAnd') & intArg(b, 'bAnd') end
  env.bOr = function(...) arity(2, 'bOr', ...); local a, b = ...; return intArg(a, 'bOr') | intArg(b, 'bOr') end
  env.bXor = function(...) arity(2, 'bXor', ...); local a, b = ...; return intArg(a, 'bXor') ~ intArg(b, 'bXor') end
  env.bShl = function(...) arity(2, 'bShl', ...); local a, b = ...; return intArg(a, 'bShl') << intArg(b, 'bShl') end
  env.bShr = function(...) arity(2, 'bShr', ...); local a, b = ...; return intArg(a, 'bShr') >> intArg(b, 'bShr') end
  env.bNot = function(...) arity(1, 'bNot', ...); local a = ...; return ~intArg(a, 'bNot') end

  local spack, sunpack, schar, sbyte, tconcat = string.pack, string.unpack, string.char, string.byte, table.concat
  local function normStart(startIndex)
    if startIndex == nil then return 1 end
    if type(startIndex) ~= 'number' then error('Expected integer table start index', 3) end
    local n = toInt(startIndex)
    if not n then error('Expected integer table start index', 3) end
    if n < 1 then return 1 end
    return n
  end
  local function readTableBytes(t, count, startIndex)
    if type(t) ~= 'table' then error('Expected byte table', 3) end
    local start = normStart(startIndex)
    local out = {}
    local ended = false
    for i = 0, count - 1 do
      if ended or start > math.maxinteger - i then
        ended = true
        out[i + 1] = 0
      else
        local v = t[start + i]
        if v == nil then
          ended = true
          out[i + 1] = 0
        else
          local b = type(v) == 'number' and toInt(v) or nil
          if not b or b < 0 or b > 255 then
            error('Invalid byte value in byte table', 3)
          end
          out[i + 1] = b
        end
      end
    end
    return schar(table.unpack(out, 1, count))
  end
  local function readAllTableBytes(t, startIndex)
    if type(t) ~= 'table' then error('Expected byte table', 3) end
    local start = normStart(startIndex)
    local len = #t
    if start > len then return '' end
    local count = len - start + 1
    if count > 1024 * 1024 then error('Byte table exceeds 1 MiB limit', 3) end
    local chunks = {}
    local buf = {}
    for i = 0, count - 1 do
      local v = t[start + i]
      if v == nil then break end
      local b = type(v) == 'number' and toInt(v) or nil
      if not b or b < 0 or b > 255 then
        error('Invalid byte value in byte table', 3)
      end
      buf[#buf + 1] = b
      if #buf == 1024 then
        chunks[#chunks + 1] = schar(table.unpack(buf, 1, #buf))
        buf = {}
      end
    end
    if #buf > 0 then chunks[#chunks + 1] = schar(table.unpack(buf, 1, #buf)) end
    return tconcat(chunks)
  end
  local function bytesToTable(raw)
    local n = #raw
    if n > 1024 * 1024 then error('Byte table exceeds 1 MiB limit', 3) end
    local out = {}
    for i = 1, n do out[i] = sbyte(raw, i) end
    return out
  end
  env.byteTableToWord = function(t, signed, startIndex)
    local raw = readTableBytes(t, 2, startIndex)
    return (sunpack(signed and '<i2' or '<I2', raw))
  end
  env.byteTableToDword = function(t, signed, startIndex)
    local raw = readTableBytes(t, 4, startIndex)
    return (sunpack(signed and '<i4' or '<I4', raw))
  end
  env.byteTableToQword = function(t, startIndex)
    local raw = readTableBytes(t, 8, startIndex)
    return (sunpack('<i8', raw))
  end
  env.byteTableToFloat = function(t, startIndex)
    local raw = readTableBytes(t, 4, startIndex)
    return (sunpack('<f', raw))
  end
  env.byteTableToDouble = function(t, startIndex)
    local raw = readTableBytes(t, 8, startIndex)
    return (sunpack('<d', raw))
  end
  env.byteTableToString = function(t, startIndex)
    return readAllTableBytes(t, startIndex)
  end
  env.byteTableToWideString = function(t, startIndex)
    return host.utf16ToUtf8(readAllTableBytes(t, startIndex))
  end
  env.wordToByteTable = function(v)
    local n = type(v) == 'number' and toInt(v) or nil
    if not n then error('Expected integer for wordToByteTable', 2) end
    return bytesToTable(spack('<I2', n & 0xFFFF))
  end
  env.dwordToByteTable = function(v)
    local n = type(v) == 'number' and toInt(v) or nil
    if not n then error('Expected integer for dwordToByteTable', 2) end
    return bytesToTable(spack('<I4', n & 0xFFFFFFFF))
  end
  env.qwordToByteTable = function(v)
    local n = type(v) == 'number' and toInt(v) or nil
    if not n then error('Expected integer for qwordToByteTable', 2) end
    return bytesToTable(spack('<i8', n))
  end
  env.floatToByteTable = function(v)
    if type(v) ~= 'number' then error('Expected number for floatToByteTable', 2) end
    return bytesToTable(spack('<f', v))
  end
  env.doubleToByteTable = function(v)
    if type(v) ~= 'number' then error('Expected number for doubleToByteTable', 2) end
    return bytesToTable(spack('<d', v))
  end
  env.stringToByteTable = function(s)
    if type(s) ~= 'string' then error('Expected string for stringToByteTable', 2) end
    return bytesToTable(s)
  end
  env.wideStringToByteTable = function(s)
    if type(s) ~= 'string' then error('Expected string for wideStringToByteTable', 2) end
    return bytesToTable(host.utf8ToUtf16(s))
  end
end
env.showMessage = function(...)
  local n = select('#', ...)
  if n > 0 then host.print('[showMessage] '..tostring(select(n, ...))) end
end
env.print = function(...)
  local parts = {}
  for i = 1, select('#', ...) do parts[i] = tostring(select(i, ...)) end
  host.print(table.concat(parts, '\t'))
end
local function resolve(value, localProcess)
  if localProcess then error('Local process unavailable offline', 2) end
  if math.type(value) == 'integer' then return value end
  return host.resolve(value)
end
local strictLookup = true
env.errorOnLookupFailure = function(enabled)
  if type(enabled)~='boolean' then error('Expected boolean lookup mode', 2) end
  local previous = strictLookup
  strictLookup = enabled
  return previous
end
env.getAddress = function(value, localProcess)
  if strictLookup or localProcess or type(value)~='string' then return resolve(value, localProcess) end
  local ok, at = env.pcall(resolve, value)
  if ok then return at end
  return 0
end
env.getAddressSafe = function(...)
  local ok, value = env.pcall(resolve, ...)
  if ok then return value end
  return nil
end
env.registerSymbol = function(name, value)
  host.register(name, resolve(value))
end
env.unregisterSymbol = host.unregister
env.getNameFromAddress = function(value, modules, symbols, sections)
  if sections then error('Section names unavailable offline', 2) end
  return host.describe(resolve(value), modules~=false, symbols~=false)
end
env.splitDisassembledString = function(line)
  if type(line) ~= 'string' then error('Expected string', 2) end
  return host.splitDisassembled(line)
end

-- Bind reads to the executing block or callback installer. memrec is mutable
-- and for hooks describes the target, which may be a different record.
local readOwner
local function callAs(owner, fn, ...)
  if not host.localBytes then return pcall(fn, ...) end
  local previous = readOwner
  readOwner = owner
  local ok, result = pcall(fn, ...)
  readOwner = previous
  return ok, result
end

if host.width then
  env.enumModules = function(pid)
    if pid ~= nil and pid ~= 0 and pid ~= host.pid then
      if host.pid and host.pid ~= 0 then
        error('Unknown process ID', 2)
      end
      error('Process IDs unavailable offline', 2)
    end
    return host.modules()
  end
  env.getMemoryRegion = function(value)
    local at=env.getAddressSafe(value)
    if not at or at<=0 then return nil end
    return host.region(at)
  end
  env.inModule = function(value)
    local at=env.getAddressSafe(value)
    return at~=nil and at>0 and host.inModule(at)
  end
  env.getModuleSize = function(name) return host.moduleSize(name) end
  env.targetIs64Bit = function() return host.width == 8 end
  env.readString = function(address, limit, wide)
    local at = math.type(address) == 'integer' and address or env.getAddressSafe(address)
    if not at or at <= 0 then return nil end
    return host.text(at, limit or 50, not not wide)
  end
  env.disassemble = function(address)
    return host.disassemble(resolve(address))
  end
  env.getInstructionSize = function(address)
    return host.instructionSize(resolve(address))
  end
  env.getPreviousOpcode = function(address)
    return host.previousOpcode(resolve(address))
  end
  env.assemble = function(instruction, address)
    if type(instruction) ~= 'string' then error('Expected instruction string', 2) end
    local at = 0
    if address ~= nil then
      at = resolve(address)
    end
    return host.assemble(instruction, at)
  end
  env.autoAssembleCheck = function(script, enable, targetSelf)
    if script == nil then return false, 'No parameters given' end
    if type(script) ~= 'string' then return false, 'Expected script string' end
    if targetSelf then return false, 'targetSelf is unsupported' end
    local en = enable == nil and true or (not not enable)
    local ok, err = host.autoAssembleCheck(script, en)
    if ok then return true end
    return false, err
  end
  env.autoAssemble = function(script, second, third)
    if script == nil then return false, 'No parameters given' end
    if type(script) ~= 'string' then return false, 'Expected script string' end
    local targetSelf = false
    local disableInfo = nil
    if type(second) == 'boolean' then
      targetSelf = second
      if type(third) == 'table' then disableInfo = third end
    elseif type(second) == 'table' then
      disableInfo = second
    end
    if targetSelf then return false, 'targetSelf is unsupported' end
    local enable = disableInfo == nil
    local ok, info, err = host.autoAssemble(script, enable, disableInfo)
    if ok then
      if enable then return true, info end
      return true
    end
    return false, err
  end
end

if host.monoLibrary then host.monoLibrary(env, host, resolve) end

if host.setSpeed then
  env.speedhack_setSpeed = function(speed)
    speed = tonumber(speed)
    if not speed then error('Expected a speed', 2) end
    host.setSpeed(speed)
  end
  env.speedhack_getSpeed = function() return host.getSpeed() end
end

if host.allocateMemory then
  local integer = math.tointeger
  env.allocateMemory = function(size, baseAddress)
    if type(size) ~= 'number' or not integer(size) or size <= 0 then
      error('Expected positive integer allocation size', 2)
    end
    local near = nil
    if baseAddress ~= nil and baseAddress ~= 0 then
      near = resolve(baseAddress)
    end
    return host.allocateMemory(size, near)
  end
  env.deAlloc = function(address, size)
    if address == nil then error('Expected allocation address', 2) end
    local at = resolve(address)
    local sz = nil
    if size ~= nil then
      if type(size) ~= 'number' or not integer(size) or size < 0 then
        error('Expected non-negative integer size', 2)
      end
      if size > 0 then sz = size end
    end
    return host.deAlloc(at, sz)
  end
end

if host.patchCode then
  local integer = math.tointeger
  env.patchCode = function(address, expectedHex, replacementHex, trampAddr, trampSize)
    if type(expectedHex) ~= 'string' or type(replacementHex) ~= 'string' then
      error('patchCode expects hex byte strings for expected and replacement bytes', 2)
    end
    local at = resolve(address)
    local tAddr = nil
    if trampAddr ~= nil and trampAddr ~= 0 then
      tAddr = resolve(trampAddr)
    end
    local tSize = nil
    if trampSize ~= nil then
      if type(trampSize) ~= 'number' or not integer(trampSize) or trampSize < 0 then
        error('patchCode expects non-negative integer trampoline size', 2)
      end
      tSize = integer(trampSize)
    end
    return host.patchCode(at, expectedHex, replacementHex, tAddr, tSize)
  end
end

if host.compareExchangeInteger then
  local integer = math.tointeger
  env.compareExchangeInteger = function(address, expected, desired)
    if type(expected) ~= 'number' or type(desired) ~= 'number' then
      error('compareExchangeInteger expects integer expected and desired values', 2)
    end
    local exp = integer(expected)
    local des = integer(desired)
    if not exp or not des then
      error('compareExchangeInteger expects integer expected and desired values', 2)
    end
    return host.compareExchangeInteger(resolve(address), exp, des)
  end
end

if host.fullAccess then
  local integer = math.tointeger
  env.fullAccess = function(address, size)
    local sz = integer(size)
    if not sz or sz <= 0 then
      error('fullAccess expects a positive integer size', 2)
    end
    return host.fullAccess(resolve(address), sz)
  end
end

if host.pause then
  env.pause = function() return host.pause() end
  env.unpause = function() return host.unpause() end
end

if host.debugSetBreakpoint then
  local integer = math.tointeger
  env.debug_setBreakpoint = function(address, size, trigger, method)
    if address == nil then error('debug_setBreakpoint needs at least an address', 2) end
    local at = resolve(address)
    local trig = trigger == nil and env.bptExecute or integer(trigger)
    if not trig then error('Expected integer breakpoint trigger', 2) end
    if method ~= nil then
      local m = integer(method)
      if not m or m ~= env.bpmDebugRegister then
        error('Only bpmDebugRegister (1) hardware breakpoints are supported', 2)
      end
    end
    local sz
    if size == nil then
      sz = trig == env.bptExecute and 1 or 4
    else
      sz = integer(size)
      if not sz or (sz ~= 1 and sz ~= 2 and sz ~= 4 and sz ~= 8) then
        error('Watchpoint size must be 1, 2, 4, or 8 bytes', 2)
      end
    end
    return host.debugSetBreakpoint(at, sz, trig)
  end
  env.debug_getBreakpointList = function()
    return host.debugGetBreakpointList()
  end
  env.debug_removeBreakpoint = function(address)
    if address == nil then error('Expected breakpoint address', 2) end
    return host.debugRemoveBreakpoint(resolve(address))
  end
  env.debug_getBreakpointHits = function(address)
    local filter = address ~= nil and resolve(address) or nil
    return host.debugGetBreakpointHits(filter)
  end
end

if host.width or host.localBytes then
  local integer, mtype = math.tointeger, math.type
  local unpack, byte = string.unpack, string.byte
  local hostBytes, hostLocalBytes = host.bytes, host.localBytes
  local function bytes(address, count)
    if readOwner == nil and not hostLocalBytes and mtype(address) == 'integer' then
      if address <= 0 then return nil end
      return hostBytes(address, count)
    end
    if hostLocalBytes then
      local cycle = readOwner and readOwner.cycle
      if not cycle or cycle.closed or not cycle.localLine or type(address) ~= 'string' then return nil end
      if type(count) ~= 'number' or not integer(count) then error('Expected integer byte count', 3) end
      return hostLocalBytes(readOwner.index, cycle.localLine, address, count)
    end
    local at = env.getAddressSafe(address)
    if not at or at <= 0 then return nil end
    return hostBytes(at, count)
  end
  local function scalar(width, format, signedFormat)
    return function(address, signed)
      local data
      if readOwner == nil and not hostLocalBytes and mtype(address) == 'integer' then
        if address <= 0 then return nil end
        data = hostBytes(address, width)
      else
        data = bytes(address, width)
      end
      if not data then return nil end
      return (unpack(signed and signedFormat or format, data))
    end
  end
  env.readShortInteger = scalar(1, '<I1', '<i1')
  env.readByte = env.readShortInteger
  env.readSmallInteger = scalar(2, '<I2', '<i2')
  env.readInteger = scalar(4, '<I4', '<i4')
  env.readQword = scalar(8, '<i8')
  if host.width then env.readPointer = host.width == 8 and env.readQword or scalar(4, '<I4') end
  env.readFloat = scalar(4, '<f')
  env.readDouble = scalar(8, '<d')
  env.readBytes = function(address, count, asTable)
    if host.localBytes and count == false then error('Expected integer byte count', 2) end
    local data = bytes(address, count or 1)
    if not data then return nil end
    if asTable then return {byte(data, 1, #data)} end
    return byte(data, 1, #data)
  end
end

-- Only explicit simulations or writable live sessions have a patch function.
if host.patch then
  if host.simulation then env.cheatStarSimulation = true end
  local pack, char, unpack = string.pack, string.char, table.unpack
  local integer = math.tointeger
  local function patch(address, data)
    host.patch(resolve(address), data)
    return true
  end
  env.writeString = function(address, text, wide)
    if type(text) ~= 'string' then error('Expected string', 2) end
    return patch(address, host.encodeString(text, not not wide))
  end
  env.writeBytes = function(address, ...)
    local n, values = select('#', ...), ...
    if n == 1 and type(values) == 'table' then
      n = rawlen(values)
      for k in next, values do
        if type(k) ~= 'number' or not integer(k) or k < 1 or k > n then
          error('Expected dense byte list', 2)
        end
      end
    else
      values = {...}
    end
    if n < 1 or n > 4096 then error('Expected 1..4096 bytes', 2) end
    for i = 1, n do
      local v = rawget(values, i)
      if type(v) ~= 'number' or not integer(v) or v < 0 or v > 255 then error('Invalid byte', 2) end
    end
    patch(address, char(unpack(values, 1, n)))
    return n
  end
  local function scalar(signed, unsigned)
    return function(address, value)
      if type(value) ~= 'number' then error('Expected number', 2) end
      return patch(address, pack(unsigned and value >= 0 and unsigned or signed, value))
    end
  end
  env.writeShortInteger = scalar('<i1', '<I1')
  env.writeByte = env.writeShortInteger
  env.writeSmallInteger = scalar('<i2', '<I2')
  env.writeInteger = scalar('<i4', '<I4')
  env.writeQword = scalar('<i8')
  env.writePointer = host.width == 8 and env.writeQword or env.writeInteger
  env.writeFloat = scalar('<f')
  env.writeDouble = scalar('<d')
  env.memoryrecord_setValue = function(r, value) r.Value = value end
end

local function proxy(data, fallback, assign, length)
  return setmetatable({}, {
    __index = function(_, k)
      local value = data[k]
      if value ~= nil then return value end
      if fallback then return fallback(k) end
    end,
    __newindex = assign or function() error('Read-only Cheat Star record', 2) end,
    __len = length or function() return data.Count or 0 end,
    __metatable = false,
  })
end
local function method(owner, fn)
  return function(first, ...)
    if first == owner then return fn(...) end
    return fn(first, ...)
  end
end
local tree = addressList(host, rows, env, proxy, method, version)
local records = tree.records
local attachAddress = addresses(host, proxy, method)
local attachType, setType = types(env, proxy, method, host.width)
local attachList, getListProperty, setListProperty, copyList, stringList =
  dropdowns(env, proxy, method, tree.row, tree.findName)
if host.width then search(env, host, proxy, method, stringList) end
local toInteger = math.tointeger
local change, readValue, writeCustom, current, invoke
-- Rows whose shown value comes from a script.
local shown = {}
local cycles = {}
-- Callback registration can defer a write until after AA validation returns.
local scope = lifecycle(function()
  if host.allowMutation then host.allowMutation() end
  return current
end, host.raise)
scope.allowMutation = host.allowMutation or function() end
scope.allowWhenRun = host.allowWhenRun or function() end
-- Keep the two CE event globals in managed slots, so every assignment,
-- including replacement by a different cycle, goes through scope.assign.
local hooks = {}
setmetatable(env, {
  __index=hooks, __metatable=false,
  __newindex=function(target, key, value)
    if key == 'onMemRecPreExecute' or key == 'onMemRecPostExecute' then
      scope.assign(hooks, key, value)
    else
      rawset(target, key, value)
    end
  end,
})

local emptyHotkeys = proxy({})
local unpackKeys = table.unpack
local xmlBindings = setmetatable({}, {__mode="k"})
local function bindingProxy(data, codes)
  local state = {}
  local obj = proxy(data, function(k)
    if k == 'Keys' then return {unpackKeys(codes)} end
  end, function(_, k, value)
    if not state.assign then error('XML hotkey requires --allow-hotkey',2) end
    state.assign(k,value)
  end)
  state.data = data
  xmlBindings[obj] = state
  return obj
end
local function attachHotkeys(row, record)
  local bindings = row.bindings
  row.bindings = nil
  row.HotkeyCount, row.Hotkey = 0, emptyHotkeys
  if bindings then
    local items, count = {}, #bindings
    for i, info in ipairs(bindings) do
      local codes = info.Keys
      local data = {ID=info.ID, Owner=record, Action=info.Action, action=info.Action,
                    Value=info.Value, value=info.Value, Description=info.Description}
      items[i-1] = bindingProxy(data, codes)
    end
    row.HotkeyCount = count
    row.Hotkey = proxy(items, nil, nil, function() return count end)
  end
  row.getHotkeyCount = function() return row.HotkeyCount end
  row.getHotkey = method(record, function(i) return row.Hotkey[i] end)
  row.getHotkeyByID = method(record, function(id)
    if type(id) ~= 'number' then return end
    for i=0,row.HotkeyCount-1 do
      if row.Hotkey[i].ID == id then return row.Hotkey[i] end
    end
  end)
end

local function makeRecord(row, index, nested)
  row.Child = proxy({}, function(i)
    if type(i) == 'number' and i >= 0 and i < row.Count then return nested[i] end
  end, nil, function() return row.Count end)
  local function address()
    if row.Index == nil then error('Missing memory record', 2) end
    return host.current(index, false)
  end
  local record, lastValue, notifying
  row.IsReadable = false
  local function value(numerical)
    if row.IsGroupHeader or row.IsAddressGroupHeader then error('Groups have no value', 2) end
    local ok, result, decimal = pcall(readValue, index, row)
    row.IsReadable = ok
    if not ok then error(result, 0) end
    local old = lastValue
    lastValue = result
    if old ~= nil and old ~= result and row.OnValueChanged and not notifying then
      notifying = true
      local owner = scope.owner(row, 'OnValueChanged')
      local success, err
      if owner then
        local callback = row.OnValueChanged
        success, err = pcall(invoke, owner, function() return callback(record, old, result) end, nil, 'OnValueChanged')
      else
        success, err = callAs(nil, row.OnValueChanged, record, old, result)
      end
      notifying = false
      host.check(not success and err)
      if not success then error(err, 0) end
    end
    if numerical then return tonumber(decimal or result) end
    return result
  end
  record = proxy(row, function(k)
    if type(k) == 'number' then return nested[k] end
    if k == 'CurrentAddress' then return address() end
    if host.value and k == 'Value' then return value() end
    if host.value and k == 'NumericalValue' then return value(true) end
    if k == 'Value' or k == 'NumericalValue' then
      error('Live property unavailable offline: '..k, 2)
    end
    return getListProperty(row, k)
  end, function(_, k, value)
    if k == 'Active' then
      change(index, value)
    elseif k == 'Collapsed' then
      if type(value) ~= 'boolean' or row.AlwaysHideChildren or not row.ManualFold then
        error('Manual folding disabled',2)
      end
      row.Collapsed=value
    elseif k == 'Parent' then
      tree.reparent(record, value)
    elseif k == 'IsGroupHeader' or k == 'IsAddressGroupHeader' then
      if type(value) ~= 'boolean' or row.Script or row.Type == 11 then error('Invalid group flag', 2) end
      if value then
        row.IsGroupHeader, row.IsAddressGroupHeader = k == 'IsGroupHeader', k == 'IsAddressGroupHeader'
      else
        row[k] = false
        if row.VarType == 'Group' and not row.IsGroupHeader and not row.IsAddressGroupHeader then
          row.Type, row.VarType, row.VariableType = 2, '4 Bytes', '4 Bytes'
        end
      end
    elseif k == 'Address' then
      row.setAddress(value)
    elseif k == 'OffsetCount' then
      row.setOffsetCount(value)
    elseif k == 'Type' or k == 'VarType' or k == 'VariableType' or k == 'CustomTypeName' then
      setType(row, k, value)
    elseif host.writeRecord and (k == 'Value' or k == 'NumericalValue') then
      if type(value) ~= 'string' and type(value) ~= 'number' then error('Expected number or text', 2) end
      local group = row.IsGroupHeader or row.IsAddressGroupHeader
      if group and not row.RecursiveSetValue then error('Groups have no value', 2) end
      local batch,visited = {},0
      local function collect(r,depth)
        visited=visited+1
        if depth>128 or visited>4096 then error('Group value limit exceeded',2) end
        local item=tree.row(r)
        if not (item.IsGroupHeader or item.IsAddressGroupHeader or item.Script) then
          local slot=tree.slot(r)
          local bytes,at=writeCustom(slot,item,value,row.RecursiveSetValue)
          if bytes~=false then batch[#batch+1]={slot,item,bytes,at} end
        elseif item.Script and not row.RecursiveSetValue then
          error('Script cannot store a value',2)
        end
        if row.RecursiveSetValue then
          for j=0,item.Count-1 do collect(r[j],depth+1) end
        end
      end
      collect(record,0)
      host.writeRecord(batch, value, k == 'NumericalValue', row.RecursiveSetValue)
    elseif k == 'ShowAsBinary' and row.Type == 9 then
      if type(value) ~= 'boolean' then error('Expected boolean ShowAsBinary', 2) end
      row.ShowAsBinary = value
    elseif k == 'ShowAsSigned' or k == 'ShowAsHex' then
      if type(value) ~= 'boolean' then error('Expected boolean '..k, 2) end
      local limit = k == 'ShowAsHex' and 5 or 3
      if not row.Type or (row.Type > limit and not (k == 'ShowAsHex' and row.Type == 8)) then error('Unsupported format for this record', 2) end
      row[k] = value
    elseif k == 'Description' then
      if type(value) ~= 'string' then error('Expected string Description', 2) end
      tree.rename(record, value)
    elseif k == 'Color' then
      local color = toInteger(value)
      if not color or color < -0x80000000 or color > 0xffffffff then error('Invalid Color', 2) end
      row.Color = color
    elseif k == 'NoCheckbox' then
      if type(value) ~= 'boolean' then error('Expected boolean NoCheckbox', 2) end
      row.NoCheckbox = value
    elseif k == 'OnActivate' or k == 'OnDeactivate' or k == 'OnValueChanged' then
      if value ~= nil and type(value) ~= 'function' then error('Expected callback or nil', 2) end
      scope.assign(row, k, value, k == 'OnValueChanged' and function() lastValue = nil end or nil)
    elseif k == 'OnGetDisplayValue' then
      if value ~= nil and type(value) ~= 'function' then error('Expected callback or nil', 2) end
      scope.assign(row, k, value)
      shown[index] = value and row or nil
    elseif not setListProperty(row, k, value) then
      error('Read-only Cheat Star record', 2)
    end
  end)
  row.getActive = function() return row.Active end
  row.setActive = method(record, function(value) return change(index, value) end)
  attachType(row, record)
  attachList(row)
  row.getScript = function() return row.Script end
  if host.value then row.getValue = function() return value() end end
  if host.writeRecord then row.setValue = method(record, function(v) record.Value = v end) end
  row.getCurrentAddress = address
  row.getDescription = function() return row.Description end
  row.setDescription = method(record, function(name) record.Description = name end)
  attachHotkeys(row, record)
  attachAddress(row, record, index)
  row.getChild = method(record, function(i) return row.Child[i] end)
  row.getChildCount = function() return row.Count end
  return record
end
tree.start(makeRecord, copyList)

env.memoryrecord_getID = function(r) return r.ID end
env.memoryrecord_getDescription = function(r) return r.Description end
env.memoryrecord_setDescription = function(r,name) r.Description = name end
env.memoryrecord_setColor = function(r,color) r.Color = color end
env.memoryrecord_getAddress = function(r)
  local at = r.CurrentAddress
  if r.OffsetCount == 0 then return at end
  local path = {host.current(tree.slot(r), true)}
  for i = 0, r.OffsetCount-1 do path[i+2] = r.Offset[i] end
  return at, path
end
env.memoryrecord_setAddress = function(r, address, ...) r.setAddress(address, {...}) end
env.memoryrecord_getType = function(r) return r.Type end
env.memoryrecord_getScript = function(r) return r.Script end
env.memoryrecord_getValue = function(r) return r.Value end
env.memoryrecord_isActive = function(r) return r.Active end
-- Transitions and callbacks live only in this VM. The caller precompiled
-- every allowed script. No lookup can add a program to the private map.
local chunks, changes, depth = 0, 0, 0
local busy, order, path = {}, {}, {}
local join = table.concat
local closing
local function selector(index)
  return 'Record #'..tostring(rows[index+1].ID)..'@'..index
end
local function origin(owner)
  return owner and (selector(owner.index)..' '..owner.label) or 'Table block at line 1'
end
invoke = function(owner, callback, sender, event)
  scope.check()
  local caller, syntax, previous = env.memrec, env.syntaxcheck, current
  current = owner
  env.memrec, env.syntaxcheck = owner and records[owner.index] or nil, false
  host.enter()
  local ok, result = callAs(owner, function()
    if owner and owner.part then host.bind(owner.index, owner.part) end
    return callback(sender)
  end)
  env.memrec, env.syntaxcheck, current = caller, syntax, previous
  host.leave()
  host.check(not ok and result)
  if not ok or scope.failure then
    scope.raise(event..' ('..origin(owner)..')', result)
  end
  return result
end
readValue, writeCustom = custom(host,env,proxy,method,scope,invoke)
streams(host,env,method)
local virtuals, timerOwner, finish, forms = virtual(host, method, stringList, scope, invoke)
local keys = hotkeys(virtuals, host, env, clock, method, scope, invoke)
local dispatch, pump, pumpLive, resetTimers = timers(env, clock, method, scope, invoke, timerOwner, keys, host)
-- Windows stay usable while a script works, even inside another callback.
virtuals.processMessages = function()
  local errors = forms.service()
  if #errors > 0 then error(errors[1], 0) end
  return pump()
end
host.virtuals = {}
for name, value in pairs(virtuals) do
  env[name] = value
  if type(value)=='function' then host.virtuals[value] = true end
end

local function execute(index, wanted)
  local record = records[index]
  local program, cycle = host.programs[index], cycles[index]
  if wanted and program.localData then
    host.localState(index, true)
    scope.own(current, function() host.localState(index, false) end)
  end
  if program.assembly then
    local ok, info, err = host.execLuaAA(program.assembly, wanted, cycle.aaInfo, index)
    host.check()
    if not ok then error(err, 0) end
    cycle.aaInfo = wanted and info or nil
    chunks = chunks + #program[wanted]
    return
  end
  for _, part in ipairs(program[wanted]) do
    local ok, result
    if part.assertion ~= nil then
      ok, result = pcall(host.assertAA, index, part.assertion)
    else
      current = {index=index, part=part.index, label=part.label, cycle=cycles[index]}
      host.bind(index, part.index)
      env.memrec, env.syntaxcheck = record, false
      chunks = chunks + (part.chunks or 1)
      if program.localData then cycle.localLine = part.line end
      ok, result = callAs(current, part.run)
    end
    host.check(not ok and result)
    if not ok or scope.failure then scope.raise(part.label, result) end
    if result ~= nil and result ~= '' then
      if not host.execLuaAA then
        error('Auto Assembler output from Lua is unsupported', 0)
      end
      if type(result) ~= 'string' then
        error('Auto Assembler output from Lua must be a string', 0)
      end
      local aaOk, _, aaErr = host.execLuaAA(result, wanted, nil, index)
      host.check()
      if not aaOk then error(aaErr, 0) end
    end
  end
  -- Zero denotes a fully enabled record between blocks. A stopped cycle
  -- loses access before its post hooks and cannot follow a later activation.
  if program.localData then cycle.localLine = wanted and 0 or nil end
end

-- Record hooks run with the target's memrec, even when installed elsewhere.
local function notify(target, key, stage, ...)
  local owner, prior = scope.owner(target, key), scope.failure
  local ok, result = callAs(owner, target[key], ...)
  host.check(not ok and result)
  if not ok or scope.failure ~= prior then
    local source = owner and (' ('..origin(owner)..')') or ''
    local frame = key..stage..source
    if not prior then scope.raise(frame, result) end
    if result == prior then error(prior, 0) end
    error(frame..': '..tostring(result), 0)
  end
  return result
end

-- Records the activation order, so a failed transition can be undone.
local started, startOrder
local function enable(index)
  execute(index,true)
  local cycle = cycles[index]
  cycle.enabled = true
  if started then startOrder[#startOrder+1] = {index=index, cycle=cycle} end
end
local function disable(index)
  execute(index,false)
  cycles[index].enabled = false
end

-- Only allowlisted children participate. Roll back a veto in reverse order.
-- A fatal script error discards the entire private VM and image.
local function executeTree(index, wanted, changed)
  local program, row = host.programs[index], rows[index+1]
  -- A parent remains enabled throughout both child traversals.
  if wanted then
    enable(index)
    row.Active=true
  end
  if changed~=false and (wanted and program.activate or not wanted and program.deactivate) then
    changed=changed or {}
    local first=#changed+1
    for _,child in ipairs(program.children) do
      local item=rows[child+1]
      if not item then error('Group child was deleted',0) end
      if item.Active~=wanted then
        local mark=#changed+1
        local ok,cause=change(child,wanted,true,changed)
        if not ok then
          for j=#changed,first,-1 do
            if not change(changed[j],not wanted,true,false) then
              error('Group rollback vetoed by '..selector(changed[j]),0)
            end
            changed[j]=nil
          end
          if wanted then
            disable(index)
            row.Active=false
          end
          return cause or ('Group transition vetoed by '..selector(child))
        end
        -- Record the actual execution order, including nested parents.
        table.insert(changed,wanted and mark or #changed+1,child)
      end
    end
  end
  if not wanted then disable(index) end
end

local function perform(index, wanted, callerID, callerIndex, changed)
  local record, row = records[index], rows[index+1]
  local callback = wanted and 'OnActivate' or 'OnDeactivate'
  if env.onMemRecPreExecute then notify(hooks, 'onMemRecPreExecute', '', record, wanted) end
  if row[callback] and notify(row, callback, ' before', record, true, row.Active) ~= true then return false end
  local ok, err = pcall(executeTree, index, wanted, changed)
  local veto = ok and err
  if veto then ok=false end
  host.check(not ok and err)
  env.memrec, env.syntaxcheck = record, false
  if ok then
    row.Active = wanted
    if host.programs[index].hideInactive then row.Collapsed = not wanted end
    if index ~= host.root then host.dependency(callerID,row.ID,wanted,closing,callerIndex,index) end
    if wanted and not host.persistentLive then order[#order+1] = index end
  end
  local function post()
    if env.onMemRecPostExecute then notify(hooks, 'onMemRecPostExecute', '', record, wanted, ok) end
    if row[callback] then notify(row, callback, ' after', record, false, row.Active) end
  end
  if ok then
    post()
  else
    row.Active = not wanted
    -- Post hooks must see the failed state, but cannot replace its cause.
    local primary = scope.failure or tostring(err)
    local notified, secondary = pcall(post)
    host.check(not notified and secondary)
    if not notified and secondary ~= primary then
      primary = primary..'\nAlso failed: '..tostring(secondary)
    end
    if veto and notified then return false,primary end
    scope.failure = primary
    error(primary, 0)
  end
  return true
end

-- Only the outer transition commits new activation lifetimes. A post hook
-- can still fail after Active became visible to nested script callbacks.
local dirty
if host.persistentLive then dirty = {} end
-- Run [DISABLE] for every record this transition enabled, newest first. A
-- record whose [DISABLE] fails stays active: its effects are still in place.
-- Returns a description of those failures.
local function rollbackStarts()
  if not started then return end
  local starts, undo, failures = started, startOrder, {}
  started, startOrder = nil, nil
  local failure, failureErr = scope.failure, scope.failure_err
  local caller, syntax, previous = env.memrec, env.syntaxcheck, current
  depth, changes = depth+1, 0
  for i = #undo, 1, -1 do
    local index, cycle = undo[i].index, undo[i].cycle
    local row = rows[index+1]
    if row and cycle.enabled and cycles[index] == cycle then
      scope.failure, scope.failure_err = nil, nil
      busy[index], path[depth] = true, row.ID
      current = {index=index, cycle=cycle, label='Disable'}
      env.memrec, env.syntaxcheck = records[index], false
      host.enter()
      local ok, err = pcall(disable, index)
      host.leave()
      busy[index], path[depth] = nil, nil
      if not ok or scope.failure then
        row.Active, starts[index] = true, nil
        failures[#failures+1] = selector(index)..' Disable: '..(scope.failure or tostring(err))
      end
    end
  end
  depth = depth-1
  env.memrec, env.syntaxcheck, current = caller, syntax, previous
  scope.failure, scope.failure_err = failure, failureErr
  for index, entry in pairs(starts) do
    if cycles[index] == entry.cycle then
      local row = rows[index+1]
      if row then row.Active, row.Collapsed = false, entry.collapsed end
      cycles[index] = nil
      pcall(scope.close, entry.cycle)
    end
  end
  if #failures > 0 then return 'Rollback failed: '..join(failures, '; ') end
end

change = function(index, wanted, internal, changed)
  local row = rows[index+1]
  if not row then error('Memory record was deleted', 2) end
  if type(wanted) ~= 'boolean' then error('Active expects a boolean', 2) end
  scope.check()
  if row.Active == wanted then return true end
  -- Use the same stable slots as the dependency log, even after reparenting.
  local step = host.qualified and (tostring(row.ID)..'@'..index) or row.ID
  if busy[index] then
    error('Cyclic activation of record #'..row.ID..'@'..index..' ('..join(path,' -> ')..' -> '..step..')', 0)
  end
  if host.persistentLive and not host.programs[index] and host.prepareProgram then
    host.prepareProgram(index)
  end
  if not host.programs[index] or (not internal and (index == host.root or not host.programs[index].direct)) then
    error(selector(index)..' is not an allowed Lua dependency', 2)
  end
  if closing and wanted then error('Cannot activate a record during cleanup', 2) end
  if depth >= 16 or changes >= 256 then error('Record transition limit exceeded', 2) end
  if dirty then
    dirty[index] = true
    if depth == 0 then started, startOrder = {}, {} end
  end
  depth, changes, busy[index] = depth+1, changes+1, true
  path[depth] = step
  local caller, syntax, previous = env.memrec, env.syntaxcheck, current
  if wanted then
    cycles[index] = scope.new()
    if started then started[index] = {cycle=cycles[index], collapsed=row.Collapsed} end
  end
  local cycle = cycles[index]
  local phase = wanted and 'Enable' or 'Disable'
  current = {index=index, cycle=cycle, label=phase}
  host.enter()
  env.memrec, env.syntaxcheck = records[index], false
  local callerID = previous and rows[previous.index+1].ID or nil
  local ok, result, veto = pcall(perform, index, wanted, callerID, previous and previous.index, changed)
  env.memrec, env.syntaxcheck, current = caller, syntax, previous
  host.leave()
  -- Discard a failed or vetoed start and close a finished stop,
  -- while keeping the running cycle after a vetoed stop.
  -- An enabled record that failed later is undone by the outer transition.
  if not row.Active and cycle and not (started and cycle.enabled) then
    cycles[index] = nil
    pcall(scope.close, cycle)
  end
  path[depth], busy[index], depth = nil, nil, depth-1
  host.check(not ok and result)
  if depth == 0 and started then
    if not ok or not result or scope.failure then
      local problem = rollbackStarts()
      if problem then
        local primary = scope.failure or (not ok and tostring(result)) or veto or 'Activation vetoed'
        scope.failure, ok = primary..'\n'..problem, false
      end
    end
    started, startOrder = nil, nil
  end
  if not ok or scope.failure then
    local frame = (closing and 'Cleanup ' or '')..selector(index)..' '..phase
    scope.raise(frame, result, true)
  end
  return result,veto
end

local function arm(index)
  local row = rows[index+1]
  for i=0,row.HotkeyCount-1 do
    local binding = row.Hotkey[i]
    local action = binding.Action
    keys.arm(binding, xmlBindings[binding], index, function() return rows[index+1] == row end, function()
      if action >= 5 then
        host.hotkeyValue(index, i, row)
        return true
      end
      return change(index, action == 3 or (action == 0 and not row.Active), true)
    end)
  end
end

local function run()
  for _, index in ipairs(host.hotkeySlots) do arm(index) end
  for _, tab in ipairs(host.init or {}) do
    chunks = chunks+1
    local ok, err = pcall(tab.run)
    host.check()
    if not ok or scope.failure then scope.raise('Table block at line '..tab.line, err) end
  end
  if host.targetPhase == true then
    if host.root ~= nil then
      local ok,cause = change(host.root, true, true)
      if not ok then error(cause or 'Root activation vetoed by '..selector(host.root)..' OnActivate before', 0) end
    end
    dispatch()
    scope.check()
    finish()
    return chunks
  elseif host.targetPhase == false then
    if host.root ~= nil then
      local row = rows[host.root+1]
      if row then
        row.Active = true
        cycles[host.root] = scope.new()
      end
      local ok,cause = change(host.root, false, true)
      if not ok then error(cause or 'Root deactivation vetoed by '..selector(host.root)..' OnDeactivate before', 0) end
    end
    dispatch()
    scope.check()
    finish()
    return chunks
  end
  if host.root ~= nil then
    local ok,cause = change(host.root, true, true)
    if not ok then error(cause or 'Root activation vetoed by '..selector(host.root)..' OnActivate before', 0) end
  end
  dispatch()
  if host.root ~= nil then
    local ok,cause = change(host.root, false, true)
    if not ok then error(cause or 'Root deactivation vetoed by '..selector(host.root)..' OnDeactivate before', 0) end
  end
  -- Release still-active dependencies in reverse order of successful activation.
  closing = true
  for i = #order, 1, -1 do
    local index = order[i]
    if rows[index+1].Active then
      local ok,cause = change(index, false, true)
      if not ok then error(cause or 'Cleanup vetoed by '..selector(index)..' OnDeactivate before', 0) end
    end
  end
  scope.check()
  finish()
  return chunks
end
local aliases = {}
for name, fn in pairs(env) do
  if type(fn)=='function' and not standard[name] then
    local first = name:sub(1,1)
    aliases[(first==first:upper() and first:lower() or first:upper())..name:sub(2)] = fn
  end
end
for name, fn in pairs(aliases) do env[name] = fn end
for _, suffix in ipairs({'', 'Module', 'Unique', 'ModuleUnique'}) do
  local fn = env['AOBScan'..suffix]
  if fn then env['aobScan'..suffix] = fn end
end
if host.persistentLive then
  local function flushChanges()
    for index in pairs(dirty) do
      local row = rows[index+1]
      host.recordState(index, row ~= nil and row.Active == true)
      dirty[index] = nil
    end
  end
  host.liveOps = {
    init = function()
      scope.failure, scope.failure_err = nil, nil
      for _, index in ipairs(host.hotkeySlots or {}) do arm(index) end
      for _, tab in ipairs(host.init or {}) do
        chunks = chunks + 1
        local ok, err = pcall(tab.run)
        host.check(not ok and err)
        if not ok or scope.failure then scope.raise('Table block at line '..tab.line, err) end
      end
      scope.check()
      flushChanges()
      return chunks
    end,
    execute = function(index, wanted)
      scope.failure, scope.failure_err = nil, nil
      changes, depth = 0, 0
      local row = rows[index+1]
      if not row then error('Memory record was deleted', 0) end
      local ok, cause = change(index, wanted, true)
      if not ok then
        error(cause or (selector(index)..(wanted and ' activation' or ' deactivation')..' vetoed'), 0)
      end
      scope.check()
      return true
    end,
    pumpTimers = function()
      scope.failure, scope.failure_err = nil, nil
      local errors = forms.service()
      for _, message in ipairs(pumpLive()) do errors[#errors+1] = message end
      return errors
    end,
    publishForms = forms.publish,
    -- Texts by table slot, or nil when no row has a callback. A callback that
    -- fails or returns false leaves the usual value of its row.
    displayValues = function()
      if not next(shown) then return nil end
      scope.failure, scope.failure_err = nil, nil
      local list, texts = {}, {}
      for index, row in pairs(shown) do
        -- Check `rows[index+1] == row` first: deleted rows carry a throwing
        -- metatable that raises on any field read.
        if rows[index+1] == row and row.OnGetDisplayValue then list[#list+1] = index
        else shown[index] = nil end
      end
      for _, index in ipairs(list) do
        local row = rows[index+1]
        local callback = row and row.OnGetDisplayValue
        if callback then
          scope.failure, scope.failure_err = nil, nil
          local usual = '<script>'
          if not row.Script then
            local ok, value = pcall(readValue, index, row)
            usual = ok and value or '??'
          end
          local ok, text = pcall(invoke, scope.owner(row, 'OnGetDisplayValue'), function()
            local use, text = callback(records[index], usual)
            return use and text
          end, nil, 'OnGetDisplayValue')
          host.check(not ok and text)
          scope.failure, scope.failure_err = nil, nil
          if ok and (type(text) == 'string' or type(text) == 'number') then
            texts[index] = tostring(text):sub(1, 1024)
          end
        end
      end
      return next(shown) and texts or nil
    end,
    clearFailure = function()
      scope.failure, scope.failure_err = nil, nil
      resetTimers()
      for k in pairs(busy) do busy[k] = nil end
      for k in pairs(path) do path[k] = nil end
      depth, changes = 0, 0
      current = nil
      env.memrec, env.syntaxcheck = nil, false
      -- A watchdog abort may have skipped the normal transition epilogue.
      local problem = rollbackStarts()
      for idx, cyc in pairs(cycles) do
        if not rows[idx+1] or not rows[idx+1].Active then
          cycles[idx] = nil
          pcall(scope.close, cyc)
        end
      end
      flushChanges()
      return problem
    end,
  }
end
return env, run
