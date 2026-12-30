---@meta
---Resumable placed components. The binding owns each mounted session.
local flow = {}
---@alias kui.FlowReply fun(value: any): table
---@alias kui.FlowComponent fun(env: table, props: table, inst: table): kui.Node

---Start once on mount, or whenever the launcher's start message arrives.
---@param run fun(props: table): table?
---@param launch? fun(props: table, start: table?): kui.Node
---@return kui.FlowComponent
function flow.component(run, launch) end

---Wait for a reply or a deadline. Edits leave the same wait active.
---@param draw fun(reply: kui.FlowReply, change: table?, key: integer): kui.Node
---@param ms? number
---@param edit? fun(event: table)
---@return any value Nil on timeout
---@return table event
function flow.wait(draw, ms, edit) end

---@param ms number
function flow.sleep(ms) end

---End this flow without emitting a result.
function flow.cancel() end
return flow
