-- A comet racing across your setup again and again, its tail fading behind it.
effect = { name = "Comet", params = { color = "#00b4ff", rainbow = false, speed = 1.0, tail = 0.4, background = "#000000" } }

local head, t_now = 0, 0
function frame(t)
  t_now = t
  head = (t * 0.45 * params.speed) % 1.6 - 0.3
end

function pixel(x, y)
  local br, bg, bb = color(params.background)
  local r, g, b = color(params.color)
  if params.rainbow then r, g, b = hsv(t_now * 0.1, 1, 1) end
  -- A slight tilt so the comet crosses rows one after another.
  local d = head - (x + y * 0.08)
  local k = 0
  if d >= 0 then
    k = (1 - d / math.max(params.tail, 0.01))
    k = k > 0 and k ^ 2.5 or 0
  elseif d > -0.02 then
    k = 1
  end
  local white = d >= 0 and d < 0.015 and 0.5 or 0
  r, g, b = mix_rgb(r, g, b, 1, 1, 1, white)
  return mix_rgb(br, bg, bb, r, g, b, k)
end
