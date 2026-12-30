local function ask(env)
  if not env.awaiting_files() then assert(env.request_files{tag={kind="original"}}) end
  env.request_paste()
  return text("requester")
end

components = {
  first = function() return text("before requester") end,
  card = function(env,p)
    if p.ready then return text("gone") end
    if p.nested then return component("child/requester",{key="sub",fresh=true}) end
    return ask(env)
  end,
  requester = ask,
  replacement = function() return text("replacement") end,
}
contributes = {{slot="bar",component="first",order=1},{slot="bar",component="card",order=2}}
