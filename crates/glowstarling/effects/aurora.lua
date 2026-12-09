-- Northern lights: slow curtains of green, teal and violet drifting across.
effect = {
  name = "Aurora",
  params = { color1 = "#00ff8c", color2 = "#00b4d8", color3 = "#8c3cff", speed = 1.0, brightness = 1.0 },
}

local t_now = 0
function frame(t) t_now = t * params.speed * 0.15 end

function pixel(x, y)
  -- Curtains: bands that sway along the layout, brightest near their middle.
  local sway = noise(x * 2.5 + t_now, t_now * 0.7) - 0.5
  local band = math.exp(-((y - 0.45 - sway * 0.6) * 2.6) ^ 2)
  local shimmer = mix(0.55, 1, fbm(x * 8 - t_now * 3, y * 2 + t_now))
  local k = band * shimmer * params.brightness
  local c = noise(x * 1.5 - t_now * 0.8, y + 3.3)
  local r1, g1, b1 = color(params.color1)
  local r2, g2, b2 = color(params.color2)
  local r3, g3, b3 = color(params.color3)
  local r, g, b
  if c < 0.5 then
    r, g, b = mix_rgb(r1, g1, b1, r2, g2, b2, c * 2)
  else
    r, g, b = mix_rgb(r2, g2, b2, r3, g3, b3, (c - 0.5) * 2)
  end
  -- A faint night sky stays behind the lights.
  return mix(0.0, r, k) + 0.01, mix(0.0, g, k) + 0.01, mix(0.0, b, k) + 0.03
end
