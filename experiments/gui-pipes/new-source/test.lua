-- From experiments/gui-pipes run lua new-source/test.lua
local pipe = require("pipe")
local source = dofile("new-source/source.lua")
local start = 1767225600000
local function cut(seq)
  local c = source.sample(seq, start)
  assert(c.issuer == "herbarium" and c.dataset == "captures")
  for k in pairs(c) do assert(k=="issuer" or k=="dataset" or k=="rows") end
  c.contract, c.epoch, c.revision = pipe.contract, "desk1", tostring(seq)
  c.coverage, c.window, c.path = "partial", "tail32", "origin"
  return pipe.validate(c)
end

-- Full replay. Keep all eligible IDs in chronological order, one tick at
-- a time from batch zero. Compare every published tail, even on idle ticks.
local all, seen = {}, {}
local function advance(t)
  local n = t // 3
  if t % 3 == 0 then
    for _, prefix in ipairs({"D", "L", "M"}) do
      all[#all+1] = prefix.."-"..n
    end
  elseif t % 3 == 2 and n % 2 == 0 then
    assert(table.remove(all, #all-1) == "L-"..n)
  end
end

local skipped = cut(180)
for t=0,35 do advance(t) end
for seq=1,180 do
  local t = seq + 35
  advance(t)
  local c = cut(seq)
  assert(#c.rows == 32)
  local zero, missing, measured = false, false, false
  for i,r in ipairs(c.rows) do
    assert(r.id == all[#all - 32 + i])
    local prefix, index = r.id:match("^(%u)%-(%d+)$")
    local n = tonumber(index)
    local category = ({D="detail", L="label", M="master"})[prefix]
    assert(r.ms == start + (3*n-36)*1000 and r.category == category)
    if prefix == "L" or (prefix == "D" and 3*n==t) then
      assert(r.bytes == nil)
      missing = true
    elseif prefix == "D" and n % 5 == 0 then
      assert(r.bytes == 0)
      zero = true
    else
      local expected=prefix=="M" and 24000000+71213*(n%83) or 410000+10007*(n%37)
      assert(r.bytes==expected)
      measured = true
    end
    local key = pipe.key(c,r)
    local old = seen[key]
    if old then
      assert(old.ms == r.ms and old.label == r.label and old.category == r.category)
      if old.bytes ~= nil then assert(old.bytes == r.bytes) end
    end
    seen[key] = r
    if seq == 180 then
      local direct = skipped.rows[i]
      assert(direct.id == r.id and direct.ms == r.ms and direct.bytes == r.bytes
        and direct.label == r.label and direct.category == r.category)
    end
  end
  assert(zero and missing and measured)
end
local one, two, three = cut(1), cut(2), cut(3)
assert(one.rows[30].bytes == nil and two.rows[30].bytes > 0)
assert(one.rows[31].id == "L-12" and three.rows[31].id == "D-12")
assert(three.rows[2].id == one.rows[1].id)
print("180 cuts agree with full replay, including late sizes, withdrawals and skipped polls")
