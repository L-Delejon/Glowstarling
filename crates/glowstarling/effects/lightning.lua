-- A thunderstorm: a dark, restless sky lit up by sudden flashes.
effect = { name = "Lightning", params = { sky = "#0a1040", flash = "#d8e4ff", storminess = 0.5, speed = 1.0 } }

local t_now, flashes = 0, {}
function frame(t)
  t_now = t * params.speed
  flashes = {}
  -- Every quarter second a chance of a strike somewhere; each lasts under a second.
  local slot = math.floor(t_now * 4)
  for s = slot - 3, slot do
    if hash(s * 3.17) < params.storminess * 0.35 then
      local age = t_now - s / 4
      -- Real lightning flickers: a few quick pulses, then gone.
      local flick = (math.floor(age * 24) % 3 ~= 1) and 1 or 0.25
      flashes[#flashes + 1] = { x = hash(s * 7.1), k = math.max(0, 1 - age / 0.7) ^ 1.2 * flick }
    end
  end
end

function pixel(x, y)
  local sr, sg, sb = color(params.sky)
  local cloud = mix(0.35, 1, fbm(x * 4 + t_now * 0.3, y * 3))
  local r, g, b = sr * cloud, sg * cloud, sb * cloud
  local fr, fg, fb = color(params.flash)
  for _, f in ipairs(flashes) do
    -- Brightest where it strikes; the rest of the sky lights up less.
    local near = math.exp(-((x - f.x) * 2.5) ^ 2)
    r, g, b = mix_rgb(r, g, b, fr, fg, fb, clamp(f.k * mix(0.25, 1.2, near), 0, 1))
  end
  return r, g, b
end
