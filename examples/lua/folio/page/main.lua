-- Server owns the frame and its counter. It never sees the local editor's text.
function init() return {visits=0} end
function update(m) if m.check then model.visits=model.visits+1 end end
function view()
  return column{width="grow",height="grow",bg="#dfe8e5",pad=18,gap=14,scroll_y=true,
    row{width="grow",gap=10,cross_align="center",
      text("Fieldwork",{size=21,bold=true,color="#173c37"}),
      text("Remote page",{size=13,color="#456961"}),row{width="grow"},
      row{pad=8,radius=6,bg="#c0d9d1",hover_bg="#b1cec5",role="button",label="Ping host",
        cursor="pointer",on_click={check=true},
        text("Ping host  ·  "..model.visits,{size=13,bold=true,color="#15483c"})}},
    row{width="grow",height=1,local_surface="Folio"},
    text("Ctrl+4 disconnects this page. The editor has its own connection.",{size=13,color="#3f605d"})}
end
