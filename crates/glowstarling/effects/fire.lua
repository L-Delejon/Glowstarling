-- Flames licking up every device: hottest at the bottom, flickering as they rise.
effect = { name = "Fire", params = { speed = 1.0, height = 1.0, embers = "#ff2200", flames = "#ffb000" } }

local t_now = 0
function frame(t) t_now = t * params.speed end

function pixel(x, y, lx, ly)
  -- ly runs from the top (0) to the bottom (1) of each device.
  -- 1 at the bottom, 0 at the top; taller flames reach higher.
  local base = clamp(1 - (1 - ly) / math.max(params.height, 0.1), 0, 1)
  -- Noise rising over time: tongues of flame reaching up and breaking off.
  local n = fbm(x * 7, ly * 4 + t_now * 2.5)
  local heat = clamp(base * 1.25 - 0.2 + (n - 0.5) * 1.3 * (0.4 + base), 0, 1)
  local er, eg, eb = color(params.embers)
  local fr, fg, fb = color(params.flames)
  if heat < 0.5 then
    local k = heat / 0.5
    return er * k, eg * k, eb * k
  end
  local r, g, b = mix_rgb(er, eg, eb, fr, fg, fb, (heat - 0.5) / 0.5)
  -- The very hottest spots turn nearly white.
  return mix_rgb(r, g, b, 1, 0.95, 0.7, smoothstep(0.92, 1, heat) * 0.6)
end
