local kit = require("kit.ui")
local ink, cream, dim, accent = "#222520", "#fcf9f1", "#5d635a", "#dd5029"
local function t(value, size, color, bold, family)
  return text(value, { family = family or "$kitUi", size = size, color = color or ink, bold = bold })
end
local function code(s, c, n) return t(s, n or 13, c, true, "$kitData") end
local function title(s, n, c) return t(s, n, c, true, "$kitTitle") end
local function gap() return row { width = "grow" } end
local function rule(c) return row { width = "grow", height = 1, bg = c or "#d2d3c7" } end
local function amount(n) return "$" .. n end
local function count(n) return n .. (n == 1 and " bag" or " bags") end
local collapse = { { width = { below = 850, band = 8 }, dir = "column" } }
local compact = { { width = { below = 500, band = 8 }, dir = "column" } }
local choices = {}
for i = 0, 4 do choices[i+1] = { label = tostring(i), value = tostring(i) } end

local function quantity(m, lot)
  if m.slot then return row { local_slot = "qty-" .. lot.sku } end
  return kit.segmented({ resource_component = remote_document and "print/rail", key = "qty-" .. lot.sku, label = lot.name .. " bags",
    options = choices, value = tostring(m.cart[lot.sku]),
    on_change = { kind = "quantity", sku = lot.sku, remote_draft = true } })
end

-- A printed pouch built from layout primitives. No image or font transfer.
local function pouch(lot, i)
  local bars = {}
  for j = 1, 13 do
    local h = i == 1 and (7 + j*2) or i == 2 and (35 - 4*math.abs(j-7)) or (j%2 == 0 and 29 or 13)
    bars[j] = column { width = 6, height = h, radius = 3, bg = lot.ink }
  end
  return column { bg = lot.bag, radius = 6, width = 146, height = 178,
    pad = { x = 11, y = 7 }, gap = 4, border = { w = 1, color = lot.ink },
    rule(lot.ink), rule(lot.ink),
    row { width = "grow", height = 26, cross_align = "center",
      code("PORT", lot.ink, 11), gap(), code("0" .. i, lot.ink, 11) },
    title(lot.name, 32, lot.ink),
    row { height = 46, width = "grow", cross_align = "center", main_align = "center", gap = 3,
      table.unpack(bars) },
    row { width = "grow", height = "grow", cross_align = "center",
      code("WHOLE BEAN", lot.ink, 10), gap(), code("250 G", lot.ink, 10) },
    rule(lot.ink) }
end

local function shelf(m, lots)
  local cards = {}
  for i, lot in ipairs(lots) do
    cards[i] = column { key = lot.sku, width = "grow", gap = 9,
      row { bg = lot.paper, width = "grow", height = 226, radius = 8,
        main_align = "center", cross_align = "center", pouch(lot, i) },
      row { width = "grow", cross_align = "center",
        title(lot.name, 26), gap(), code(amount(lot.price), ink, 18) },
      code(lot.country:upper() .. "   /   " .. lot.roast:upper(), dim, 12),
      t(lot.notes, 15), row { height = 2 },
      row { gap = 11, cross_align = "center", code("BAGS", dim, 12), quantity(m, lot) } }
  end
  return column { width = "grow", gap = 19,
    row { width = "grow", cross_align = "center", gap = 14, when = collapse,
      title("Coffee for the long run.", 38), gap(), code("WHOLE BEAN   /   250 G", dim) },
    row { width = "grow", gap = 22, when = collapse, table.unpack(cards) } }
end

local function shell(m, lots)
  local lines = {}
  for i, lot in ipairs(lots) do
    lines[i] = row { width = "grow", cross_align = "center", gap = 18, when = { { width = { below = 690, band = 8 }, dir = "column" } },
      column { width = "grow", gap = 6,
        code(string.format("0%d  %s  /  %s", i, lot.name:upper(), lot.roast), lot.bag, 18),
        t(lot.country .. " · " .. lot.notes, 14, cream, false, "$kitData") },
      code(amount(lot.price) .. " / 250 g", cream),
      row { bg = cream, radius = 6, pad = 3, quantity(m, lot) } }
  end
  return column { width = "grow", pad = 22, gap = 21, bg = "#151a18", radius = 8,
    code("port-roast:~$ ls coffee/", "#cced72", 18),
    code("CATALOG   /   WHOLE BEAN   /   QTY 0–4", "#b5bbb4"),
    rule("#44534a"), column { width = "grow", gap = 24, table.unpack(lines) },
    rule("#44534a"), code("> Select quantities, then request a quote.", "#cced72") }
end

