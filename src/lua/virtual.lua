-- Session-local CE components. No desktop, clipboard, or file system access.
local host, method, stringList, scope, invoke = ...
local stats = {components=0, events=0, dialogs=0, clipboard_writes=0}
host.virtualStats = stats
local api = {
  caNone=0, caHide=1, caFree=2, caMinimize=3,
  alNone=0, alTop=1, alBottom=2, alLeft=3, alRight=4, alClient=5,
  mtWarning=0, mtError=1, mtInformation=2, mtConfirmation=3,
  mbYes=0, mbNo=1, mbOK=2, mbCancel=3, mbAbort=4, mbRetry=5, mbIgnore=6,
  mbAll=7, mbNoToAll=8, mbYesToAll=9, mbHelp=10, mbClose=11,
  mrNone=0, mrOK=1, mrCancel=2, mrAbort=3, mrRetry=4, mrIgnore=5,
  mrYes=6, mrNo=7, mrAll=8, mrNoToAll=9, mrYesToAll=10,
}
local clipboard = host.clipboard or ''
function api.readFromClipboard()
  stats.used = true
  if host.uiPrompt then
    local text = host.uiPrompt('read_clipboard')
    if type(text) == 'string' then
      clipboard = text
      return text
    end
  end
  return clipboard
end
function api.writeToClipboard(text)
  if type(text) ~= 'string' or #text > 1024*1024 then error('Expected clipboard text up to 1 MiB', 2) end
  stats.used, stats.clipboard_writes = true, stats.clipboard_writes+1
  clipboard = text
  if host.uiPrompt then
    host.uiPrompt('write_clipboard', text)
  end
end

-- A script catching a replay error must not consume the next reply.
local replies, failure = host.responses
local function reject(reason)
  failure = failure or ('Dialog #'..stats.dialogs..': '..reason)
  error(failure, 3)
end
local function reply(kind)
  if failure then error(failure, 3) end
  stats.used, stats.dialogs = true, stats.dialogs+1
  if stats.dialogs > 256 then reject('dialog limit exceeded') end
  if not replies then return nil end
  local item = replies[stats.dialogs]
  if not item then reject('missing '..kind..' response') end
  if item.cancel then return nil end
  if item[kind] == nil then reject('expected '..kind..' response') end
  return item[kind]
end
local function finish()
  if failure then error(failure, 2) end
  if replies and stats.dialogs ~= #replies then error('Unused dialog responses', 2) end
end
function api.inputQuery(caption, prompt, defaultValue)
  if host.uiPrompt then
    stats.used, stats.dialogs = true, stats.dialogs+1
    return host.uiPrompt(
      'input',
      caption ~= nil and tostring(caption) or '',
      prompt ~= nil and tostring(prompt) or '',
      defaultValue ~= nil and tostring(defaultValue) or ''
    )
  end
  return reply('input')
