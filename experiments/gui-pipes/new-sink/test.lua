-- Run from experiments/gui-pipes with lua new-sink/test.lua
local C = dofile("new-sink/panel.lua")
local fixture = require("fixture")
local pipe = require("pipe")

-- Surface just the public labels and messages, without a native window.
local labels, buttons
function text(label) labels[#labels+1] = label return label end
function row(t) if t.label and t.on_click then buttons[t.label]=t.on_click end return t end
function column(t) return t end

local s = C.init()
local function render(c)
  labels, buttons = {}, {}
  C.view(s,c,function(event) return event end)
  return table.concat(labels,"\n")
end
local function click(c,label)
  render(c)
  C.update(s,assert(buttons[label],label),c)
end
local function item(id,ms,bytes)
  return {id=id,ms=ms,bytes=bytes,label="木 "..id,category="example"}
end
local function cut(revision,rows)
  return pipe.validate{contract=pipe.contract,issuer="lab",dataset="samples",epoch="run",
    coverage="partial",window="tail32",path="origin",revision=tostring(revision),rows=rows}
end
local function expect(c,...)
  local keys, ids = C.select(s,c), {...}
  local output = pipe.subset(c,keys,"moment","1")
  assert(#output.rows == #ids)
  for i,id in ipairs(ids) do
    assert(output.rows[i].id == id)
    assert(keys[i] == pipe.key(c,output.rows[i]))
  end
  assert(render(c):find("Selection   ·   "..#ids.." occurrence",1,true))
end

local empty = cut(1,{})
expect(empty)
assert(not buttons.Hold and not buttons.Next and not buttons.Previous)
local a = cut(2,{item("a",-1),item("01",0,0),item("1",0),item("b",30),item("c",31)})
expect(a,"c")
click(a,"Previous")
expect(a,"b")
click(a,"Previous")
expect(a,"01","1")
local description = render(a)
assert(description:find("0 B   ·   木 01",1,true))
assert(description:find("No byte count   ·   木 1",1,true))
click(a,"Up to 1")
expect(a,"a","01","1","b")
click(a,"Up to 2")
expect(a,"a","01","1","b","c")

-- A new first ID joins the tie. The anchor then moves away from the tie.
local b = cut(3,{item("00",0),item("01",0,7),item("1",0),item("b",30)})
click(b,"Focus only")
expect(b,"00","01","1")
assert(render(b):find("Anchor  01",1,true))
local d = cut(4,{item("00",0),item("1",0),item("b",30),item("01",40,7)})
expect(d,"01")
assert(render(d):find("7 B",1,true))
local e = cut(5,{item("1",0),item("b",30),item("x",40)})
expect(e)
assert(not buttons.Next and not buttons.Previous and buttons.Latest)
click(e,"Up to 2")
expect(e)
expect(cut(6,{}))
local f = cut(7,d.rows)
expect(f,"00","1","b","01")
click(f,"Latest")
click(f,"Focus only")
click(f,"Hold")
local g = cut(8,{item("01",40,7),item("y",42)})
expect(g,"01")
click(g,"Next")
expect(g,"y")
click(g,"Latest")

local tied = {}
for i=1,32 do tied[i]=item(string.format("%02d",i),8640000000000000) end
local h = cut(9,tied)
assert(#pipe.subset(h,C.select(s,h),"moment","2").rows == 32)
render(h)
assert(not buttons.Next and not buttons.Previous)
click(h,"Hold")
expect(cut(10,{item("02",8640000000000000)}))
click(h,"Latest")

for seq=1,100 do
  local c = cut(seq+10,fixture.sample(seq,0).rows)
  expect(c,string.format("%016d",seq+11))
end
print("Moment scrubber passed empty, tied, corrected, shifted, lost and returned inputs, UI messages and 100 fixture replacements")
