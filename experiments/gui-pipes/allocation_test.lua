local allocate=require("allocation").transform
local P=require("pipe")
local c=dofile("new-source/source.lua").sample(1,0)
c.rows=require("by_specimen").transform(c)
local known={}
for _,r in ipairs(allocate(c)) do known[r.id]=r.bytes or false end
assert(known.A002==49635328 and known.A001==false and known.A004==49451008)
local rows={}
for i,n in ipairs({0,1,4096,4097,2147483647,false}) do
  rows[i]={id=tostring(i),ms=i,label=string.rep("é",256),category="test",bytes=n or nil}
end
local out=allocate({rows=rows})
assert(out[1].bytes==0 and out[2].bytes==4096 and out[3].bytes==4096 and out[4].bytes==8192)
assert(out[5].category=="overflow" and not out[5].bytes and not out[6].bytes)
local cut=P.validate{contract=P.contract,issuer="test",dataset="allocation",epoch="e",
  coverage="partial",window="tail32",revision="1",path="origin",rows=out}
assert(out[2].label:find("estimated"))
out[1].severity="new"
assert(not pcall(P.validate,cut))
out[1].severity=nil
out[1].occurred_ms=0
assert(not pcall(P.validate,cut))
print("PASS  archive estimates, unknown, overflow, UTF-8 budget, incompatible schema")
