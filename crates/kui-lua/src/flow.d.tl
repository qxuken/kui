local record flow
  type Reply = function(value: any): {string:any}
  type Component = function(kui.Env, {string:any}, kui.Instance): kui.Node
  -- Teal checks the arguments and allows both silent and emitting bodies.
  type Run = function({string:any})
  type Launch = function({string:any}, {string:any}): kui.Node
  type Draw = function(Reply, {string:any}, integer): kui.Node
  component: function(run: Run, launch?: Launch): Component
  wait: function(render: Draw, ms?: number, edit?: function(kui.Event)): any, kui.Event
  sleep: function(ms: number)
  cancel: function()
end
return flow
