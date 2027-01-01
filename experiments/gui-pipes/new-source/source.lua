-- A synchronized transfer from the master camera and the detail/label scanner.
-- The transfer clock starts with twelve batches already on the desk.
local specimens = {
  "Acer rubrum · Québec", "Salvia pratensis · Brno", "Corylus avellana · Malmö",
  "Carex flacca · Galway", "Viola odorata · İzmir", "Pinus densiflora · 京都",
}

local function sample(seq, start_ms)
  local latest = 12 + (seq - 1) // 3
  local rows = {}
  -- At least two attempts per batch survive. Generate newest first, retaining
  -- only the tail. A withdrawal can bring a previously displaced row back.
  for batch = latest, latest - 15, -1 do
    local age = seq - 1 - (batch - 12) * 3
    local ms = start_ms + (batch - 12) * 3000
    local label = specimens[1 + (batch - 1) % #specimens]
    local function add(prefix, category, bytes)
      if #rows < 32 then
        table.insert(rows, 1, {id=prefix.."-"..batch, ms=ms, label=label,
          category=category, bytes=bytes})
      end
    end

    -- Reverse byte order for a tied timestamp. Every other label scan
    -- is withdrawn after two seconds. The others have no size metadata.
    add("M", "master", 24000000 + batch % 83 * 71213)
    if batch % 2 == 1 or age < 2 then add("L", "label") end
    local detail
    if age >= 1 then
      detail = batch % 5 == 0 and 0 or 410000 + batch % 37 * 10007
    end
    add("D", "detail", detail)
    if #rows == 32 then break end
  end
  return {issuer="herbarium", dataset="captures", rows=rows}
end

return {sample=sample}
