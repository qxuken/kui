-- The only occurrence-specific part of the network format. Positional
-- tuples avoid repeating field names. -1 denotes absent cost, including
-- when a sibling has a measured zero.
local W={}
function W.encode(net,c,scope)
  assert(c.issuer==scope.issuer and c.dataset==scope.dataset and c.epoch==scope.epoch)
  local rows={}
  for i,r in ipairs(c.rows) do rows[i]={r.id,r.ms,r.category,r.label,r.bytes or -1} end
  return net.encode({c.contract,c.issuer,c.dataset,c.epoch,c.revision,c.coverage,c.window,c.path,rows})
end
local function tuple(t,n)
  assert(type(t)=="table" and #t==n)
  for k in pairs(t) do assert(math.type(k)=="integer" and k>=1 and k<=n) end
end
function W.decode(net,bytes)
  local v=net.decode(bytes)
  tuple(v,9)
  local rows={}
  tuple(v[9],#v[9])
  assert(#v[9]<=32)
  for i,r in ipairs(v[9]) do
    tuple(r,5)
    assert(math.type(r[5])=="integer")
    rows[i]={id=r[1],ms=r[2],category=r[3],label=r[4],bytes=r[5]~=-1 and r[5] or nil}
  end
  return {contract=v[1],issuer=v[2],dataset=v[3],epoch=v[4],revision=v[5],
    coverage=v[6],window=v[7],path=v[8],rows=rows}
end
return W
