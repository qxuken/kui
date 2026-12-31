local kit=require("kit.ui")
local ink,green,muted="#172D34","#087763","#49616B"
local function label(s,size,c,bold) return text(s,{size=size,color=c or ink,bold=bold,width="grow"}) end
local names={live="Live",opening="Connecting",lost="Reconnecting",stopped="Stopped",
  denied="Reader denied",expired="Lease expired",ended="Grant expired",withdrawn="Withdrawn"}
return function(m,env,mux,link)
  if m.signedOut then
    return column{window_title="Kui  /  Watch lab",width="grow",height="grow",bg="#EEF4F5",
      pad=20,gap=12,scroll_y=true,
      column{key="session-status",live="polite",width="grow",text("Session ended",{size=24,color=ink,bold=true})},
      label("All watches stopped. Relaunch Watch lab for a new session.",16,muted)}
  end
  local narrow,tiny=env.viewport_w<870,env.viewport_w<490
  local profiles={"Local","5 Mbps","256 kbps"}
  local list={key="watches",width="grow",height="grow",scroll_y=true,pad=narrow and 12 or 24,gap=10}
  local function button(name,kind,i)
    local w=i and m.rows[i].w
    local key=kind=="reopen" and name:sub(1,4)=="Open" and "stop" or kind
    return kit.button({label=name,key=key..(i or ""),on_press={kind=kind,id=i,
      generation=w and w.generation,approval=w and w.approval}})
  end
  local active,values=0,{}
  for i,r in ipairs(m.rows) do
    local v=r.w.check()
    if v and not r.revoked then active=active+1 values[i]=v end
  end
  list[1]=row{width="grow",cross_align="center",label("Watch lab",tiny and 21 or 27,ink,true),
    row{width="grow"},text(("%d / %d live"):format(active,#m.rows),{size=16,color=green,bold=true})}
  list[2]=column{width="grow",gap=9,pad=16,radius=11,bg="#15343B",
    (tiny and column or row){width="grow",gap=8,cross_align="center",
      label((m.client and "Mutual TLS" or mux and "Shared TLS" or "Separate TLS").."    /    "..profiles[link+1],17,"#FFFFFF",true),
      mux and button("Drop connection","cut") or row{},
      m.client and button("End session","logout") or nil},
    label(mux and ("TLS sessions accepted since launch    "..m.server:accepted().."     ·     Automatic reconnect")
      or "One data socket and one control socket per watch",14,"#B9E3DB")}
  list[3]=label("Synthetic feeds at 10 Hz. Age is time since sampling. Delay is time to delivery. Skips reset on reopen.",14,muted)
  list[4]=label("Slow holds credit for 1.2 s. Reopen resets one watch. Revoke lasts until relaunch.",14,muted)
  for i,r in ipairs(m.rows) do
    local w=r.w
    local v=values[i]
    local name=("%02d    %s"):format(i,r.size<1024 and "256 B" or ("%.0f KiB"):format(r.size/1024))
    local status=names[w.status] or w.status
    if r.revoked and w.status~="denied" then status="Revoked here" end
    local summary=v and ("Sample %d    ·    %d skipped"):format(v.seq,w.skipped) or "No current value"
    local timing=v and ("Age %.0f ms    ·    Delay %.1f ms"):format(kui.now()-v.stamp,r.last) or ""
    local line=(tiny and column or row){width="grow",gap=10,
      column{width=tiny and "grow" or 122,gap=5,label(name,15,ink,true),
        label(status,13,v and green or "#974427",true)},
      column{width="grow",gap=5,label(summary,14,ink,true),v and label(timing,13,muted) or nil}}
    local actions
    if r.revoked or w.status=="ended" then
      actions=text("Relaunch to reset",{size=14,color=muted})
    elseif not w.socket and not w.retry then
      actions=(tiny and column or row){row{},row{button("Open "..i,"reopen",i)}}
    else
      actions=(tiny and column or row){gap=6,
        row{gap=6,button(r.slow and "Resume "..i or "Slow "..i,"slow",i),button("Reopen "..i,"reopen",i)},
        row{gap=6,button("Stop "..i,"stop",i),button("Revoke "..i,"revoke",i)}}
    end
    list[#list+1]=(narrow and column or row){width="grow",bg="#FFFFFF",radius=10,pad=14,
      gap=14,cross_align="center",line,actions}
  end
  if m.focus then env.set_focus(m.focus) m.focus=nil end
  return column{width="grow",height="grow",bg="#EEF4F5",window_title="Kui  /  Watch lab",
    kit.settings({skin="neutral",appearance="light",roles={accent=green}}),column(list)}
end
