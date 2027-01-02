-- A single-writer checkpoint for small JSON replicas. The app owns its
-- state and decides when an operation is superseded or receipted.
local M, Store, Tx = {}, {}, {}
local json = kui.json
local function copy(value) return json.decode(json.encode(value)) end

function M.open(path, scope, initial)
  assert(type(scope) == "string" and #scope > 0, "missing replica scope")
  local db = kui.sqlite.open(path)
  db:exec([[CREATE TABLE IF NOT EXISTS kui_replica (
    singleton INTEGER PRIMARY KEY CHECK(singleton = 1), scope TEXT NOT NULL,
    generation INTEGER NOT NULL, body TEXT NOT NULL)]])
  db:exec([[INSERT OR IGNORE INTO kui_replica VALUES (1,:scope,0,:body)]],
    {scope=scope, body=json.encode({state=initial, queue=json.array({})})})
  local row = assert(db:first("SELECT * FROM kui_replica WHERE singleton=1"))
  assert(row.scope == scope, "Replica scope changed. Use a separate profile.")
  return setmetatable({db=db, generation=row.generation, scope=scope,
    snapshot=json.decode(row.body)}, {__index=Store})
end

-- No aliases to durable data escape an update. The callback must not yield
-- or perform external effects. One SQLite statement publishes both halves.
function Store:update(fn)
  local generation = self.generation
  local draft = copy(self.snapshot)
  local tx = setmetatable({queue=draft.queue}, {__index=Tx})
  local result = fn(draft.state, tx)
  local bytes = json.encode(draft)
  local next = json.decode(bytes)
  local n = self.db:exec([[UPDATE kui_replica SET generation=generation+1, body=:body
    WHERE singleton=1 AND scope=:scope AND generation=:g]],
    {body=bytes, scope=self.scope, g=generation})
  assert(n.changes == 1, "Profile changed in another window. Reopen with a unique name.")
  self.snapshot, self.generation = next, generation + 1
  return result
end

function Store:read() return copy(self.snapshot.state) end

function Tx:enqueue(body)
  local id = kui.operations.id()
  assert(type(body) == "table" and body.id == nil, "expected an operation without id")
  for k in pairs(body) do assert(type(k) == "string", "expected operation object") end
  local op = copy(body)
  op.id = id
  local bytes = json.encode(op)
  assert(json.decode(bytes).id == id, "expected operation object")
  self.queue[#self.queue+1] = {bytes=bytes}
  return id
end

local function find(queue,id)
  for i,item in ipairs(queue) do
    if json.decode(item.bytes).id == id then return i,item end
  end
  error("Unknown operation")
end

function Tx:discard(id)
  local i,item = find(self.queue,id)
  assert(not item.sent, "Uncertain operation requires a receipt")
  table.remove(self.queue,i)
end

function Tx:settle(id)
  local i,item = find(self.queue,id)
  assert(item.sent, "Receipt for unsent operation")
  table.remove(self.queue,i)
  return json.decode(item.bytes)
end

function Tx:sent(id)
  local _,item = find(self.queue,id)
  return item.sent == true
end

-- Commit send intent before returning any bytes. Repeated calls return the
-- same IDs until the app explicitly settles them. Never suppress duplicates
-- by content. Account for brackets and separators in the encoded array.
function Store:batch(limit)
  local size, ops, dirty = 2, json.array({}), false
  for _,item in ipairs(self.snapshot.queue) do
    local n = size + #item.bytes + (#ops > 0 and 1 or 0)
    if n > limit then
      assert(#ops > 0, "Operation exceeds batch budget")
      break
    end
    ops[#ops+1] = json.decode(item.bytes)
    dirty = dirty or not item.sent
    size = n
  end
  if dirty then
    self:update(function(_,tx)
      for i=1,#ops do tx.queue[i].sent = true end
    end)
  end
  return ops
end
return M
