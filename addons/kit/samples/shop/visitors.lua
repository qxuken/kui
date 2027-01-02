-- A private projection per pseudonymous visitor. Authentication adds authority
-- for one immutable quote. It never changes the owner of a basket.
return function(path, render, lots, price, edit)
  local changed={}
  local db = kui.sqlite.open(path)
  -- One database, unlike the separate rollback-witness experiment.
  assert(db:first("PRAGMA journal_mode=WAL").journal_mode=="wal")
  db:exec("PRAGMA synchronous = FULL")
  db:exec([[CREATE TABLE IF NOT EXISTS baskets (
    visitor TEXT PRIMARY KEY, state TEXT NOT NULL)]])
  db:exec([[CREATE TABLE IF NOT EXISTS purchases (
    receipt INTEGER PRIMARY KEY, visitor TEXT NOT NULL, account TEXT NOT NULL,
    op TEXT NOT NULL UNIQUE, snapshot TEXT NOT NULL,
    placed TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP)]])

  local function read(d, visitor)
    local r = d:first("SELECT state FROM baskets WHERE visitor=:v", { v=visitor })
    if r then return kui.json.decode(r.state) end
    local full = d:first("SELECT count(*) AS n FROM baskets").n >= 256
    return { style="Shelf", cart={ wake=0, relay=0, idle=0 }, phase="cart",
      busy=full and "Store at capacity. New baskets are paused." or nil }
  end

  local function save(d, visitor, m)
    -- A fixed lab budget. Never silently evict a pending basket.
    d:exec([[INSERT INTO baskets(visitor,state)
      SELECT :v,:data WHERE EXISTS(SELECT 1 FROM baskets WHERE visitor=:v)
        OR (SELECT count(*) FROM baskets)<256
      ON CONFLICT(visitor) DO UPDATE SET state=excluded.state]],
      {v=visitor,data=kui.json.encode(m)})
    assert(d:first("SELECT 1 AS ok FROM baskets WHERE visitor=:v", {v=visitor}),"visitor limit")
  end

  local function subject(ctx, q)
    if ctx.grant and ctx.grant.scope==q.op then return ctx.grant.account end
  end

  local function purchase(d, visitor, op)
    return d:first([[SELECT receipt, account, placed FROM purchases
      WHERE visitor=:v AND op=:op]], {v=visitor,op=op})
  end

  -- Explicit per-visitor exports for the optional shared connection.
  -- One MiB of disposable catalog data for the workspace transfer demo.
  -- The host exposes only named byte strings. No filesystem access.
  session_assets = { demo = string.rep("Morning Blend,22", 65536) }
  session_documents = {
    basket = function(ctx)
      local m = read(db, ctx.visitor)
      m.basket = true
      return render(m, lots, price(m.cart))
    end
  }
  session_subscriptions = {
    count = function(ctx) return price(read(db, ctx.visitor).cart).bags end,
    total = function(ctx) return price(read(db, ctx.visitor).cart).total end
  }

  function session_view(ctx)
    local m = read(db,ctx.visitor)
    m.visiting=true
    local q=m.quote
    if q then
      local order=purchase(db,ctx.visitor,q.op)
      local who=subject(ctx,q)
      if order and who and order.account==who then
        m.phase,m.receipt,m.placed="receipt",order.receipt,order.placed
        m.reply={op=q.op, changed=changed[ctx.visitor]==q.op, status="retained", receipt={op=q.op,actor=who,scope="shop/checkout",
          id=order.receipt,revision=order.receipt,decision="accepted"}}
        changed[ctx.visitor]=nil
      elseif order then
        m.locked=true
        if who then m.error="Sign in with the account that placed this order." end
        who=nil
      end
      m.account=who
      if who then
        q.proof=ctx.grant.proof
      elseif ctx.pending and ctx.pending.scope==q.op then
        m.pending=true
      else
        m.auth_busy=ctx.busy
        m.can_sign_in=ctx.can_sign_in
      end
    end
    return render(m,lots,q or price(m.cart))
  end

  function session_update(ctx,msg)
    local effect, committed
    db:transaction(function(d)
      local m=read(d,ctx.visitor)
      if m.busy then return end
      if m.phase=="cart" then
        if msg.kind=="review" then
          local q=price(m.cart)
          if q.bags==0 then m.error="Choose a quantity above zero to start."
          else
            q.op=kui.operations.id()
            q.id=q.op:sub(1,8)
            m.quote,m.phase,m.error=q,"review",nil
          end
        elseif not edit(m,msg) then return end
      else
        local q=m.quote
        if not q or msg.op~=q.op then return end
        local order=purchase(d,ctx.visitor,q.op)
        local who=subject(ctx,q)
        if msg.kind=="signin" then
          effect={interaction="sign-in",scope=q.op}
          return
        elseif msg.kind=="cancel" then
          effect={method="cancel"}
          return
        elseif msg.kind=="back" and not order then
          m.quote,m.phase=nil,"cart"
          effect={method="cancel"}
        elseif msg.kind=="reset" or msg.kind=="again" then
          if not order then return end
          if msg.kind=="reset" then for _,lot in ipairs(lots) do m.cart[lot.sku]=0 end end
          m.phase,m.quote="cart",nil
          effect={method="cancel"}
        elseif msg.kind=="confirm" or msg.kind=="retry" then
          -- Fresh native authority, never a client-provided account.
          if not who or ctx.grant.proof~=msg.proof or order then return end
          committed=q.op
          d:exec([[INSERT INTO purchases(visitor,account,op,snapshot)
              VALUES (:v,:a,:op,:data)]],
            {v=ctx.visitor,a=who,op=q.op,data=kui.json.encode(q)})
          return
        else return end
      end
      save(d,ctx.visitor,m)
    end)
    if committed then changed[ctx.visitor]=committed end
    return effect
  end
end
