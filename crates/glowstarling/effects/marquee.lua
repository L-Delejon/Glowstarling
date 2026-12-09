-- Theater lights chasing each other across your setup in two colors.
effect = { name = "Marquee", params = { color1 = "#ffb300", color2 = "#ff0050", count = 12, speed = 1.0, soft = 0.15 } }

local shift = 0
function frame(t) shift = t * 0.8 * params.speed end

function pixel(x)
  local v = (x * params.count - shift) % 1
  -- 0..1 inside each band, with soft edges between the two colors.
  local s = math.max(params.soft, 0.001)
  local k = smoothstep(0.5 - s, 0.5 + s, v) - smoothstep(1 - s, 1, v)
  local r1, g1, b1 = color(params.color1)
  local r2, g2, b2 = color(params.color2)
  return mix_rgb(r1, g1, b1, r2, g2, b2, clamp(k, 0, 1))
end
