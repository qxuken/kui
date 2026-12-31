-- A companion accession register for the synthetic herbarium, keyed by
-- capture attempt. The rack repeats every 12 batches. Its two maples have
-- identical labels but separate accessions. Other specimens are rescanned.
local rack={"A001","A002","A003","A004","A005","A006",
            "A007","A002","A003","A004","A005","A006"}
local categories={D="detail", M="master", L="label"}
local function accession(row)
  local kind,batch=row.id:match("^([DML])%-(%d+)$")
  assert(kind and categories[kind]==row.category and #batch<=15 and
    (batch=="0" or batch:sub(1,1)~="0"),"unregistered capture")
  return rack[(tonumber(batch)-1)%#rack+1]
end

local function caption(prefix,label)
  if #prefix+#label<=512 then return prefix..label end
  local stop=utf8.offset(label,0,512-#prefix-#"…"+1)
  return prefix..label:sub(1,stop-1).."…"
end

local function transform(c)
  assert(c.issuer=="herbarium" and c.dataset=="captures","expected herbarium captures")
  local groups={}
  for _,row in ipairs(c.rows) do
    local id=accession(row)
    local g=groups[id] or {n=0,known=0,bytes=0}
    groups[id]=g
    g.n=g.n+1
    g.ms,g.label=row.ms,row.label
    if row.bytes~=nil then
      g.known=g.known+1
      g.bytes=g.bytes+row.bytes
    end
  end
  local rows={}
  for id,g in pairs(groups) do
    local missing=g.n-g.known
    local status=missing>0 and "partial" or g.bytes>2147483647 and "overflow" or "measured"
    local measure=missing==0 and (g.bytes.." B")
      or (g.known>0 and ("≥"..g.bytes.." B") or "no sizes")
    local prefix=("%s · %d/%d sized here · %s · "):format(id,g.known,g.n,measure)
    rows[#rows+1]={id=id,ms=g.ms,category=status,
      label=caption(prefix,g.label),
      bytes=status=="measured" and g.bytes or nil}
  end
  table.sort(rows,function(a,b)
    return a.ms<b.ms or (a.ms==b.ms and tonumber(a.id:sub(2))<tonumber(b.id:sub(2)))
  end)
  return rows
end
return {dataset="specimens", transform=transform}
