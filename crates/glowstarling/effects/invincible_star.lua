-- Invincible Star. A frantic rainbow strobe with twinkles racing along the rows; near the end
-- it slows into a stuttering blink and wears off, then a fresh star kicks it off again.
effect = {
  name = "Invincible Star",
  params = { speed = 1.0, brightness = 1.0, duration = 8, rate = 14, rest = 2.5, idle = "#1a0d00" },
}

local t_now, hue, on, power, start_flash = 0, 0, 1, 0, 0

function frame(t)
  t_now = t * params.speed
  local dur = math.max(params.duration, 1)
  local rest = math.max(params.rest, 0)
  local p = t_now % (dur + rest)
  if p < dur then
    local f = p / dur
    -- The colours step fast, then slow down over the last quarter while it blinks out.
    local slow = clamp((f - 0.75) / 0.25, 0, 1)
    local steps = params.rate * (1 - 0.6 * slow)
    hue = math.floor(t_now * steps) / 6
    local blink = 3 + 9 * slow
    on = (slow == 0 or (p * blink) % 1 < 0.75 - 0.45 * slow) and 1 or 0.15
    power = 1 - 0.5 * slow * slow
    start_flash = math.max(0, 1 - p * 4)
  else
    on, power, start_flash = 0, 0, 0
  end
end

function pixel(x, y, lx, ly)
  local ir, ig, ib = color(params.idle)
  if power == 0 then return ir * params.brightness, ig * params.brightness, ib * params.brightness end

  local r, g, b = hsv(hue + x * 0.25 + ly * 0.1, 1, 1)
  -- Twinkles: bright diagonal sweeps racing along, plus individual keys glinting white.
  local sweep = (x * 4 + ly * 1.2 - t_now * 3) % 1
  local glint = math.exp(-((sweep - 0.5) * 18) ^ 2)
  local h = hash2(math.floor(x * 50), math.floor(ly * 8) + math.floor(t_now * 12) * 0.13)
  if h > 0.93 then glint = math.max(glint, (h - 0.93) / 0.07) end
  r, g, b = mix_rgb(r, g, b, 1, 1, 1, clamp(glint * 0.8 + start_flash, 0, 1))

  local k = on * power
  r, g, b = mix_rgb(ir, ig, ib, r, g, b, k)
  local bright = params.brightness
  return clamp(r * bright, 0, 1), clamp(g * bright, 0, 1), clamp(b * bright, 0, 1)
end
