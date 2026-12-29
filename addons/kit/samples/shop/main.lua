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

function init()
  return { style = "Shelf", cart = { wake = 0, relay = 0, idle = 0 }, phase = "cart",
    serial = 0, quotes = 0 }
end

local function price(cart)
  local sum, bags, cheapest = 0, 0, math.huge
  for _, lot in ipairs(lots) do
    local n = cart[lot.sku]
    if n > 0 then
      bags, sum = bags + n, sum + lot.price * n
      cheapest = math.min(cheapest, lot.price)
    end
  end
  local saving = bags >= 3 and cheapest or 0
  return { bags = bags, subtotal = sum, saving = saving, total = sum - saving }
end

function update(msg)
  local m = model
  if msg.kind == "style" then
    local choice = msg.change.value
    if choice == "Shelf" or choice == "Shell" or choice == "Bulk" then m.style = choice end
  elseif m.phase == "cart" then
    if msg.kind == "quantity" and m.cart[msg.sku] then
      local n = tonumber(msg.change.value)
      if n and math.type(n) == "integer" and n >= 0 and n <= 4 then
        m.cart[msg.sku], m.error = n, nil
      end
    elseif msg.kind == "review" then
      local q = price(m.cart)
      if q.bags == 0 then
        m.error = "Choose a quantity above zero to start."
        return
      end
      m.quotes = m.quotes + 1
      q.id, m.quote, m.phase = m.quotes, q, "review"
    end
  elseif m.phase == "review" and msg.quote == m.quote.id then
    -- This phase freezes quantities. A late confirm for a previous quote
    -- cannot submit a newer basket, even when the total happens to match.
    if msg.kind == "back" then
      m.phase, m.quote = "cart", nil
    elseif msg.kind == "confirm" then
      m.serial, m.phase = m.serial + 1, "receipt"
    end
  elseif m.phase == "receipt" and msg.quote == m.quote.id then
    if msg.kind == "again" or msg.kind == "reset" then
      if msg.kind == "reset" then
        for _, lot in ipairs(lots) do m.cart[lot.sku] = 0 end
      end
      m.phase, m.quote = "cart", nil
    end
  end
end

function view()
  return render(model, lots, model.quote or price(model.cart))
end
