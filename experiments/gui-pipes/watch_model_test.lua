-- Run from experiments/gui-pipes with Lua 5.4+.
local P = require("pipe")
local W = require("watch_model")
local group = require("by_specimen").transform
local allocate = require("allocation").transform
local now = 100
local per_group = "tail32/group-by-accession/round-group-4096@1"
local per_capture = "tail32/round-capture-4096/group-by-accession@1"
local measured = "tail32/group-by-accession/payload@1"
local function reader(profile)
  return W.reader(profile,"lab","budget","run",function() return now end)
end

-- Two 1-byte attempts for the same specimen. Both possible answers are
-- expressed in bytes, have the same shape and keep the same row key.
local input = {issuer="herbarium",dataset="captures",rows={
  {id="M-1",ms=1,label="Oak",category="master",bytes=1},
  {id="M-13",ms=2,label="Oak",category="master",bytes=1},
}}
local function value(bytes)
  return P.validate{contract=P.contract,issuer="lab",dataset="budget",epoch="run",
    revision="9007199254740993",path="origin",coverage="partial",window="tail32",
    rows={{id="A001",ms=2,label="Oak",category="size",bytes=bytes}}}
end
local totals = group(input)
assert(#totals==1 and totals[1].id=="A001" and totals[1].bytes==2)
local a = value(allocate({rows=totals})[1].bytes)
-- Allocation changes category. Preserve the original capture identity
-- and kind explicitly for the counterfactual accession grouping.
local rounded = allocate(input)
for i,r in ipairs(rounded) do r.category=input.rows[i].category end
local b = value(group({issuer=input.issuer,dataset=input.dataset,rows=rounded})[1].bytes)
b.revision="9007199254740994" -- a fresh revision isolates the profile check
assert(a.rows[1].bytes==4096 and b.rows[1].bytes==8192)
assert(P.key(a,a.rows[1])==P.key(b,b.rows[1]))
local measurements=reader(measured)
assert(not measurements.accept(measurements.begin(),per_group))

local w=reader(per_group)
local function open()
  local key=w.begin()
  assert(not w.credit(key))
  assert(w.accept(key,per_group))
  return key
end
local old=open()
assert(w.replace(old,w.credit(old),1,per_group,a))
local first=w.view(old)
local late=w.credit(old)
assert(not w.accept(old,per_capture))
assert(not w.credit(old))
w.close(old)
assert(not w.view(old))
assert(not w.accept(w.begin(),per_capture))
local fresh=open()
local permit=assert(w.credit(fresh))
assert(not w.accept(old,per_capture))
assert(not w.credit(old))
assert(not w.replace(old,late,2,per_group,a))
assert(not w.replace(fresh,late,2,per_group,a))
w.close(old)
assert(not w.status(old,"withdrawn"))
assert(w.status(fresh,"waiting"))
assert(not w.credit(fresh))
local changed=value(12288)
assert(w.replace(fresh,permit,1,per_group,changed))
local next_view=w.view(fresh)
assert(first.binding~=next_view.binding and next_view.profile==first.profile)
assert(first.cut.revision==next_view.cut.revision and first.cut.rows[1].bytes==4096)
assert(w.view(fresh).cut.rows[1].bytes==12288)
assert(not w.replace(fresh,permit,2,per_capture,b))
assert(w.view(fresh).cut.rows[1].bytes==12288)
local ok,why=w.replace(fresh,w.credit(fresh),2,per_capture,b)
assert(not ok and why=="incompatible")
assert(not w.view(fresh) and not w.credit(fresh))
print("PASS  same shape and key, 4096 vs 8192, changed profile refused, old callbacks fenced")

local k=open()
assert(w.replace(k,w.credit(k),1,per_group,value(nil)))
assert(#w.view(k).cut.rows==0 and w.view(k).cut.coverage=="partial")
local zero=value(0)
zero.revision="9007199254740994"
assert(w.replace(k,w.credit(k),3,per_group,zero))
assert(#w.view(k).cut.rows==1 and w.view(k).cut.rows[1].bytes==0)
assert(not w.replace(k,w.credit(k),2,per_group,a))
assert(w.view(k).cut.rows[1].bytes==0)
local in_flight=assert(w.credit(k))
now=5100
assert(not w.view(k) and not w.replace(k,in_flight,4,per_group,a))
local delayed=w.begin()
now=now+5000
assert(not w.accept(delayed,per_group))
k=open()
assert(w.replace(k,w.credit(k),1,per_group,a))
local other=value(0)
other.revision="9007199254740994"
other.epoch="recycled"
local moved,reason=w.replace(k,w.credit(k),2,per_group,other)
assert(not moved and reason=="incompatible")
assert(not w.view(k))
print("PASS  empty partial vs zero, ordering, deadline, late reply and changed epoch")

local replay=open()
assert(w.replace(replay,w.credit(replay),1,per_group,a))
assert(not w.replace(replay,w.credit(replay),2,per_group,changed))
assert(not w.view(replay))
local reused=open()
assert(w.replace(reused,w.credit(reused),1,per_group,a))
assert(not w.replace(reused,w.credit(reused),1,per_group,zero))
assert(not w.view(reused))
local halted=open()
assert(w.replace(halted,w.credit(halted),1,per_group,a))
local unspent=assert(w.credit(halted))
w.status(halted,"withdrawn")
assert(not w.replace(halted,unspent,2,per_group,zero) and not w.view(halted))
print("PASS  control between credit and data, repeated revisions, terminal withdrawal")

-- Negative control. A false declaration cannot be detected from row shape.
local wrong=open()
assert(w.replace(wrong,w.credit(wrong),1,per_group,b))
assert(w.view(wrong).cut.rows[1].bytes==8192)
w.close(wrong)
print("LIMIT a trusted adapter can misdescribe a valid 8192-byte value")
