-- Measure a font change without a network or a window resize.
-- kui run examples/lua/tools/font-probe.lua --size 900x540 --shot /tmp/font.png
local samples = {
  "Relay / Colombia · Red apple, toffee, almond",
  "برازيلي   /   Idle 03   /   KWD 12.350",
  "エチオピア産コーヒー豆  250 g",
  "Cheapest bag free when you buy three or more.",
}
local reported = false
function view(env)
  local columns = {}
  for i, face in ipairs({ "sans", "serif", "mono" }) do
    local style = { family = face, size = 16, wrap = "word", color = "#242520" }
    local col = { width = 240, gap = 16, text(face, { size = 20, bold = true, color = "#245045" }) }
    local height = 0
    for _, s in ipairs(samples) do
      local m = env.measure_text(s, style, 240)
      height = height + m.height
      col[#col+1] = text(s, style)
    end
    local result = string.format("%s: %.0f px of text", face, height)
    col[#col+1] = text(result, { size = 14, bold = true, color = "#245045" })
    if not reported then print(result) end
    columns[i] = column(col)
  end
  reported = true
  return row { width = "grow", height = "grow", gap = 30, pad = 22, bg = "#fcf9f1", table.unpack(columns) }
end
