-- Prototype. Can three native storefronts share one cart and an online-only
-- quote, with no shop-specific viewer behavior? All amounts are whole USD.
local render = require("view")
local lots = {
  { sku = "wake", name = "Wake", country = "Ethiopia", roast = "Light", price = 22,
    notes = "Peach, bergamot, honey", ink = "#462037", bag = "#ff957d", paper = "#f8dacf" },
  { sku = "relay", name = "Relay", country = "Colombia", roast = "Medium", price = 20,
    notes = "Red apple, toffee, almond", ink = "#173e31", bag = "#cced72", paper = "#e3eccd" },
  { sku = "idle", name = "Idle", country = "Brazil", roast = "Decaf", price = 18,
    notes = "Cocoa, hazelnut, fig", ink = "#272452", bag = "#b5afff", paper = "#e3def5" },
}

local ledger = require("ledger")
local opts = kui.parse_args({
  name = "shop",
  options = {
    visitors = { default=false, help="Private visitor projections and approval at checkout" },
    db = { default = kui.data_dir .. "/shop-prototype.sqlite", value = "path", help = "Demo order ledger" },
    fault = { value = "path", help = "Private crash marker for the demo supervisor" },
  },
})

function init()
  return { style = "Shelf", cart = { wake = 0, relay = 0, idle = 0 }, phase = "loading",
    busy = "Checking saved orders…", faults = opts.fault ~= nil }
end

-- Stay pending until the supervisor kills this process. In particular no
-- result can reach the viewer in the interval between COMMIT and SIGKILL.
local function stop_at(point)
  kui.fs.write(opts.fault, point)
  kui.sleep(30000)
  error("shop supervisor unavailable")
end

local function run(label, fn)
  kui.spawn(function()
    local ok, state = pcall(fn)
    -- This also covers opening a committed order after a server crash.
    if ok and state.receipt and kui.operations.publish then
      local poll = kui.operations.publish()
      local confirmed = poll()
      while confirmed == nil do
        kui.sleep(10)
        confirmed = poll()
      end
      if not confirmed then
        kui.dispatch({ kind = "unconfirmed" })
        return
      end
    end
    if not ok then
      print("Shop ledger error", tostring(state))
      kui.dispatch({ kind = "unavailable" })
    else
      kui.dispatch({ kind = "loaded", state = state, source = label })
    end
  end)
end

local function restore()
  run("restore", function() return ledger.open(opts.db) end)
end
if not opts.visitors then restore() end

local function price(cart)
  local lines = {}
  local sum, bags, cheapest = 0, 0, math.huge
  for _, lot in ipairs(lots) do
    local n = cart[lot.sku]
    if n > 0 then
      lines[#lines+1] = { name = lot.name, roast = lot.roast, n = n, price = lot.price }
      bags, sum = bags + n, sum + lot.price * n
      cheapest = math.min(cheapest, lot.price)
    end
  end
  local saving = bags >= 3 and cheapest or 0
  return { cart = cart, lines = lines, bags = bags, subtotal = sum, saving = saving, total = sum - saving }
end

local function edit(m,msg)
  if msg.kind=="style" then
    local choice=msg.change.value
    if choice=="Shelf" or choice=="Shell" or choice=="Bulk" then m.style=choice end
    return true
  elseif m.phase=="cart" and msg.kind=="quantity" and m.cart[msg.sku] then
    local n=tonumber(msg.change.value)
    if n and math.type(n)=="integer" and n>=0 and n<=4 then
      m.cart[msg.sku],m.error=n,nil
    end
    return true
  end
end

if opts.visitors then require("visitors")(opts.db,render,lots,price,edit) end

function update(msg)
  local m = model
  if msg.kind == "unconfirmed" then
    m.busy, m.phase, m.reply = nil, "unconfirmed", nil
  elseif msg.kind == "unavailable" then
    m.busy, m.phase = nil, "unavailable"
  elseif msg.kind == "loaded" then
    local s = msg.state
    if s.rollback then
      m.busy,m.phase,m.reply=nil,"rollback",{unknown="rollback"}
      return
    end
    m.rebuilt=s.rebuilt
    m.busy, m.error, m.quote, m.receipt = nil, nil, s.quote, s.receipt
    m.saved, m.placed, m.duplicate = s.saved, s.placed, s.duplicate
    m.recovered = msg.source == "restore"
    m.reply = s.quote and {op=s.quote.op, receipt=s.decision,
      status=s.rebuilt and "rebuilt" or s.decision and "retained" or "unseen",
      changed=s.decision ~= nil and not s.duplicate and not m.recovered} or nil
    m.phase = s.receipt and "receipt" or s.quote and "review" or "cart"
    if s.quote then m.cart = s.quote.cart end
    if msg.source == "reset" then
      for _, lot in ipairs(lots) do m.cart[lot.sku] = 0 end
    end
  elseif m.busy then
    return
  elseif m.phase == "unavailable" or m.phase == "unconfirmed" then
    if msg.kind == "check" then
      m.busy = "Checking saved orders…"
      restore()
    end
  elseif edit(m,msg) then
    return
  elseif m.phase == "cart" then
    if msg.kind == "review" then
      local q = price(m.cart)
      if q.bags == 0 then
        m.error = "Choose a quantity above zero to start."
        return
      end
      m.busy = "Saving quote…"
      run("review", function() return ledger.review(q) end)
    end
  elseif m.quote and msg.quote == m.quote.id and msg.op == m.quote.op then
    local id, kind = m.quote.id, msg.kind
    local review = m.phase == "review"
    if (review and kind == "back") or (not review and (kind == "again" or kind == "reset")) then
      m.busy = "Updating basket…"
      run(kind, function() return ledger.dismiss(id) end)
    elseif (review and (kind == "confirm" or (opts.fault and (kind == "before" or kind == "after"))))
        or (not review and kind == "retry") then
      m.busy = "Checking order " .. id .. "…"
      run(kind, function()
        local duplicate = ledger.confirm(id, msg.op, kind == "before" and function() stop_at("before") end)
        if kind == "after" then stop_at("after") end
        local state = ledger.current()
        state.duplicate = duplicate
        return state
      end)
    end
  end
end

function view()
  if opts.visitors then return column {} end
  return render(model, lots, model.quote or price(model.cart))
end
