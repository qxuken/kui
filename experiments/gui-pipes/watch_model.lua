-- Executable design example, not a wire decoder or an authorization mechanism.
-- One managed view. A trusted adapter supplies fresh binding identities, owns
-- the clock and checks grants before open. Received values are plain local cuts.
local P = require("pipe")
local W = {}

-- A consumer pins the interpretation and source across attempts. Binding
-- and credit handles here stand in for checked wire tuples and ticket numbers.
function W.reader(wanted, issuer, dataset, epoch, now)
  assert(type(wanted)=="string" and #wanted>0)
  local binding, deadline, ticket, opened, seq, visible
  local source_revision
  local reader = {}

  local function clear(reason)
    binding, deadline, ticket, opened, seq, visible = nil,nil,nil,nil,nil,nil
    source_revision = nil
    return nil, reason
  end

  local function current(key)
    if not binding or binding ~= key then return false end
    if now() >= deadline then return clear("expired") end
    return true
  end

  -- Only the local owner can begin an attempt. A late open reply must
  -- never displace a newer attempt or restart its lease.
  function reader.begin()
    clear("replaced")
    binding, deadline = {}, now() + 5000
    return binding
  end

  function reader.accept(key, offered)
    if not current(key) or opened then return nil, "stale" end
    if offered ~= wanted then return clear("incompatible") end
    opened = true
    return true
  end

  function reader.close(key)
    if binding == key then clear("closed") end
  end

  -- Progress cannot renew the lease or consume a ticket. Withdrawal is
  -- terminal for this binding. Reopening always takes a fresh local begin.
  function reader.status(key, state)
    if not current(key) or not opened then return nil, "stale" end
    if state == "waiting" then return true end
    return clear("withdrawn")
  end

  -- A local one-use ticket. A real transport must send credit separately.
  function reader.credit(key)
    if not current(key) or not opened or ticket then return nil end
    ticket = {}
    return ticket
  end

  -- A delivery ordinal is distinct from the application revision string.
  -- This model uses small integers and one response per credit. Its trusted
  -- decoder has already bounded values and checked the record shape.
  function reader.replace(key, permit, ordinal, meaning, cut)
    if not current(key) or not ticket or ticket ~= permit then return nil, "stale" end
    ticket = nil
    if meaning ~= wanted or not pcall(P.validate, cut) or
       cut.issuer ~= issuer or cut.dataset ~= dataset or cut.epoch ~= epoch then
      return clear("incompatible")
    end
    if seq and ordinal < seq then return nil, "older" end
    if ordinal == seq or cut.revision == source_revision then
      -- Our example allows no reissue of the same ordinal on a new credit.
      return clear("reused revision")
    end

    -- Small read-only projection. Unknown cost stays out. Zero is known.
    local keys = {}
    for _,row in ipairs(cut.rows) do
      if row.bytes ~= nil then keys[#keys+1] = P.key(cut,row) end
    end
    local ok, subset = pcall(P.subset,cut,keys,"sized",tostring(ordinal))
    if not ok then return clear("invalid projection") end
    if not current(key) then return nil, "expired" end
    -- Downstream deduplication compares (binding, cut.revision). A new
    -- binding may reuse the same ordinal with entirely different data.
    seq, source_revision = ordinal, cut.revision
    visible = {binding=key, profile=wanted, cut=subset}
    return true
  end

  -- The adapter transfers ownership of a cut. Consumers borrow it read-only.
  function reader.view(key)
    if current(key) then return visible end
  end
  return reader
end

return W
