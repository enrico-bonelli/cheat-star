-- Cheat Engine's functions for games on Mono and IL2CPP. `host.mono` asks the
-- game's own runtime. As in Cheat Engine, a missing class or method is nil or
-- 0, so that scripts can test for it.
local env, host, resolve = ...
local ask = host.mono

local function given(handle)
  handle = math.tointeger(tonumber(handle))
  if handle and handle ~= 0 then return handle end
end
-- Only the last argument counts where old versions also took the domain.
local function last(...)
  return given((select(select('#', ...), ...)))
end

env.LaunchMonoDataCollector = function()
  if not ask('launch') then return 0 end
  env.monopipe = env.monopipe or { IL2CPP = ask('il2cpp') }
  env.mono_AttachedProcess = host.pid
  return 1
end
env.mono_isil2cpp = function() return ask('il2cpp') end

env.mono_enumDomains = function() return ask('domains') end
env.mono_setCurrentDomain = function(domain)
  ask('setDomain', given(domain) or 0)
  return true
end
env.mono_enumAssemblies = function()
  local list = {}
  for i, image in ipairs(ask('images')) do list[i] = image.assembly end
  return list
end
env.mono_getImageFromAssembly = function(assembly)
  for _, image in ipairs(ask('images')) do
    if image.assembly == assembly then return image.image end
  end
end
env.mono_image_get_name = function(handle)
  for _, image in ipairs(ask('images')) do
    if image.image == handle then return image.name end
  end
end
env.mono_image_enumClasses = function(image)
  return given(image) and ask('classes', image)
end
env.mono_image_findClass = function(image, namespace, name)
  if not given(image) then return 0 end
  for _, class in ipairs(ask('classes', image)) do
    if class.classname == name and class.namespace == (namespace or '') then
      return class.class
    end
  end
  return 0
end

env.mono_findClass = function(namespace, name)
  if name == nil then namespace, name = '', namespace end
  return ask('findClass', tostring(namespace or ''), tostring(name))
end
local function described(field)
  return function(class)
    return given(class) and ask('class', class)[field]
  end
end
env.mono_class_getName = described('classname')
env.mono_class_getNamespace = described('namespace')
env.mono_class_getFullName = described('fullname')
local function class_call(name, truth)
  return function(class)
    if not given(class) then return end
    local value = ask('ask', class, name)
    if truth then return value & 0xFF ~= 0 end
    return value
  end
end
env.mono_class_getParent = class_call('class_get_parent')
env.mono_class_getImage = class_call('class_get_image')
env.mono_class_isenum = class_call('class_is_enum', true)
env.mono_class_isvaluetype = class_call('class_is_valuetype', true)
env.mono_class_isEnum = env.mono_class_isenum
env.mono_class_isValueType = env.mono_class_isvaluetype
env.mono_class_instanceSize = function(class)
  local size = class_call('class_instance_size')(class)
  return size and size & 0xFFFFFFFF
end
env.mono_class_getNestingType = function(class)
  return class_call(ask('il2cpp') and 'class_get_declaring_type' or 'class_get_nesting_type')(class)
end
env.mono_class_getVTable = function(...)
  local class = last(...)
  return class and ask('header', class)
end
env.mono_class_getStaticFieldAddress = function(...)
  local class = last(...)
  return class and ask('static', class) or 0
end
env.mono_class_enumFields = function(class, parents)
  return given(class) and ask('fields', class, parents and true or false)
end
env.mono_class_enumMethods = function(class, parents)
  return given(class) and ask('methods', class, parents and true or false)
end
env.mono_class_findMethod = function(class, name)
  return given(class) and ask('findMethod', class, name) or 0
end
env.mono_class_findInstancesOfClassListOnly = function(...)
  local class = last(...)
  return class and ask('instances', class) or {}
end

env.mono_findMethod = function(namespace, class, name)
  return env.mono_class_findMethod(env.mono_findClass(namespace, class), name)
end
env.mono_method_getName = function(method)
  return given(method) and ask('methodName', method)
end
env.mono_method_getClass = class_call('method_get_class')
env.mono_method_getSignature = function(method)
  if not given(method) then return end
  local s = ask('signature', method)
  local types, names = {}, {}
  for i, p in ipairs(s.parameters) do types[i], names[i] = p.typename, p.name end
  return table.concat(types, ','), names, s.returntype
end
env.mono_method_get_parameters = function(method)
  return given(method) and ask('signature', method)
end
env.mono_compile_method = function(method)
  return given(method) and ask('compile', method) or 0
end
env.mono_getJitInfo = function(address)
  return ask('code', resolve(address))
end

env.mono_object_getClass = function(address)
  local class = ask('objectClass', resolve(address))
  if class then return class, ask('class', class).classname end
end
env.mono_string_readString = function(object)
  object = given(object)
  if not object then return end
  -- Two pointers, the length, then UTF-16 text.
  local at = object + 2 * host.width
  local length = env.readInteger(at)
  if not length or length < 0 then return end
  if length == 0 then return '' end
  return env.readString(at + 4, math.min(length, 2000) * 2, true)
end
