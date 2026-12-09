-- Falling streaks of code, like the film: bright heads with fading tails.
effect = { name = "Digital Rain", params = { color = "#00ff46", speed = 1.0, columns = 24, length = 0.35 } }

local t_now = 0
function frame(t) t_now = t * params.speed end

function pixel(x, y)
  local cols = math.max(params.columns, 1)
  local col = math.floor(x * cols)
  local r, g, b = color(params.color)
  local k = 0
  -- Two drops per column, each at its own speed.
  for d = 0, 1 do
    local s = hash(col * 13.7 + d * 91.3)
    local head = (t_now * mix(0.35, 0.9, s) + s * 7) % 1.6 - 0.3
    local dist = head - y
    if dist >= 0 and dist < params.length then
      k = math.max(k, (1 - dist / params.length) ^ 2)
    end
  end
  -- The leading LED glows nearly white.
  local white = smoothstep(0.85, 1, k)
  return mix(r * k, 1, white * 0.7), mix(g * k, 1, white * 0.7), mix(b * k, 1, white * 0.7)
end
