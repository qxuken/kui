-- Prototype: can a local prediction feel instant without masquerading as
-- a successful operation? Only this host touches the monitored workspace.
local render = require("view")
local fs = kui.fs
local samples = {
  ["README.md"] = "# Harbor workspace\n\nThis is a temporary server directory.\nOpen config/monitor.toml to see the active settings.\nThe monitor reads files here in round-robin order.\n",
  ["sites/index.html"] = "<!doctype html>\n<title>Harbor</title>\n<h1>Everything is running.</h1>\n",
  ["sites/health.json"] = '{\n  "service": "harbor",\n  "ready": true\n}\n',
  ["config/routes.toml"] = '[http]\nroot = "/sites"\nhealth = "/sites/health.json"\n',
  ["reports/deploy.txt"] = "Deployment 1842\nTarget   edge-01\nStatus   Complete\nChecks   12 passed\n",
  ["reports/archive/previous.txt"] = "Deployment 1841\nTarget   edge-01\nStatus   Superseded\n",
}
local config = "config/monitor.toml"
local targets = { config }
for name in pairs(samples) do targets[#targets + 1] = name end
table.sort(targets)

local function log(m, tag, line)
  m.serial = m.serial + 1
  table.insert(m.events, 1, { id = m.serial, time = os.date("%H:%M:%S"), tag = tag, line = line })
  if #m.events > 32 then table.remove(m.events) end
end

local function save(m)
  fs.write(m.root .. "/" .. config, kui.toml.encode({
    name = m.name, enabled = m.enabled, interval_seconds = tonumber(m.interval), batch = tonumber(m.batch),
  }))
end

-- Paths are baked into server-side action templates from the directory
-- listing. The viewer supplies an action ID, never a path to open.
local function browse(m, dir, file)
  local base = m.root .. "/" .. dir
  local entries = {}
  for _, name in ipairs(fs.list(base)) do
    local stat = fs.stat(base .. name)
    if stat then
      entries[#entries + 1] = { name = name, dir = stat.dir, bytes = stat.size }
    end
  end
  table.sort(entries, function(a, b)
    if a.dir ~= b.dir then return a.dir end
    return a.name < b.name
  end)
  m.dir, m.entries, m.file = dir, entries, file
  m.preview = file and fs.read(base .. file):sub(1, 2048) or nil
end

local function scan(m)
  local bytes, names = 0, {}
  for _ = 1, tonumber(m.batch) do
    m.cursor = m.cursor % #targets + 1
    local name = targets[m.cursor]
    local data = fs.read(m.root .. "/" .. name)
    bytes = bytes + #data
    names[#names + 1] = name
  end
  m.scans = m.scans + 1
  log(m, "READ", table.concat(names, "  ·  ") .. "    " .. bytes .. " B")
end

function init()
  local root = fs.temp_dir({ prefix = "harbor-prototype-", dir = kui.args[1] })
  for _, path in ipairs({ "config", "sites", "reports", "reports/archive" }) do
    fs.mkdir(root .. "/" .. path)
  end
  for name, body in pairs(samples) do fs.write(root .. "/" .. name, body) end
  local m = { root = root, name = "edge-01", enabled = true, interval = "1", batch = "2",
    elapsed = 0, cursor = 0, scans = 0, events = {}, serial = 0, revision = 1 }
  save(m)
  browse(m, "")
  log(m, "BOOT", "Monitor started with " .. #targets .. " files")
  scan(m)
  return m
end

if not clock then
  clock = kui.timer.every(1000, function() kui.dispatch({ kind = "tick" }) end)
end

local function reject(m, reason)
  m.error = reason
  log(m, "DENY", reason)
end

function update(msg)
  local m = model
  if msg.kind == "tick" then
    if m.enabled then
      m.elapsed = m.elapsed + 1
      if m.elapsed >= tonumber(m.interval) then
        m.elapsed = 0
        scan(m)
      end
    end
  elseif msg.kind == "browse" then
    browse(m, msg.dir, msg.file)
    log(m, "OPEN", "/" .. msg.dir .. (msg.file or ""))
  elseif msg.kind == "scan" then
    scan(m)
  elseif msg.kind == "set" then
    local key, value = msg.key
    if key == "enabled" then
      value = msg.toggle.on
    elseif key == "name" then
      value = msg.change.text
      if #value > 32 or value:find("[%c]") then return reject(m, "Use up to 32 bytes for the name.") end
    elseif key == "interval" then
      value = msg.change.value
      if value ~= "1" and value ~= "3" and value ~= "5" then return end
    elseif key == "batch" then
      value = msg.change.value
      if value ~= "1" and value ~= "2" and value ~= "4" then
        return reject(m, "Batch rejected. This host allows 4 files per scan.")
      end
    else
      return
    end
    m.error = nil
    if m[key] == value then return end
    m[key] = value
    m.revision = m.revision + 1
    if key == "interval" or key == "enabled" then m.elapsed = 0 end
    save(m)
    if m.dir == "config/" then browse(m, m.dir, m.file) end
    log(m, "SET", key .. " = " .. tostring(value) .. "    ·    revision " .. m.revision)
  end
end

function view()
  return render(model)
end
