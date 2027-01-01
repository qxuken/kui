local source=dofile("new-source/source.lua")
local mapper=require("by_specimen")
local P=require("pipe")
local function group(s)
  local rows=mapper.transform(s)
  P.validate{contract=P.contract,issuer="local.transform",epoch="test",dataset=mapper.dataset,
    revision="1",coverage="partial",window="tail32",path="origin",rows=rows}
  return rows
end

-- Independent oracle for the synthetic catalogue. Six species, one extra
-- maple on alternating visits. Compare sums against each replacement.
for seq=1,300 do
  local s=source.sample(seq,1767225600000)
  local expected={}
  for _,r in ipairs(s.rows) do
    local batch=tonumber(r.id:sub(3))
    local number=(batch-1)%6+1
    if number==1 and (batch-1)//6%2==1 then number=7 end
    local id=("A%03d"):format(number)
    local e=expected[id] or {count=0,total=0,known=0}
    e.count=e.count+1
    if r.bytes then e.total=e.total+r.bytes e.known=e.known+1 end
    e.latest=r.ms
    expected[id]=e
  end
  local rows=group(s)
  for _,r in ipairs(rows) do
    local e=assert(expected[r.id])
    assert(r.ms==e.latest)
    assert(r.label:find(e.known.."/"..e.count.." sized here",1,true))
    if e.known==e.count then assert(r.bytes==e.total)
    else assert(r.bytes==nil and r.category=="partial") end
    expected[r.id]=nil
  end
  assert(not next(expected))
end

local function row(n,b,label)
  return {id="M-"..n,ms=n,category="master",label=label or "Maple",bytes=b}
end
local s={issuer="herbarium",dataset="captures",rows={}}
assert(#group(s)==0)
s.rows={row(1,0),row(7,nil)}
local a=group(s)
assert(a[1].id=="A001" and a[2].id=="A007" and a[1].bytes==0 and not a[2].bytes)
s.rows={row(1,2147483647),row(7,1),row(13,1)}
a=group(s)
assert(a[2].category=="overflow" and not a[2].bytes)
s.rows={row(1,nil),row(7,3),row(13,50,("東京"):rep(85).."ab")}
a=group(s)
assert(#a==2 and a[2].category=="partial" and a[2].label:find("≥50 B",1,true))
s.rows[1].id="unknown"
assert(not pcall(group,s))
assert(not pcall(group,{issuer="lab",dataset="captures",rows={}}))
print("PASS  300 replacements, accession identity, counts, bytes, overflow, UTF-8 and refusals")
