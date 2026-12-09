-- Emergency lights: red on the left, blue on the right, flashing in turn.
effect = { name = "Police", params = { left = "#ff0000", right = "#0030ff", speed = 1.0 } }

local step = 0
function frame(t) step = (t * params.speed * 6) % 8 end

function pixel(x)
  -- Each side flashes twice, then hands over to the other.
  local s = math.floor(step)
  local left_on = s == 0 or s == 2
  local right_on = s == 4 or s == 6
  if x < 0.5 and left_on then return color(params.left) end
  if x >= 0.5 and right_on then return color(params.right) end
  return 0, 0, 0
end