local function bulk(m, lots)
  local items = {}
  for i, lot in ipairs(lots) do
    items[i] = row { width = "grow", gap = 16, cross_align = "center", when = compact,
      row { width = "grow", gap = 12, cross_align = "center",
        column { width = 7, height = 44, bg = lot.bag }, t(lot.name .. "  /  " .. lot.roast, 16, ink, true),
        gap(), code(amount(lot.price), ink, 16) }, quantity(m, lot) }
  end
  return column { width = "grow", gap = 20,
    title("Quick reorder", 34),
    row { width = "grow", gap = 28, when = collapse,
      column { width = "grow", gap = 18, code("ITEM   /   250 G", dim), rule(), table.unpack(items) },
      column { bg = "#e8eddf", width = 292, radius = 6, pad = 20, gap = 12,
        code("ORDER GUIDE", dim), title("Mix any three", 23),
        t("One lowest-priced bag is free on orders of three or more.", 15, ink, false, "$kitContent"),
        rule(), t("Whole bean only. Up to four bags of each roast.", 15, ink, false, "$kitContent") } } }
end

local function button(label, kind, q, secondary)
  return kit.button({ key = kind, label = label, variant = secondary and "ghost" or "primary",
    on_press = { kind = kind, quote = q and q.id, op = q and q.op, proof = q and q.proof } })
end

local function summary(m, q)
  return column { width = "grow", gap = 10, pad = 17, bg = "#eeeee5", radius = 7,
    row { width = "grow", cross_align = "center", gap = 12, when = { { width = { below = 640, band = 8 }, dir = "column" } },
      column { gap = 5,
        code("LAST SYNCED BASKET   /   " .. count(q.bags):upper(), dim, 12),
        t(m.error or (q.saving > 0 and ("One bag free. You save " .. amount(q.saving) .. ".")
          or "Buy 3 or more. The cheapest bag is free."), 14, m.error and "#9e2610" or ink) },
      gap(), code(amount(q.total) .. " USD", ink, 20), button("Review order", "review") } }
end

local function access(m,q)
  return column { width="grow",gap=12,
    t(m.error or (m.locked and "Order saved. Sign in to see the receipt." or "Sign in for this order. Your basket stays here."),16,ink,true),
    m.pending and button("Cancel sign-in","cancel",q,true)
    or m.auth_busy and t("Sign-in is busy. Waiting for a slot…",15,ink)
    or m.can_sign_in and button("Sign in","signin",q)
    or t("Sign-in unavailable.",15,ink),
    m.locked and button("New basket","reset",q,true) or button("Edit basket","back",q,true) }
end

