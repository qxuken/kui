-- Run from experiments/gui-pipes with lua holdout/test.lua
local pipe, C = require("pipe"), require("holdout.panel")
local revision = 0
local function cut(rows)
  revision = revision + 1
  return pipe.validate{contract=pipe.contract, issuer="lab", dataset="sample",
    epoch="e", revision="9007199254740993"..revision, coverage="partial",
    window="tail32", path="sample", rows=rows}
end
local function row(id,category,bytes)
  return {id=id, label="Item", category=category, ms=-1, bytes=bytes}
end

local s = C.init()
local function receive(rows)
  local c = cut(rows)
  C.receive(s,c)
  return c
end
local function budget(c,p)
  C.update(s,{kind="budget",percent=p},c)
end

local c = receive({})
C.update(s,{kind="turn",step=1},c)
assert(s.focus == nil and s.limit == 0 and #s.picks == 0)
receive({row("1","A")})
assert(s.focus == nil and s.unknown == 1)

local free,a,b,d = row("0","B",0),row("01","A",1),row("1","A",1),row("2","B",2)
c = receive({free,a,b,d,row("3","X")})
budget(c,0)
assert(s.focus == pipe.key(c,free) and #s.picks == 1 and s.unknown == 1)
budget(c,25)
C.update(s,{kind="turn",step=-1},c)
assert(s.focus == pipe.key(c,a) and #s.picks == 2)
c = receive({a,b,d})
assert(s.focus == pipe.key(c,a) and s.rank == 1)
c = receive({b,d})
assert(s.focus == nil and #s.picks == 0)
budget(c,100)
assert(s.focus == pipe.key(c,b))
c = receive({row("1","A"),d})
assert(s.focus == pipe.key(c,d))
c = receive({})

-- Enumerate every subset. Higher bit for earlier input position makes
-- numeric mask order resolve equal plans in favor of earlier rows.
local checked = 0
local function compare(rows)
  local c = receive(rows)
  for p=0,100,25 do
    budget(c,p)
    local best, total = nil,0
    for _,r in ipairs(rows) do total = total + (r.bytes or 0) end
    assert(s.limit == total * p // 100)
    for mask=0,(1 << #rows)-1 do
      local cost, n, k, cats = 0,0,0,{}
      for i,r in ipairs(rows) do
        if mask & (1 << (#rows-i)) ~= 0 then
          if not r.bytes then cost = math.huge break end
          cost, n = cost+r.bytes, n+1
          if not cats[r.category] then k = k+1 end
          cats[r.category] = true
        end
      end
      if cost <= s.limit then
        local score = {k,n,-cost,mask}
        if not best then best = score end
        for i=1,4 do
          if score[i] > best[i] then best = score break end
          if score[i] < best[i] then break end
        end
      end
    end
    local got = 0
    for _,i in ipairs(s.picks) do got = got | (1 << (#rows-i)) end
    assert(s.distinct==best[1] and #s.picks==best[2] and s.used==-best[3] and got==best[4])
    checked = checked+1
  end
end
compare({row("1","A",1),row("2","A",1),row("3","B",4),row("4","C",4)})
math.randomseed(7821)
for n=0,9 do
  for _=1,25 do
    local rows = {}
    for i=1,n do
      local cost = math.random(-1,6)
      rows[i] = row(tostring(i),tostring(math.random(4)),cost>=0 and cost or nil)
    end
    compare(rows)
  end
end
local full = {}
for i=1,32 do full[i]=row(("%02d"):format(i),"S",2147483647) end
c = receive(full)
budget(c,50)
assert(#s.picks==16 and s.used==34359738352 and s.picks[16]==16)
print(("Pack passed %d plans against exhaustive search, focus and bounds checks"):format(checked))
