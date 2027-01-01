local C={}
function C.init() return {} end
function C.update() end
function C.view(_,cut)
  local rows={}
  for _,r in ipairs(cut.rows) do
    rows[#rows+1]=row {width="grow",height=36,gap=12,cross_align="center",
      text(r.id,{color="#152f3b",family="$kitData",size=12}),text(r.category,{color="#08755f",bold=true,size=13}),
      text(r.bytes and (r.bytes.." B") or "Unknown size",{color="#425565",family="$kitData",size=12}),
      text(r.label,{color="#152f3b",size=13,max_lines=1,ellipsis=true})}
  end
  return column {width="grow",height="grow",gap=12,pad=20,
    text("Selection inspector",{color="#152f3b",size=24,bold=true}),
    text("Revision "..cut.revision.."   /   oldest first",{color="#152f3b",size=14}),
    column {width="grow",height="grow",scroll_y=true,table.unpack(rows)}}
end
return C