local function checkout(m, q)
  local done = m.phase == "receipt"
  local function line(name, value, bold)
    return row { width = "grow", cross_align = "center",
      t(name, bold and 18 or 16, ink, bold), gap(), code(value, ink, bold and 20 or 16) }
  end
  local rows = {}
  for i, item in ipairs(q.lines) do
    rows[i] = line(item.n .. " × " .. item.name .. "   /   " .. item.roast, amount(item.n*item.price))
  end
  if q.saving > 0 then rows[#rows+1] = line("Three-bag offer", "−" .. amount(q.saving)) end
  local note = "Demo only. Nothing will be charged or shipped."
  if done then
    note = (m.duplicate and "Retry matched the original receipt." or
      m.rebuilt and "Receipt expired. Verified from the order." or
      m.recovered and "Receipt recovered after restart." or "Order saved.") ..
      (m.saved and "   ·   " .. m.saved .. " saved in total" or "") .. "   ·   " .. m.placed .. " UTC"
  elseif m.recovered then
    note = "Recovered quote. No order was saved for this quote. You can confirm it again."
  end
  local status = t(m.busy or note, 15, m.busy and ink or dim, m.busy ~= nil)
  if remote_document and not done then
    status.offline_text = "Offline. If you confirmed, wait for the saved order status on reconnect."
  end
  return column { width = "grow", gap = 16, bg = "#f1f0e6", pad = 22, radius = 7,
    code(done and string.format("DEMO RECEIPT   /   PR-%04d     ·     QUOTE %s", m.receipt, tostring(q.id)) or "SERVER QUOTE   /   " .. q.id, dim),
    title(done and "Demo order placed." or m.locked and "Order saved" or "Review your order", 34),
    t(count(q.bags) .. " of whole bean coffee   ·   250 g each", 15, dim),
    rule(), column { width = "grow", gap = 12, table.unpack(rows) }, rule(),
    line("Total", amount(q.total) .. " USD", true),
    status,
    m.visiting and (m.account and code("SIGNED IN   /   "..m.account,ink) or row {}) or (q.op and code("OP  " .. q.op, dim, 12) or row {}),
    m.visiting and not m.account and access(m,q) or not m.busy and row { gap = 16, when = collapse,
      button(done and "Order again" or "Place demo order", done and "again" or "confirm", q),
      button(done and "New basket" or "Edit basket", done and "reset" or "back", q, true),
      done and not m.visiting and button("Retry same operation", "retry", q, true) or
      m.visiting and button("Sign out","cancel",q,true) or row {} } or row {},
    (not m.busy and not done and m.faults) and row { gap = 12, cross_align = "center", when = collapse,
      code("KILL HOST", dim, 12), button("Before commit", "before", q, true),
      button("After commit, before receipt", "after", q, true) } or row {} }
end

-- Reuse the same controls and edit handler in a separately mounted view.
-- Only the main document presents the sign-in and order confirmation.
local function basket(m, lots, q)
  local rows = {}
  local editing = m.phase == "cart" and not m.busy
  for i, lot in ipairs(lots) do
    rows[i] = column { key = lot.sku, width = "grow", gap = 8, pad = 12,
      bg = lot.paper, radius = 7,
      row { width = "grow", cross_align = "center", gap = 8,
        row { width = 10, height = 22, bg = lot.bag, radius = 3 },
        title(lot.name, 20), gap(), code(amount(lot.price), ink, 15) },
      editing and quantity(m, lot) or t(count(m.cart[lot.sku]), 15) }
  end
  return column { key = "basket-summary", width = "grow", height = "grow",
    bg = "#f4f2e9", scroll_y = true, pad = 16, gap = 14,
    kit.settings({skin = "neutral", appearance = "light", radius = 5,
      font_title = { "Georgia", "serif" }, roles = { accent = "#b83e1b" } }),
    row { width = "grow", cross_align = "center", title("Basket", 25),
      gap(), code(count(q.bags), dim) },
    column { width = "grow", gap = 10, table.unpack(rows) },
    rule(),
    row { width = "grow", cross_align = "center", t("Total", 17, ink, true),
      gap(), code(amount(q.total) .. " USD", ink, 18) },
    t(m.busy or m.error or (q.saving > 0 and ("One bag free. You save " .. amount(q.saving) .. ".")
        or "Buy 3 or more. The cheapest bag is free."), 14, dim),
    editing and button("Review order", "review") or t("Continue in the main view. If you opened only the basket, close it and open the shop.", 14, dim) }
end

return function(m, lots, q)
  if m.basket then return basket(m, lots, q) end
  local dark, bulk_mode = m.style == "Shell", m.style == "Bulk"
  local pages = { Shelf = shelf, Shell = shell, Bulk = bulk }
  local faces = dark and { "Menlo", "mono" } or bulk_mode and { "sans" } or { "Georgia", "serif" }
  local page
  if m.phase == "receipt" or m.phase == "review" then
    page = checkout(m, q)
  elseif m.busy then
    page = title(m.busy, 26)
  elseif m.phase == "rollback" then
    page = column { gap = 14, title("Order status unknown", 30),
      t("Database rollback detected. Checkout is paused. Verify the order before retrying.", 16) }
  elseif m.phase == "unconfirmed" then
    page = column { gap = 14, title("Waiting for independent confirmation", 30),
      t("The order is saved. Check its status before placing another order.", 16),
      button("Check status", "check") }
  elseif m.phase == "unavailable" then
    page = column { gap = 14, title("Order status unknown", 30),
      t("Could not read the ledger. Check again before placing an order.", 16), button("Check again", "check") }
  else
    page = pages[m.style](m, lots)
  end
  -- The primary tree carries the actual Kit controls and remains usable by
  -- old viewers. Local alternatives reuse them without duplicating actions.
  if remote_document and not m.busy and m.phase == "cart" then
    page.local_views = {}
    for name, build in pairs(pages) do
      if name ~= m.style then page.local_views[name] = build({ slot = true }, lots) end
    end
  end
  return column { width = "grow", height = "grow", bg = cream, window_title = "Port Roast",
    receipts = remote_document, reply = remote_document and m.reply or nil,
    local_presentation = remote_document, local_app = remote_document and "Solar-Shift",
    kit.settings({ skin = "neutral", appearance = "light", radius = 5, font_title = faces,
      resource_font = remote_document and "print/mono",
      local_titles = remote_document and { Shelf = { "Georgia", "serif" }, Shell = { "mono" }, Bulk = { "sans" } },
      font_data = { "SF Mono", "Menlo", "mono" }, font_content = { "Georgia", "serif" },
      roles = { accent = "#b83e1b" } }),
    column { width = "grow", height = "grow", scroll_y = true, gap = 20, pad = { x = 30, y = 18 },
      row { width = "grow", cross_align = "center", gap = 12, when = { { width = { below = 640, band = 8 }, dir = "column" } },
        row { gap = 11, cross_align = "center",
          row { width = 37, height = 37, radius = 7, main_align = "center", cross_align = "center",
            resource_component = remote_document and "print/seal", bg = accent, code(">_", cream, 19) }, t("Port Roast", 23, ink, true) },
        gap(), m.visiting and code(m.account or "Guest",dim,13) or row {}, kit.segmented({ key = "style", local_selector = remote_document, label = "Storefront", value = m.style,
          options = { { label = "Shelf", value = "Shelf" }, { label = "Shell", value = "Shell" },
            { label = "Bulk", value = "Bulk" } }, on_change = { kind = "style" } }) },
      row { width = "grow", height = 1, bg = "#d2d3c7", local_surface = remote_document and "Solar-Shift" },
      page,
      not m.busy and m.phase == "cart" and summary(m, q) or row {},
      row { width = "grow", gap = 10, when = collapse, code("KUI   /   DEMO STORE", dim, 11),
        text(remote_document and "Built-in resources" or "", { family = "$kitData", size = 11,
          color = dim, resource_status = remote_document }),
        gap(), code("F3  Link    F4  Offline    F5  Prediction", dim, 11) } } }
end
