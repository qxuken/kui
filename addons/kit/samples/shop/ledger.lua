-- Disposable prototype. One shop, one shopper, one outstanding checkout.
-- Its operation key is the immutable quote's row ID, independent of any
-- connection, handler, document revision or basket contents.
local M, db = {}, nil

function M.open(path)
  db = kui.sqlite.open(path)
  db:exec("PRAGMA foreign_keys = ON")
  db:exec("PRAGMA synchronous = FULL")
  db:exec([[CREATE TABLE IF NOT EXISTS quotes (
    operation INTEGER PRIMARY KEY AUTOINCREMENT, snapshot TEXT NOT NULL)]])
  db:exec([[CREATE TABLE IF NOT EXISTS checkout (
    slot INTEGER PRIMARY KEY CHECK(slot = 1),
    operation INTEGER NOT NULL REFERENCES quotes)]])
  -- The order and its receipt are the same record. No second write after commit.
  db:exec([[CREATE TABLE IF NOT EXISTS orders (
    receipt INTEGER PRIMARY KEY AUTOINCREMENT,
    operation INTEGER NOT NULL UNIQUE REFERENCES quotes,
    placed TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP)]])
  return M.current()
end

function M.current()
  local row = db:first([[SELECT q.operation, q.snapshot, o.receipt, o.placed,
    (SELECT count(*) FROM orders) AS saved
    FROM checkout c JOIN quotes q USING(operation) LEFT JOIN orders o USING(operation)]])
  if not row then return {} end
  local quote = kui.json.decode(row.snapshot)
  quote.id = row.operation
  return { quote = quote, receipt = tonumber(row.receipt), placed = row.placed, saved = row.saved }
end

function M.review(quote)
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

function M.confirm(id, before_commit)
  local duplicate = false
  db:transaction(function(d)
    assert(d:first("SELECT operation FROM checkout WHERE operation = :id", { id = id }), "stale quote")
    if d:first("SELECT receipt FROM orders WHERE operation = :id", { id = id }) then
      duplicate = true
      return
    end
    d:exec("INSERT INTO orders(operation) VALUES (:id)", { id = id })
    if before_commit then before_commit() end
  end)
  return duplicate
end

return M
