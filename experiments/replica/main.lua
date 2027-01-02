local options = kui.parse_args({name="counter",options={
  db={value="path",help="Local state database"},
  members={value="path",help="Enrolled actor permissions"},
  trial={value="stage",help="Run the lab client"},
  link={value="profile",default="0",help="Link profile"},
  checks={default=false,help="Exercise checkpoint semantics"},
}})
if options.checks then require("test.main") return end
if options.members then
  local db=kui.sqlite.open(options.db)
  db:exec("CREATE TABLE IF NOT EXISTS adds (actor TEXT, id TEXT, PRIMARY KEY(actor,id))")
  local function count() return db:first("SELECT count(*) AS n FROM adds").n end
  require("site")(options.members,count,function(input,actor)
    local ids=kui.json.array({})
    db:transaction(function(tx)
      for _,op in ipairs(input.ops) do
        assert(op.add==1 and type(op.id)=="string" and #op.id==32)
        tx:exec("INSERT OR IGNORE INTO adds VALUES (:actor,:id)",{actor=actor,id=op.id})
        ids[#ids+1]=op.id
      end
    end)
    return {value=count(),ids=ids}
  end)
  return
end

local r=require("local_replica").open(options.db,kui.__origin.scope,{value=0})
require("trial")(tonumber(options.link),options.trial,options.db,function(stage,call)
  if stage=="draft" then
    r:update(function(_,tx) tx:enqueue({add=1}) tx:enqueue({add=1}) end)
    return
  end
  local ops=r:batch(12000)
  if stage=="retry" then assert(#ops==2) end
  local reply=assert(call({ops=ops}))
  if stage=="lost" then assert(#ops==2 and reply.value==2) return end
  assert(reply.value==2 and #ops==#reply.ids)
  r:update(function(state,tx)
    for _,id in ipairs(reply.ids) do tx:settle(id) end
    state.value=reply.value
  end)
  assert(#r:batch(12000)==0)
end)
