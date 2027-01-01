-- The remote page can name a mount, but has no access to its document.
function init() return { count = 0 } end
function update(msg)
  if msg.ping then model.count = model.count + 1 end
end
function view()
  return column { width = "grow", height = "grow", bg = "#1b303a",
    row { width = "grow", pad = { x = 18, y = 9 }, gap = 16, cross_align = "center",
      text("Workspace", { bold = true, size = 17, color = "#ffffff" }),
      text("Remote page   /   Local preferences", { size = 13, color = "#b4d1da" }),
      row { width = "grow" },
      text("Ctrl+4 disconnects the page", { size = 13, color = "#b4d1da" }),
      row { pad = { x = 12, y = 6 }, radius = 6, role = "button", label = "Ping host",
        bg = "#bceada", hover_bg = "#d6fff0", cursor = "pointer", on_click = { ping = true },
        text("Ping host  ·  " .. model.count, { size = 13, bold = true, color = "#164837" }) },
    },
    row { width = "grow", height = "grow", local_surface = "Preferences" },
  }
end
