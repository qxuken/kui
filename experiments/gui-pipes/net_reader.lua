local net,W=assert(kui.__watch,"Build kui-cli with --features watch-preview"),require("watch")
local C,I,kit=require("consumer"),require("inspector"),require("kit.ui")
local opt=kui.json.decode(kui.fs.read("options"))
opt.der=kui.fs.read(opt.cert)
local scope=opt.grant.scope

-- Network traffic already wakes the runner. Only schedule a clock tick
-- for a pending retry, a stale label or the lease/grant boundary.
local timer,due,scheduled
scheduled=0
local function schedule(m)
  local t=net.now()
  local next_due=m.retry or m.deadline or scope["until"]
  if m.data then next_due=math.min(next_due,m.last+1000*((t-m.last)//1000+1)) end
  if due and due<=next_due then return end
  if timer then timer:cancel() end
  due=next_due
  if m.status~="ended" then
    scheduled=scheduled+1
    timer=kui.timer.after(math.max(1,due-t),function()
      due=nil
      kui.dispatch({kind="clock"})
    end)
  end
end
function init()
  local m=W.new(net,opt,C,I)
  schedule(m)
  if opt.test then kui.dispatch({kind="clock"}) end
  return m
end

function update(msg)
  local m=model
  local k=msg.key
  if msg.kind=="keys" and k and k.phase=="down" and k.code=="tab" and not (k.ctrl or k.alt or k.super) then
    kui.next_frame(function(env)
      if k.shift then env.focus_prev() else env.focus_next() end
    end)
  elseif msg.kind=="keys" and k and k.phase=="down" and not (k.ctrl or k.alt or k.super or k.shift) then
    local kind=({s="stop",l="link",d="cut"})[k.code]
    if kind then msg.kind=kind end
  end
  local r=m.update(msg)
  schedule(m)
  if opt.test then
    if m.logged~=m.status then
      kui.fs.append("events",("%s %d %d\n"):format(m.status,m.generation,net.now()))
      m.logged=m.status
    end
    if r then
      kui.fs.append("times",("%d %.3f %d %d %d %s %d\n"):format(r.ordinal,kui.now(),
        r.size,m.generation,#m.data.picks.rows,r.status,scheduled))
    end
  end
end

local ink,muted,teal="#14333D","#4E6572","#006A63"
local function line(s,size,color,bold)
  return text(s,{size=size,color=color or ink,bold=bold,width="grow"})
end
local links={"Local","Home · 40 ms","Poor · 100 ms"}
local states={
  preview="Allow this live view?", stopped="Live view stopped", opening="Connecting…",
  offline="Disconnected for three seconds",lost="Connection lost",expired="Read lease expired",
  incompatible="Different byte interpretation", withdrawn="Source withdrawn",
  panel_error="Panel failed. Review access to retry.",invalid="Invalid replacement or selection",denied="Access revoked",ended="Session ended"
}
function view(env)
  local m=model
  local d=m.check()
  schedule(m)
  local narrow=env.viewport_w<980
  local function action(kind,label)
    return kit.button({key=kind,label=label,on_press={kind=kind,generation=m.generation,approval=m.approval}})
  end
  local function send(event)
    return {kind="panel",event=event,generation=m.generation,version=m.version}
  end
  local active=m.socket or m.retry
  local status=d and "LIVE" or m.status=="preview" and "PREVIEW" or "LOCKED"
  local content
  if d then
    local left,right=m.panels(send)
    if not m.data then return view(env) end
    if narrow then
      content=column{width="grow",height="grow",scroll_y=true,gap=2,
        column{width="grow",height=586,left},column{width="grow",height=460,right}}
    else
      content=row{width="grow",height="grow",gap=2,bg="#D3E2E3",left,
        column{width="grow",height="grow",bg="#F4F8F8",right}}
    end
  else
    local prompt=m.status=="preview" or m.status=="stopped" or m.status=="panel_error"
    content=column{width="grow",height="grow",scroll_y=true,pad=30,gap=17,bg="#F3F8F7",
      line(states[m.status] or "Unavailable",28,ink,true),
      line(prompt and "Follow future changes to this partial window. A row can leave the window without being deleted."
        or active and "Both panels are cleared. The reader will recheck access before showing data."
        or "Both panels are cleared. Start a new session to review access.",16,muted),
      column{width="grow",pad=20,gap=10,bg="#FFFFFF",
        line("SOURCE     "..opt.source.." · "..scope.issuer.." / "..scope.dataset,14,teal,true),
        line("TO              "..scope.recipient,14,ink,true),
        line("ID, category, label and optional bytes. Time field · "..opt.stamp..".",15),
        line("Synthetic data. Trusted local modules can keep copies. Access ends 15 minutes after launch.",15),
        line("Stopping or reconnecting clears both panels and resets local choices.",15),
        line(opt.capture and ("Window capture to "..opt.capture) or "This reader keeps no offline cache.",14,teal,true),
        line("Read profile    "..scope.meaning,13,muted)},
      prompt and action("allow","Allow live view") or nil}
  end
  local frame=column{width="grow",height="grow",window_title="Kui   /   "..scope.recipient,bg="#FFFFFF",
    on_key={kind="keys",generation=m.generation,approval=m.approval},key_focus=env.focus==nil or nil,
    kit.settings({skin="neutral",appearance="light",roles={accent=teal}}),
    column{width="grow",bg=ink,pad=16,gap=8,
      row{width="grow",gap=10,cross_align="center",
        line(status.."    /    "..opt.title,18,d and "#93F6CF" or "#FFE2AB",true),
        action("link",links[m.link+1]..(m.socket and " · reset" or "").."   L"),
        m.socket and action("cut","Cut link   D") or nil,
        active and action("stop","Stop   S") or nil},
      line(opt.detail.."   ·   Partial window from the latest 32 items   ·   "..opt.stamp,14,"#E3F5F2")},
    d and column{width="grow",pad={x=18,y=10},bg="#DFF3EE",gap=4,
      line(scope.recipient.."    /    "..scope.meaning..(m.generation>1 and "    ·    Reopened with defaults" or "")..(opt.capture and "    ·    Screenshot enabled" or ""),14,teal,true),
      line(("%d rows    ·    %d selected    ·    Revision %s    ·    %d skipped    ·    Confirmed %s"):format(
        #d.cut.rows,#d.picks.rows,d.original.revision,m.skipped,(net.now()-m.last)<1000 and "just now" or ((net.now()-m.last)//1000).." s ago"),13,ink)}
      or row{height=1},
    content}
  if d and not m.check() then return view(env) end
  return frame
end
