-- Local renderer probe. No remote transport or preloaded data set.
-- kui run examples/lua/tools/virtual-probe.lua --size 540x600 -- cards 1000000
-- Use "fixed" for 30 px rows. The timer jumps halfway through the list.
local fixed = kui.args[1] == "fixed"
local rows = math.max(1, math.floor(tonumber(kui.args[2]) or 1000000))
local heights
if not fixed then heights = row_heights(rows, 40) end
local jump = false
local style = { size = 14, wrap = "word" }

function init() return {} end
function update(msg)
  if msg.kind == "jump" then jump = true end
end
kui.timer.after(90, function() kui.dispatch({ kind = "jump" }) end)

local function body(i)
  return "Card " .. i .. "  " .. ("A message with wrapping text. "):rep(1 + i % 5)
end

function view(env)
  if jump then
    local target = rows // 2
    if fixed then reveal_row(env, "sample", target, 30)
    else env.set_scroll("sample", 0, heights:offset_of(target)) end
    jump = false
  end

  local built, measured, first, last = 0, 0, nil, nil
  local opts = { key = "sample", width = "grow", height = "grow" }
  local function row_at(i)
    built = built + 1
    first, last = first or i, i
    if fixed then return text("Record " .. i) end
    return text(body(i), style)
  end
  local function measure(i, width)
    measured = measured + 1
    return env.measure_text(body(i), style, width).height + 8
  end

  local result
  if fixed then
    opts.rows, opts.row_h = rows, 30
    result = uniform_list(env, opts, row_at)
  else
    opts.heights = heights
    result = list(env, opts, measure, row_at)
  end
  print(string.format("%d rows, built %d (%s..%s), measured %d", rows, built, first, last, measured))
  return result
end
