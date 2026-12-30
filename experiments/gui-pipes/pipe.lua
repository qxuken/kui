-- Pure, bounded replacement values. Identity never passes through a number.
local P = { contract = "ops.example/occurrences@1" }

local function fields(t, names)
  assert(type(t) == "table", "object expected")
  for k in pairs(t) do
    assert(type(k) == "string" and k:match("^%w+$") and (" "..names.." "):find(" "..k.." ",1,true),
      "unsupported field")
  end
end

local function token(s)
  assert(type(s) == "string" and #s <= 80 and s:match("^[A-Za-z0-9_.%-]+$"), "bad identifier")
end

local function natural(s)
  assert(type(s)=="string" and #s <= 20 and (s=="0" or s:match("^[1-9][0-9]*$")), "bad decimal")
end

local function count(rows)
  local n = 0
  assert(type(rows) == "table", "rows expected")
  for i in pairs(rows) do
    assert(type(i)=="number" and i%1==0 and i>=1 and i<=32, "invalid row index")
    n=n+1
  end
  assert(#rows == n, "sparse rows")
  return n
end

-- Lua string comparison follows the process collation locale.
local function earlier(a,b)
  for i=1,math.min(#a,#b) do
    local x,y=a:byte(i),b:byte(i)
    if x~=y then return x<y end
  end
  return #a<#b
end

function P.validate(c)
  fields(c, "contract issuer dataset epoch revision coverage window path rows")
  assert(c.contract == P.contract and c.coverage == "partial" and c.window == "tail32", "incompatible input")
  token(c.issuer) token(c.dataset) token(c.epoch) natural(c.revision)
  assert(type(c.path)=="string" and #c.path<=384 and c.path:match("^[A-Za-z0-9_.:/%-]+$"),"invalid path")
  local seen, last = {}, nil
  for i=1,count(c.rows) do
    local r = c.rows[i]
    fields(r, "id ms category label bytes")
    token(r.id) token(r.category)
    assert(not seen[r.id], "duplicate key")
    seen[r.id] = true
    assert(type(r.ms)=="number" and r.ms%1==0 and math.abs(r.ms)<=8640000000000000 and r.ms>=-8640000000000000,"bad UTC ms")
    assert(type(r.label)=="string" and #r.label<=512 and utf8.len(r.label) and not r.label:find("%c"),"bad label")
    if r.bytes~=nil then
      assert(type(r.bytes)=="number" and r.bytes>=0 and r.bytes<=2147483647 and r.bytes%1==0,"bad byte count")
    end
    assert(not last or last.ms<r.ms or (last.ms==r.ms and earlier(last.id,r.id)), "unordered")
    last=r
  end
  return c
end

function P.project(c, ids, name, revision)
  P.validate(c)
  token(name)
  local rows={}
  for _,r in ipairs(c.rows) do if ids[r.id] then rows[#rows+1]=r end end
  return P.validate{contract=c.contract, issuer=c.issuer, dataset=c.dataset, epoch=c.epoch,
    revision=revision, window=c.window, coverage=c.coverage,
    path=c.path.."/"..name..":"..c.revision, rows=rows}
end

function P.key(c,r)
  return table.concat({c.issuer,c.dataset,c.epoch,r.id},"/")
end

-- Accept a dense array of scoped keys. The panel never supplies row contents.
function P.subset(c,keys,name,revision)
  P.validate(c)
  assert(type(keys)=="table" and getmetatable(keys)==nil,"plain keys required")
  local available,ids={},{}
  for _,r in ipairs(c.rows) do available[P.key(c,r)]=r.id end
  for i=1,count(keys) do
    local id=available[keys[i]]
    assert(id and not ids[id],"unknown or duplicate selection")
    ids[id]=true
  end
  return P.project(c,ids,name,revision)
end

-- Called only for two projections of the very same immutable input.
function P.same_members(a,b)
  if #a.rows~=#b.rows then return false end
  for i,r in ipairs(a.rows) do if r.id~=b.rows[i].id then return false end end
  return true
end

return P
