local pipe = require("pipe")
local C = {}

function C.init()
  return {percent=50}
end

local function focus(s, cut, rank)
  s.rank = rank
  local index = s.picks[rank]
  s.focus = index and pipe.key(cut, cut.rows[index])
end

function C.receive(s, cut)
  local order, total = {}, 0
  for i,r in ipairs(cut.rows) do
    if r.bytes ~= nil then
      order[#order+1] = i
      total = total + r.bytes
    end
  end
  table.sort(order, function(i,j)
    local a,b = cut.rows[i].bytes, cut.rows[j].bytes
    return a < b or (a == b and i < j)
  end)

  -- An optimal pack contains the cheapest representative of every
  -- included category (swap within category). The cheapest k such
  -- representatives maximize k and leave the most room for extras.
  -- No skipped representative fits that remainder, so extras can be
  -- chosen independently in cost order. Equal costs favor earlier rows.
  local seen, first, extra = {}, {}, {}
  for _,i in ipairs(order) do
    local category = cut.rows[i].category
    local list = seen[category] and extra or first
    seen[category] = true
    list[#list+1] = i
  end

  s.limit = math.floor(total * s.percent / 100)
  s.unknown, s.categories = #cut.rows - #order, #first
  s.picks, s.used = {}, 0
  local function take(list)
    for _,i in ipairs(list) do
      local cost = cut.rows[i].bytes
      if s.used + cost > s.limit then break end
      s.picks[#s.picks+1] = i
      s.used = s.used + cost
    end
  end
  take(first)
  s.distinct = #s.picks
  take(extra)
  table.sort(s.picks)
  for rank,i in ipairs(s.picks) do
    if pipe.key(cut, cut.rows[i]) == s.focus then return focus(s, cut, rank) end
  end
  focus(s, cut, 1)
end

function C.select(s, cut)
  local keys = {}
  for i,index in ipairs(s.picks) do keys[i] = pipe.key(cut, cut.rows[index]) end
  return keys
end

function C.update(s, event, cut)
  if event.kind == "budget" then
    s.percent = event.percent
    C.receive(s, cut)
  elseif event.kind == "turn" and #s.picks > 1 then
    focus(s, cut, (s.rank - 1 + event.step) % #s.picks + 1)
  end
end

local ink, quiet, teal = "#162F3B", "#526776", "#006A63"
local function line(value, size, color, bold, lines)
  return text(value, {width="grow", size=size, color=color, bold=bold, max_lines=lines or 1, ellipsis=true})
end

function C.view(s, cut, send)
  local function button(label, event, selected)
    return row {width="grow", height=38, pad=10, cross_align="center",
      bg=selected and teal or "#E7EFF2", role="button", label=selected and label.." selected" or label,
      cursor="pointer", on_click=send(event),
      line(label, 14, selected and "#FFFFFF" or ink, true)}
  end
  local options = {}
  for p=0,100,25 do
    options[#options+1] = button(p.."%", {kind="budget",percent=p}, p==s.percent)
  end

  local card
  local r = cut.rows[s.picks[s.rank]]
  if r then
    card = column {width="grow", gap=7, pad=16, bg="#E3F5EF",
      line(("PICK  %d / %d"):format(s.rank,#s.picks), 13, teal, true),
      line(r.label ~= "" and r.label or "(unlabeled)", 18, ink, true, 4),
      line("Category  "..r.category, 14, ink, false, 3),
      line(("Cost  %d B    ·    ID  %s"):format(r.bytes,r.id), 14, ink, false, 3)}
  else
    local message = #cut.rows == 0 and "Select occurrences to plan a sample."
      or s.unknown == #cut.rows and "No known byte costs in this selection."
      or "Raise the allowance to include a pick."
    card = column {width="grow", pad=16, bg="#E3F5EF", line(message, 16, ink, true)}
  end
  return column {width="grow", height="grow", scroll_y=true, pad=18, gap=12, bg="#FFFFFF",
    line("Pack a review sample", 24, ink, true),
    line("Cover as many categories as possible, then fit extra picks.", 14, quiet),
    line("Allowance as a share of known bytes", 15, ink, true),
    row {width="grow", height=38, gap=6, table.unpack(options)},
    line(("%d B used  /  %d B allowed"):format(s.used,s.limit), 19, teal, true),
    line(("%d picked    ·    %d of %d categories with known costs"):format(
      #s.picks,s.distinct,s.categories), 15, ink),
    card,
    #s.picks > 1 and row {width="grow", height=38, gap=8,
      button("Previous", {kind="turn",step=-1}),
      button("Next pick", {kind="turn",step=1})} or row {height=1},
    line(("Unknown costs excluded  ·  %d"):format(s.unknown), 14, quiet),
    line("Plan only. Costs assume byte counts add up.", 13, quiet)}
end

return C
