-- Model one archive per occurrence on storage with 4 KiB allocation units.
-- Unknown sizes stay unknown. The original label describes payload bytes.
local function transform(c)
  local rows={}
  for i,r in ipairs(c.rows) do
    local n=r.bytes and ((r.bytes+4095)//4096)*4096
    local category=n and "allocated" or "unknown"
    if n and n>2147483647 then n,category=nil,"overflow" end
    local prefix=n and (n.." B estimated (4 KiB blocks) · ") or ("Allocation "..category.." · ")
    local label=prefix..r.label
    if #label>512 then label=label:sub(1,utf8.offset(label,0,510)-1).."…" end
    rows[i]={id=r.id,ms=r.ms,label=label,category=category,bytes=n}
  end
  return rows
end
return {dataset="allocation",transform=transform}
