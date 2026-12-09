-- One solid color. Sent once, then Glowstarling stays idle.
effect = { name = "Static", static = true, uniform = true, params = { color = "#ff3c00" } }

local r, g, b

function frame()
  r, g, b = color(params.color)
end

function pixel()
  return r, g, b
end