end
function api.showSelectionList(title, caption, list)
  if host.uiPrompt then
    stats.used, stats.dialogs = true, stats.dialogs+1
    local items = {}
    if type(list) == 'table' then
      if type(list.Count) == 'number' then
        for i = 0, list.Count - 1 do
          items[#items + 1] = tostring(list[i] or '')
        end
      else
        for i = 1, #list do
          items[#items + 1] = tostring(list[i] or '')
        end
      end
    end
    local idx = host.uiPrompt(
      'selection',
      title ~= nil and tostring(title) or '',
      caption ~= nil and tostring(caption) or '',
      items
    )
    if type(idx) ~= 'number' then return -1, '' end
    local i = math.tointeger(idx)
    if not i or i < 0 or i >= #items then return -1, '' end
    return i, items[i + 1]
  end
  local index = reply('selection')
  if index == nil then return -1, '' end
  if type(list)~='table' or type(list.Count)~='number' or index>=list.Count then
    reject('selection out of range')
  end
  return index, list[index]
end
local buttons = {
  yes={0,6}, no={1,7}, ok={2,1}, cancel={3,2}, abort={4,3},
  retry={5,4}, ignore={6,5}, all={7,8}, notoall={8,9}, yestoall={9,10},
}
local buttonNames = {
  [0]='yes', [1]='no', [2]='ok', [3]='cancel', [4]='abort',
  [5]='retry', [6]='ignore', [7]='all', [8]='notoall', [9]='yestoall',
  [10]='help', [11]='close',
}
function api.messageDialog(...)
  local first, second, third = ...
  local hasTitle = type(second)=='string'
  local start = hasTitle and 4 or 3
  local offered, offeredNames = {}, {}
  for i=start,select('#',...) do
    local code = select(i,...)
    if code ~= nil and not offered[code] then
      offered[code] = true
      local name = buttonNames[code]
      if name then offeredNames[#offeredNames+1] = name end
    end
  end
  if not next(offered) then
    offered[api.mbOK] = true
    offeredNames[1] = 'ok'
  end
  local answer
  if host.uiPrompt then
    stats.used, stats.dialogs = true, stats.dialogs+1
    local title = hasTitle and tostring(first) or ''
    local message = hasTitle and tostring(second) or (first ~= nil and tostring(first) or '')
    local kind = hasTitle and (math.tointeger(third) or api.mtInformation) or (math.tointeger(second) or api.mtInformation)
    answer = host.uiPrompt('message', title, message, kind, offeredNames)
    if type(answer) == 'string' then answer = answer:lower() end
    if answer == 'close' then return api.mrCancel end
    if answer == 'help' then return api.mrNone end
  else
    answer = reply('message')
  end
  if not answer then
    if offered[api.mbNo] and not offered[api.mbCancel] then return api.mrNo end
    return api.mrCancel
  end
  local pair = buttons[answer]
  if not pair or not offered[pair[1]] then
    if host.uiPrompt then
      if offered[api.mbNo] and not offered[api.mbCancel] then return api.mrNo end
      return api.mrCancel
    end
    reject('message button not offered')
  end
  return pair[2]
end

local live, remove = {}, table.remove
local function state(object)
  local s = live[object]
  if not s then error('Invalid or destroyed virtual component', 3) end
  return s
end
local function timerOwner(owner)
  if not live[owner] then error('Timer component owners unavailable offline', 3) end
  return live[owner].timers
end
local function detach(children, child)
  for i, current in ipairs(children) do
    if current == child then remove(children, i) return end
  end
end
local function destroy(object)
  local s = live[object]
  if not s then return end
  if s.builtin then error('Cannot destroy a main form component', 2) end
  while #s.owned > 0 do destroy(s.owned[#s.owned]) end
  for timer in pairs(s.timers) do timer.destroy() end
  if s.lines then pcall(s.lines.destroy) end
  if s.owner then detach(state(s.owner).owned, object) end
  if s.parent then detach(state(s.parent).children, object) end
  for _, child in ipairs(s.children) do state(child).parent = nil end
  live[object] = nil
end
local function parent(object, target)
  local s = state(object)
  if s.parent == target then return end
  local node = target
  while node ~= nil do
    if node == object then error('Cyclic virtual component parent', 3) end
    node = state(node).parent
  end
  if s.parent then detach(state(s.parent).children, object) end
  s.parent = target
  if target then
    local children = state(target).children
    children[#children+1] = object
  end
end

local events = {OnClick=true, OnChange=true, OnShow=true, OnHide=true, OnClose=true}
local function event(object, key)
  local s = state(object)
  local fn = s.props[key]
  if not fn then return end
  if s.active[key] then error('Recursive component event '..key, 3) end
  if stats.events >= 4096 then error('Component event limit exceeded', 3) end
  stats.used, stats.events, s.active[key] = true, stats.events+1, true
  local ok, value = pcall(invoke, scope.owner(s.props, key), fn, object, key)
  s.active[key] = nil
  if not ok then error(value, 0) end
  return value
end

local function component(kind, owner, visible, builtin)
  local o
  if owner ~= nil then o = state(owner) end
  local depth = o and o.depth+1 or 1
  if depth > 32 then error('Component depth limit exceeded', 3) end
  if not builtin then
    if stats.components >= 512 then error('Component creation limit exceeded', 3) end
    stats.used, stats.components = true, stats.components+1
  end
  local object, methods = {}, {}
  local props = {Name='', Caption='', Text='', Enabled=true, Visible=visible~=false,
    Left=0, Top=0, Width=0, Height=0, Font={Name='', Size=10, Color=0, Style=''},
    ClassName='T'..kind, Tag=0}
  local s = {owner=owner, props=props, owned={}, children={}, timers={}, depth=depth,
    builtin=builtin, active={}}
  live[object] = s
  if o then o.owned[#o.owned+1] = object end
  if kind=='Memo' then s.lines = stringList('') end
  if kind=='ProgressBar' then props.Min, props.Max, props.Position = 0,100,0 end
  local function read(_, key)
    if key=='destroy' then return methods.destroy end
    state(object)
    if key=='Owner' then return owner end
    if key=='Parent' then return s.parent end
    if key=='ComponentCount' then return #s.owned end
    if key=='ControlCount' or key=='Count' then return #s.children end
    if key=='Lines' then return s.lines end
    if key=='Text' and s.lines then return s.lines.Text end
    if type(key)=='number' then return s.children[key+1] end
    if methods[key] then return methods[key] end
    return props[key]
  end
  local function assign(_, key, value)
    state(object)
    if key=='Parent' then return parent(object,value) end
    if type(key)~='string' or methods[key] or key=='Owner' or key=='ClassName'
        or key=='ControlCount' or key=='ComponentCount' or key=='Count' or key=='Lines' then
      error('Read-only virtual component property', 2)
    end
    if events[key] then
      if value~=nil and type(value)~='function' then error('Expected event callback or nil', 2) end
      return scope.assign(props, key, value)
    end
    if key=='Visible' or key=='Enabled' then
      if type(value)~='boolean' then error('Expected boolean for '..key,2) end
    end
    if read(object,key)==value then return end
    if key=='Text' and s.lines then s.lines.Text=value else props[key]=value end
    if key=='Text' then event(object,'OnChange') end
    if key=='Visible' then event(object,value and 'OnShow' or 'OnHide') end
  end
  setmetatable(object,{__index=read,__newindex=assign,__metatable=false})
  methods.destroy = function() destroy(object) end
  methods.show = function() object.Visible=true end
  methods.Show = methods.show
  methods.hide = function() object.Visible=false end
  methods.Hide = methods.hide
  methods.bringToFront = function() object.Visible=true end
  methods.close = function()
    local action = event(object,'OnClose')
    if not live[object] or action==api.caNone then return end
    if action==api.caFree then destroy(object)
    elseif action==api.caMinimize then object.WindowState='wsMinimized'
    else object.Visible=false end
  end
  methods.doClick = function() if object.Enabled then return event(object,'OnClick') end end
  methods.click = methods.doClick
  methods.setFocus = function() object.Focused=true end
  methods.selectAll = function() object.SelStart,object.SelLength = 0,#object.Text end
  methods.SelectAll = methods.selectAll
  methods.getComponent = method(object,function(i) return state(object).owned[i+1] end)
  methods.getControl = method(object,function(i) return state(object).children[i+1] end)
  methods.findComponent = method(object,function(name)
    for _, child in ipairs(state(object).owned) do
      if child.Name==name then return child end
    end
  end)
  if kind=='MenuItem' then
    methods.add = method(object,function(child) parent(child,object) end)
    props.Items=object
  elseif kind=='OpenDialog' or kind=='SaveDialog' then
    props.FileName,props.Title,props.Filter='','',''
    methods.execute = function()
      state(object)
      local filename = reply(kind=='OpenDialog' and 'open' or 'save')
      if filename==nil then return false end
      object.FileName=filename
      return true
    end
  elseif owner~=nil then parent(object,owner) end
  return object
end

function api.createForm(visible) return component('Form',nil,visible) end
for _, kind in ipairs({'Button','Label','Panel','Edit','Memo','ProgressBar','MenuItem','OpenDialog','SaveDialog'}) do
  api['create'..kind] = function(owner) return component(kind,owner,true) end
end
local main = component('Form',nil,true,true)
main.Name = 'MainForm'
main.Menu = component('MenuItem',main,true,true)
for _, name in ipairs({'Splitter1','Panel4','Panel5','CommentButton'}) do
  local kind = name=='Splitter1' and 'Splitter' or name=='CommentButton' and 'Button' or 'Panel'
  local child = component(kind,main,true,true)
  child.Name, main[name] = name, child
end
api.MainForm = main
function api.getMainForm()
  stats.used=true
  return main
end
local memoryView = component('Form',nil,false,true)
memoryView.Name = 'MemoryBrowser'
memoryView.Caption = 'Memory Viewer'
local disasmView = component('Disassemblerview',memoryView,true,true)
disasmView.Name = 'DisassemblerView'
disasmView.SelectedAddress, disasmView.SelectedAddress2, disasmView.TopAddress = 0, 0, 0
disasmView.ShowSymbols, disasmView.ShowModuleNames = true, true
local hexView = component('Hexview',memoryView,true,true)
hexView.Name = 'HexadecimalView'
hexView.Address, hexView.SelectionStart, hexView.SelectionStop, hexView.DisplayType = 0, 0, 0, 0
local userSymsMenu = component('MenuItem',memoryView,true,true)
userSymsMenu.Name = 'miuserdefinedsymbols'
memoryView.DisassemblerView = disasmView
memoryView.disassemblerview = disasmView
memoryView.HexadecimalView = hexView
memoryView.hexview = hexView
memoryView.miuserdefinedsymbols = userSymsMenu
api.MemoryBrowser = memoryView
function api.getMemoryViewForm()
  stats.used=true
  return memoryView
end
return api, timerOwner, finish
