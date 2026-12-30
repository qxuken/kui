local pipe = require("pipe")
local C = {}

function C.init()
  return {radius=0} -- no anchor follows the latest visible moment
end

-- The index is temporary. Only the scoped anchor survives replacement.
local function moments(state, cut)
  local groups, focus = {}, nil
  for _, r in ipairs(cut.rows) do
    local g = groups[#groups]
    if not g or g.ms ~= r.ms then
      g = {ms=r.ms, rows={}}
      groups[#groups+1] = g
    end
    g.rows[#g.rows+1] = r
    if state.anchor == pipe.key(cut, r) then
      focus = #groups
      g.anchor = r
    end
  end
  if not state.anchor and #groups > 0 then focus = #groups end
  return groups, focus
end

function C.update(state, event, cut)
  if event.kind == "latest" then
    state.anchor = nil
  elseif event.kind == "radius" then
    if event.n == 0 or event.n == 1 or event.n == 2 then state.radius = event.n end
  else
    local groups, focus = moments(state, cut)
    if not focus then return end
    local nextIndex
    if event.kind == "previous" then nextIndex = focus-1
    elseif event.kind == "next" then nextIndex = focus+1
    elseif event.kind == "hold" and not state.anchor then nextIndex = focus end
    if groups[nextIndex] then state.anchor = pipe.key(cut, groups[nextIndex].rows[1]) end
  end
end

local function context(state, cut)
  local groups, focus = moments(state, cut)
  local keys, visible = {}, {}
  if focus then
    for i=math.max(1,focus-state.radius),math.min(#groups,focus+state.radius) do
      visible[#visible+1] = groups[i]
      for _,r in ipairs(groups[i].rows) do
        keys[#keys+1] = pipe.key(cut,r)
      end
    end
  end
  return keys, visible, groups[focus], focus, #groups
end

function C.select(state, cut)
  local keys = context(state, cut)
  return keys
end

local function line(label, size, color, bold)
  return text(label, {size=size,color=color or "#20354b",bold=bold or false,
    max_lines=1,ellipsis=true})
end

local function control(send,label,event,enabled,active)
  return row {height=36,width="grow",cross_align="center",pad=8,
    bg=active and "#155b54" or enabled and "#deebe9" or "#f1f4f6",
    role="button",disabled=not enabled,label=active and label.." selected" or label,cursor=enabled and "pointer" or nil,
    on_click=enabled and send(event) or nil,
    line(label,14,active and "#ffffff" or enabled and "#155b54" or "#657281",true)}
end

function C.view(state, cut, send)
  local keys, visible, current, focus, total = context(state, cut)
  local status, detail
  if current then
    local anchor = current.anchor or current.rows[1]
    status = (state.anchor and "Holding" or "Following").." moment "..focus.." of "..total
    detail = "Anchor  "..anchor.id.."   ·   "..anchor.label
  elseif state.anchor then
    status = "Held occurrence outside this input"
    detail = "Waiting for its return. Choose Latest to resume."
  else
    status = "No visible moments"
    detail = "Following the latest visible instant."
  end

  local cards = {}
  for _,g in ipairs(visible) do
    local entries = {line((g == current and "Focus" or g.ms < current.ms and "Before" or "After")
      .."   ·   "..string.format("%.0f",g.ms).." ms UTC",14,"#155b54",true)}
    for _,r in ipairs(g.rows) do
      local bytes = r.bytes == nil and "No byte count" or string.format("%.0f B",r.bytes)
      entries[#entries+1] = line(bytes.."   ·   "..r.label.."   ·   "..r.id,14)
    end
    cards[#cards+1] = column {width="grow",bg=g == current and "#e5f5ef" or "#f3f6f9",
      pad=10,gap=5,table.unpack(entries)}
  end
  return column {width="grow",height="grow",bg="#ffffff",pad=16,gap=10,
    line("Moment scrubber",22,nil,true),
    line(status,17,"#155b54",true),line(detail,14),
    row {width="grow",gap=6,height=36,
      control(send,"Previous",{kind="previous"},focus and focus > 1),
      control(send,"Hold",{kind="hold"},focus and not state.anchor,state.anchor),
      control(send,"Next",{kind="next"},focus and focus < total),
      control(send,"Latest",{kind="latest"},state.anchor,not state.anchor)},
    line("Context on each side · visible moments only",14,nil,true),
    row {width="grow",gap=6,height=36,
      control(send,"Focus only",{kind="radius",n=0},true,state.radius==0),
      control(send,"Up to 1",{kind="radius",n=1},true,state.radius==1),
      control(send,"Up to 2",{kind="radius",n=2},true,state.radius==2)},
    line("Selection   ·   "..#keys..(#keys==1 and " occurrence" or " occurrences")
      .." across "..#visible..(#visible==1 and " moment" or " moments"),15,nil,true),
    column {width="grow",height="grow",scroll_y=true,gap=6,table.unpack(cards)}}
end

return C
