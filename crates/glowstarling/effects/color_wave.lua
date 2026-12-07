-- Two colors flowing across the setup.
effect = { name = "Color Wave", params = { color1 = "#7a00ff", color2 = "#00e1ff", speed = 1.0, size = 0.5 } }

local r1, g1, b1, r2, g2, b2, shift = 0, 0, 0, 0, 0, 0, 0

function frame(t)
  r1, g1, b1 = color(params.color1)
  r2, g2, b2 = color(params.color2)
  shift = t * 0.3 * params.speed
end

function pixel(x)
  local k = 0.5 + 0.5 * math.sin((x / math.max(params.size, 0.05) - shift) * 2 * math.pi)
  return mix_rgb(r1, g1, b1, r2, g2, b2, k)
end
