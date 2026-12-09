-- A rainbow spiral turning around the middle of your setup.
effect = { name = "Spiral", params = { speed = 1.0, twist = 3.0, arms = 1, saturation = 1.0 } }

local turn = 0
function frame(t) turn = t * 0.25 * params.speed end

function pixel(x, y)
  local dx, dy = (x - 0.5) * ASPECT, y - 0.5
  local angle = math.atan(dy, dx) / (2 * math.pi)
  local dist = math.sqrt(dx * dx + dy * dy)
  return hsv(angle * math.max(params.arms, 1) + dist * params.twist - turn, params.saturation, 1)
end
