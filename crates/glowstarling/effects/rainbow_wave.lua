-- A rainbow moving across the whole setup.
effect = { name = "Rainbow Wave", params = { speed = 1.0, size = 1.0, angle = 0 } }

local shift, dx, dy = 0, 1, 0

function frame(t)
  shift = t * 0.15 * params.speed
  local a = math.rad(params.angle)
  dx, dy = math.cos(a), math.sin(a)
end

function pixel(x, y)
  return hsv((x * dx + y * dy) / math.max(params.size, 0.05) - shift, 1, 1)
end
