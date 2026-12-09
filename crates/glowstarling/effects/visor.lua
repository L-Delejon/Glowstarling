-- A bar of light sweeping left and right with a fading trail, like a scanner.
effect = { name = "Visor", params = { color = "#ff0010", speed = 1.0, width = 0.08, trail = 0.35 } }

local pos, dir = 0, 1
function frame(t)
  local p = (t * 0.5 * params.speed) % 2
  pos = p < 1 and p or 2 - p
  dir = p < 1 and 1 or -1
end

function pixel(x)
  local r, g, b = color(params.color)
  local d = (x - pos) * dir -- negative behind the bar
  local k
  if d >= 0 then
    k = math.exp(-(d / params.width) ^ 2)
  else
    k = math.max(math.exp(-(d / params.width) ^ 2), math.exp(d / math.max(params.trail, 0.01)) * 0.5)
  end
  return r * k, g * k, b * k
end
