local P=require("pipe")
local sample=require("fixture").sample(1,100000)
local c=P.validate{contract=P.contract,issuer=sample.issuer,dataset=sample.dataset,
  epoch="a",revision="9007199254740993",coverage="partial",window="tail32",path="origin",rows=sample.rows}
local a,b=P.key(c,c.rows[1]),P.key(c,c.rows[2])
local function select(keys) return P.subset(c,keys,"stage1","1") end
local out=select({b,a})
assert(#out.rows==2 and out.rows[1]==c.rows[1] and out.rows[2]==c.rows[2])
assert(out.path=="origin/stage1:9007199254740993" and out.coverage=="partial")
assert(#select({}).rows==0)
for _,keys in ipairs({{a,a},{b,"missing"},{[2]=a},{[a]=true},{c.rows[1].id},{false}}) do
  assert(not pcall(select,keys))
end
local function nested(keys) return P.subset(out,keys,"stage2","2") end
assert(not pcall(nested,{P.key(c,c.rows[3])}))
assert(nested({a}).path==out.path.."/stage2:1")
local masked=setmetatable({a,a},{
  __len=function() return 1 end,
  __pairs=function(t) return next,{t[1]},nil end
})
local ok,reason=pcall(select,masked)
assert(not ok and reason:find("plain keys required",1,true))
c.epoch="b"
assert(not pcall(select,{a}))
print("PASS  scoped subset, source order, empty, ancestry, no widening or cross-epoch reuse")
