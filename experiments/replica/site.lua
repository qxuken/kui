-- Installed host code. Only locally enrolled public actor IDs can read
-- the change cursor or submit app requests. Check each grant separately.
return function(members, cursor, apply)
  local function authorize(ctx, write)
    local grants = kui.json.decode(kui.fs.read(members))
    local actor = grants[ctx.visitor]
    assert(actor and actor.read == true and (not write or actor.sync == true), "Unavailable")
  end
  function session_view() return column {} end
  function session_update() end
  session_subscriptions = {
    revision=function(ctx)
      authorize(ctx,false)
      return cursor()
    end
  }
  session_calls = {
    sync=function(ctx,input)
      authorize(ctx,true)
      local before = cursor()
      local response = apply(kui.json.decode(input),ctx.visitor)
      if cursor() ~= before then kui.dispatch({kind="changed"}) end
      return kui.json.encode(response)
    end
  }
  function init() return {revision=0} end
  function update() model.revision=model.revision+1 end
  -- The parent revision invalidates all projections, including other peers.
  function view() return text(tostring(model.revision)) end
end
