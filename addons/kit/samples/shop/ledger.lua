-- Disposable prototype. One shop, one shopper, one outstanding checkout.
-- Its operation ID is minted with the immutable quote, independent of any
-- connection, handler, document revision or basket contents.
local M, db = {}, nil
local ops = kui.operations
local function key(op)
  return {scope="shop/checkout", actor="Local", op=op}
end

function M.open(path)
  db = kui.sqlite.open(path)
  db:exec("PRAGMA foreign_keys = ON")
  db:exec("PRAGMA synchronous = FULL")
  local main=db:first("PRAGMA database_list")
  db:exec("ATTACH DATABASE :file AS witness", {file=main.file..".witness"})
  assert(db:first("PRAGMA main.journal_mode=DELETE").journal_mode=="delete")
  assert(db:first("PRAGMA witness.journal_mode=DELETE").journal_mode=="delete")
  db:exec(ops.schema)
  db:exec(ops.window)
  if db:first("SELECT rollback FROM receipt_window").rollback==1 then
    return {rollback=true}
  end
  db:exec([[CREATE TABLE IF NOT EXISTS quotes (
    operation INTEGER PRIMARY KEY AUTOINCREMENT, snapshot TEXT NOT NULL)]])
  db:exec([[CREATE TABLE IF NOT EXISTS checkout (
    slot INTEGER PRIMARY KEY CHECK(slot = 1),
    operation INTEGER NOT NULL REFERENCES quotes)]])
  -- Both the order and the replayable decision commit in one transaction.
  db:exec([[CREATE TABLE IF NOT EXISTS orders (
    receipt INTEGER PRIMARY KEY AUTOINCREMENT,
    operation INTEGER NOT NULL UNIQUE REFERENCES quotes,
    placed TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP)]])
  -- Protect changes to the outstanding quote as well as order commits.
  for _,verb in ipairs({"INSERT","DELETE"}) do
    db:exec("CREATE TEMP TRIGGER quote_"..verb.." AFTER "..verb..[[ ON main.checkout BEGIN
      UPDATE receipt_head SET stamp=lower(hex(randomblob(16)));
      UPDATE observed_head SET stamp=(SELECT stamp FROM receipt_head);
    END;]])
  end
  return M.current()
end

function M.current()
  local row = db:first([[SELECT q.operation, q.snapshot, o.receipt, o.placed,
    (SELECT count(*) FROM orders) AS saved
    FROM checkout c JOIN quotes q USING(operation) LEFT JOIN orders o USING(operation)]])
  if not row then return {} end
  local quote = kui.json.decode(row.snapshot)
  quote.id = row.operation
  local decision,rebuilt
  if quote.op and row.receipt then
    local saved = db:first(ops.lookup, key(quote.op))
    if saved then
      decision = kui.json.decode(saved.receipt)
      assert(decision.id == row.receipt and saved.intent == row.snapshot, "receipt mismatch")
    else
      -- Orders are permanent domain records, independent of receipt retention.
      decision,rebuilt=key(quote.op),true
      decision.id,decision.revision,decision.decision=row.receipt,row.receipt,"accepted"
    end
  end
  return { quote = quote, rebuilt=rebuilt, decision = decision, receipt = tonumber(row.receipt), placed = row.placed, saved = row.saved }
end

function M.review(quote)
  quote.op = ops.id()
  db:transaction(function(d)
    local id = d:exec("INSERT INTO quotes(snapshot) VALUES (:snapshot)",
      { snapshot = kui.json.encode(quote) }).last_id
    d:exec("INSERT INTO checkout(slot, operation) VALUES (1, :id)", { id = id })
  end)
  return M.current()
end

function M.dismiss(id)
  assert(db:exec("DELETE FROM checkout WHERE operation = :id", { id = id }).changes == 1)
  return {}
end

function M.confirm(id, op, before_commit)
  local duplicate = false
  db:transaction(function(d)
    local row = assert(d:first([[SELECT snapshot FROM checkout JOIN quotes USING(operation)
        WHERE operation = :id]], { id = id }), "stale quote")
    -- Old quotes retain their original integer key.
    assert(kui.json.decode(row.snapshot).op == op, "wrong quote operation")
    local saved = op and d:first(ops.lookup, key(op))
    if saved then
      assert(saved.intent == row.snapshot, "operation ID reused")
      duplicate = true
      return
    end
    if d:first("SELECT receipt FROM orders WHERE operation = :id", { id = id }) then
      duplicate = true
      return
    end
    local order = d:exec("INSERT INTO orders(operation) VALUES (:id)", { id = id }).last_id
    if op then
      local event = key(op)
      event.intent = row.snapshot
      event.receipt = kui.json.encode({ op=op, scope=event.scope, actor=event.actor,
          decision="accepted", id=order, revision=order })
      d:exec(ops.insert, event)
    end
    if before_commit then before_commit() end
  end)
  return duplicate
end

return M
