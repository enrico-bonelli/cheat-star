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
  poDesigned=0, poDefault=1, poDefaultPosOnly=2, poDefaultSizeOnly=3,
  poScreenCenter=4, poDesktopCenter=5, poMainFormCenter=6, poOwnerFormCenter=7,
  bsNone=0, bsSingle=1, bsSizeable=2, bsDialog=3, bsToolWindow=4, bsSizeToolWin=5,
  bvNone=0, bvLowered=1, bvRaised=2, bvSpace=3,
  fsNormal=0, fsMDIChild=1, fsMDIForm=2, fsStayOnTop=3,
  taLeftJustify=0, taRightJustify=1, taCenter=2,
  ssNone=0, ssHorizontal=1, ssVertical=2, ssBoth=3,
  ssAutoHorizontal=4, ssAutoVertical=5, ssAutoBoth=6,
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
-- Forms are drawn by the desktop, which gets a snapshot when `dirty` is set.
local byId, nextId, dirty = {}, 0, false
local function touch() dirty = true end
local sizes = {
  Form={320,240}, Button={75,25}, Edit={80,23}, Memo={185,89}, Panel={170,50},
  ProgressBar={150,20}, GroupBox={185,105}, ComboBox={100,23}, ListBox={100,80},
  TrackBar={100,25}, CheckBox={90,19}, Splitter={5,50},
}
-- Windows sizes fonts in points at 96 DPI. An average letter is about half as
-- wide as the font is high.
local function lineHeight(size) return math.ceil(math.abs(size)*96/72*1.25) end
local function textWidth(text, size)
  local longest = 0
  for line in (tostring(text)..'\n'):gmatch('(.-)\r?\n') do
    longest = math.max(longest, utf8.len(line) or #line)
  end
  return math.ceil(longest*math.abs(size)*96/72*0.55)
end
local function lineCount(text) return select(2, tostring(text):gsub('\n',''))+1 end
-- Enumerations can be numbers or their names.
local function is(value, name) return value ~= nil and (value==api[name] or value==name) end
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
  local destroyOk, destroyErr = true, nil
  if s.props.OnDestroy and not s.active.OnDestroy then
    destroyOk, destroyErr = pcall(s.fire, 'OnDestroy')
  end
  if live[object] then
    -- Clean up any children created during OnDestroy, stop timers, and unlink
    -- even if OnDestroy raised an error, so no zombie window or timer leaks.
    while #s.owned > 0 do pcall(destroy, s.owned[#s.owned]) end
    for timer in pairs(s.timers) do pcall(timer.destroy) end
    if s.items then pcall(s.items.destroy) end
    if s.lines then pcall(s.lines.destroy) end
    if s.owner and live[s.owner] then detach(live[s.owner].owned, object) end
    if s.parent and live[s.parent] then detach(live[s.parent].children, object) end
    for _, child in ipairs(s.children) do
      if live[child] then live[child].parent = nil end
    end
    live[object], byId[s.id] = nil, nil
    if host.persistentLive then stats.components = stats.components-1 end
    touch()
  end
  if not destroyOk then error(destroyErr, 0) end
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
  touch()
  if target then
    local children = state(target).children
    children[#children+1] = object
  end
end

local events = {OnClick=true, OnChange=true, OnShow=true, OnHide=true, OnClose=true,
  OnDestroy=true, OnResize=true, OnMouseEnter=true, OnMouseLeave=true, OnSelectionChange=true}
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

local fontDefaults = {Name='', Size=10, Color=0, Style=''}
-- A font property that was never set comes from the parent control.
local function inherited(s, key)
  while s do
    if s.font[key] ~= nil then return s.font[key] end
    s = s.parent and live[s.parent]
  end
  return nil
end
local function font(s)
  s.font = {}
  return setmetatable({}, {
    __index=function(_, key)
      local value = inherited(s, key)
      if value == nil then return fontDefaults[key] end
      return value
    end,
    __newindex=function(_, key, value)
      if s.font[key] ~= value then s.font[key] = value touch() end
    end,
    __metatable=false,
  })
end
local function fontSize(s)
  return tonumber(inherited(s,'Size')) or fontDefaults.Size
end

local geometry = {Left=true, Top=true, Width=true, Height=true}
-- A size the script did not choose: from the text of labels, or the default.
local function extent(s, key)
  local value = s.props[key]
  if s.set[key] or s.kind ~= 'Label' then return value end
  local size, text = fontSize(s), s.props.Caption
  local width = textWidth(text, size)
  if key == 'Width' then return width end
  local rows = lineCount(text)
  if s.props.WordWrap and s.set.Width and (tonumber(s.props.Width) or 0) > 0 then
    rows = math.max(rows, math.ceil(width/s.props.Width))
  end
  return rows*lineHeight(size)
end
-- Place the children that stick to an edge, in the order Windows does.
local function arrange(s)
  local left, top = 0, 0
  local right, bottom = tonumber(extent(s,'Width')) or 0, tonumber(extent(s,'Height')) or 0
  for _, side in ipairs({'alTop','alBottom','alLeft','alRight','alClient'}) do
    for _, child in ipairs(s.children) do
      local c = live[child]
      if c.props.Visible and is(c.props.Align, side) then
        local p = c.props
        local w, h = tonumber(extent(c,'Width')) or 0, tonumber(extent(c,'Height')) or 0
        if side=='alTop' then
          p.Left, p.Top, p.Width, top = left, top, right-left, top+h
        elseif side=='alBottom' then
          bottom = bottom-h
          p.Left, p.Top, p.Width = left, bottom, right-left
        elseif side=='alLeft' then
          p.Left, p.Top, p.Height, left = left, top, bottom-top, left+w
        elseif side=='alRight' then
          right = right-w
          p.Left, p.Top, p.Height = right, top, bottom-top
        else
          p.Left, p.Top, p.Width, p.Height = left, top, right-left, bottom-top
        end
        c.set.Width, c.set.Height = true, true
      end
    end
  end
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
    Left=0, Top=0, Width=(sizes[kind] or {0,0})[1], Height=(sizes[kind] or {0,0})[2],
    ClassName='T'..kind, Tag=0}
  local s = {owner=owner, props=props, owned={}, children={}, timers={}, depth=depth,
    builtin=builtin, active={}, kind=kind, set={}, sizeRevision=0, raised=0}
  nextId = nextId+1
  s.id, live[object], byId[nextId] = nextId, s, object
  s.fire = function(key) return event(object, key) end
  props.Font = font(s)
  touch()
  if o then o.owned[#o.owned+1] = object end
  if kind=='Memo' then s.lines = stringList('') end
  if kind=='ComboBox' or kind=='ListBox' then s.items, props.ItemIndex = stringList(''), -1 end
  if kind=='CheckBox' then props.Checked = false end
  if kind=='TrackBar' then props.Min, props.Max, props.Position = 0,10,0 end
  if kind=='ProgressBar' then props.Min, props.Max, props.Position = 0,100,0 end
  local function read(_, key)
    if key=='destroy' then return methods.destroy end
    state(object)
    if key=='Owner' then return owner end
    if key=='Parent' then return s.parent end
    if key=='ComponentCount' then return #s.owned end
    if key=='ControlCount' or key=='Count' then return #s.children end
    if key=='Lines' then return s.lines end
    if key=='Items' and s.items then return s.items end
    if geometry[key] or key=='ClientWidth' or key=='ClientHeight' then
      if props.Align ~= nil and s.parent then arrange(state(s.parent)) end
      return extent(s, (key:gsub('^Client','')))
    end
    if key=='Canvas' then
      if not s.canvas then
        local canvas = {Font={Size=fontSize(s)}}
        canvas.getTextWidth = method(canvas, function(t) return textWidth(t, canvas.Font.Size) end)
        canvas.getTextHeight = method(canvas, function(t) return lineCount(t)*lineHeight(canvas.Font.Size) end)
        s.canvas = canvas
      end
      return s.canvas
    end
    if key=='Text' and s.lines then return s.lines.Text end
    if type(key)=='number' then return s.children[key+1] end
    if methods[key] then return methods[key] end
    return props[key]
  end
  local function assign(_, key, value)
    state(object)
    if key=='Parent' then return parent(object,value) end
    if type(key)~='string' or methods[key] or key=='Owner' or key=='ClassName'
        or key=='ControlCount' or key=='ComponentCount' or key=='Count' or key=='Lines'
        or key=='Canvas' or key=='Items' and s.items then
      error('Read-only virtual component property', 2)
    end
    if events[key] then
      if value~=nil and type(value)~='function' then error('Expected event callback or nil', 2) end
      touch()
      return scope.assign(props, key, value)
    end
    if key=='Font' then
      for name in pairs(fontDefaults) do props.Font[name] = value[name] end
      return
    end
    if key=='ClientWidth' or key=='ClientHeight' then key = key:sub(7) end
    if geometry[key] then
      s.set[key] = true
      if key=='Width' or key=='Height' then s.sizeRevision = s.sizeRevision+1 end
    end
    if key=='Visible' or key=='Enabled' then
      if type(value)~='boolean' then error('Expected boolean for '..key,2) end
    end
    if read(object,key)==value then return end
    touch()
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
  methods.bringToFront = function()
    s.raised = s.raised+1
    touch()
    object.Visible=true
  end
  methods.BringToFront = methods.bringToFront
  methods.centerScreen = function() object.Position=api.poScreenCenter end
  methods.close = function()
    local ok, action = pcall(event, object, 'OnClose')
    if not ok then
      if live[object] then object.Visible = false end
      error(action, 0)
    end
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
for _, kind in ipairs({'Button','Label','Panel','Edit','Memo','ProgressBar','MenuItem','OpenDialog','SaveDialog',
    'CheckBox','ComboBox','GroupBox','ListBox','TrackBar','Splitter'}) do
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

local function style(s, name, bit)
  local value = inherited(s,'Style')
  if type(value)=='number' then return math.tointeger(value) ~= nil and value & bit ~= 0 end
  return type(value)=='string' and value:lower():find(name, 1, true) ~= nil
end
local function snapshot(object, s, depth)
  local p, kind = s.props, s.kind
  arrange(s)
  local entry = kind=='Edit' or kind=='Memo' or kind=='ComboBox'
  local view = {
    id=s.id, kind=kind,
    x=tonumber(p.Left) or 0, y=tonumber(p.Top) or 0,
    w=tonumber(extent(s,'Width')) or 0, h=tonumber(extent(s,'Height')) or 0,
    text=tostring((entry and object.Text or not entry and p.Caption) or ''),
    color=p.Color, fontColor=inherited(s,'Color'), fontSize=fontSize(s),
    bold=style(s,'fsbold',1), italic=style(s,'fsitalic',2), underline=style(s,'fsunderline',4),
    enabled=p.Enabled, wrap=p.WordWrap==true or kind=='Memo' and p.WordWrap~=false,
    readOnly=p.ReadOnly==true, password=p.PasswordChar ~= nil and p.PasswordChar ~= '' and p.PasswordChar ~= 0,
    centered=is(p.Alignment,'taCenter') or kind=='Panel' and p.Alignment==nil,
    border=kind=='GroupBox' or kind=='Panel' and not is(p.BevelOuter,'bvNone'),
    clickable=p.OnClick ~= nil, hover=(p.OnMouseEnter or p.OnMouseLeave) ~= nil,
    checked=p.Checked==true or p.State==1,
    min=tonumber(p.Min) or 0, max=tonumber(p.Max) or 0,
    children={},
  }
  if kind=='ProgressBar' or kind=='TrackBar' then view.position = tonumber(p.Position) or 0 end
  if s.items then
    view.items, view.selected = {}, math.tointeger(p.ItemIndex)
    for i=0,math.min(s.items.Count,4096)-1 do view.items[i+1] = tostring(s.items[i]) end
  end
  if kind=='Form' then
    view.resizable = p.BorderStyle==nil or is(p.BorderStyle,'bsSizeable') or is(p.BorderStyle,'bsSizeToolWin')
    view.onTop = is(p.FormStyle,'fsStayOnTop')
    view.minimized = p.WindowState=='wsMinimized'
    view.placed = (s.set.Left or s.set.Top) and (p.Position==nil or is(p.Position,'poDesigned')) or false
    view.sizeRevision, view.raised = s.sizeRevision, s.raised
  end
  if depth < 36 then
    for _, child in ipairs(s.children) do
      local c = live[child]
      if c.props.Visible and c.kind ~= 'MenuItem' and not c.kind:find('Dialog') then
        view.children[#view.children+1] = snapshot(child, c, depth+1)
      end
    end
  end
  return view
end

local MAX_WINDOWS = 32
local forms = {}
function forms.publish()
  if host.persistentLive then stats.events = 0 end
  if not host.publishForms then return end
  -- Scripts change these lists without going through the component.
  for _, s in pairs(live) do
    local list = s.lines or s.items
    if list and list.Text ~= s.shownText then s.shownText = list.Text touch() end
  end
  if not dirty then return end
  local list = {}
  for object, s in pairs(live) do
    if s.kind=='Form' and not s.builtin and s.props.Visible then
      list[#list+1] = snapshot(object, s, 0)
    end
  end
  table.sort(list, function(a,b) return a.id<b.id end)
  local excess = #list > MAX_WINDOWS
  for i=#list,MAX_WINDOWS+1,-1 do list[i] = nil end
  host.publishForms(list)
  dirty = false
  if excess then error('Only the first '..MAX_WINDOWS..' windows are shown', 0) end
end
local function deliver(object, s, name, value, extra)
  local p = s.props
  if name=='close' then
    if not s.active.OnClose then object.close() end
  elseif name=='resize' then
    -- The user's choice: not a new size to impose on the window.
    p.Width, p.Height, s.set.Width, s.set.Height = value, extra, true, true
    touch()
    if not s.active.OnResize then s.fire('OnResize') end
  elseif not p.Enabled then return
  elseif name=='click' then
    if not s.active.OnClick then s.fire('OnClick') end
  elseif name=='enter' or name=='leave' then
    local key = name=='enter' and 'OnMouseEnter' or 'OnMouseLeave'
    if not s.active[key] then s.fire(key) end
  elseif not s.active.OnChange then
    if name=='text' then object.Text = value
    elseif name=='check' then
      object.Checked = value
      s.fire('OnChange')
      if live[object] and not s.active.OnClick then s.fire('OnClick') end
    elseif name=='select' then
      object.ItemIndex = value
      if s.kind=='ComboBox' then
        local picked = s.items[value]
        if picked ~= nil then p.Text = tostring(picked) end
      end
      s.fire(s.kind=='ComboBox' and 'OnChange' or 'OnSelectionChange')
      if live[object] and s.kind=='ListBox' and not s.active.OnClick then s.fire('OnClick') end
    elseif name=='slide' then
      object.Position = value
      s.fire('OnChange')
    end
  end
end
-- Run the callbacks of everything the user did since the last call.
function forms.service()
  local errors = {}
  if not host.formEvents then return errors end
  for _, item in ipairs(host.formEvents()) do
    local object = byId[item.id]
    local s = object and live[object]
    if s then
      local ok, err = pcall(deliver, object, s, item.name, item.value, item.extra)
      if not ok then
        scope.failure, scope.failure_err = nil, nil
        errors[#errors+1] = 'Window event: '..tostring(err)
        if host.check and not pcall(host.check) then break end
      end
    end
  end
  local ok, err = pcall(forms.publish)
  if not ok then errors[#errors+1] = 'Window error: '..tostring(err) end
  return errors
end
return api, timerOwner, finish, forms
