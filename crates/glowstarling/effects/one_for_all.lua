-- One For All. Emerald cracks spread out from the middle like glowing veins as the power
-- builds - 5%, 20%, 45%, 100% - flaring at each step and crackling more and more, until a
-- white-green smash bursts across the board and it all starts again.
effect = {
  name = "One For All",
  params = {
    speed = 1.0, brightness = 1.0, charge = 7, crackle = 0.6,
    green = "#19ff6a", dark = "#02140a", flash = "#eafff0",
  },
}

local STEPS = { 0.05, 0.2, 0.45, 1.0 }
local t_now, power, step_flash, smash = 0, 0, 0, -1

function frame(t)
  t_now = t * params.speed
  local c = math.max(params.charge, 2)
  local total = c + 1.6 -- the charge, then the smash and its afterglow
  local p = t_now % total
  if p < c then
    -- Power climbs in jumps: it eases toward each step, which flares as it lands.
    local f = p / c
    local i = math.min(math.floor(f * #STEPS) + 1, #STEPS)
    local within = f * #STEPS - (i - 1)
    local from = STEPS[i - 1] or 0
    power = from + (STEPS[i] - from) * smoothstep(0, 0.35, within)
    step_flash = math.max(0, 1 - within * 5) * (i > 1 and 1 or 0)
    smash = -1
  else
    power, step_flash = 1, 0
    smash = p - c
  end
end

function pixel(x, y, lx, ly)
  local gr, gg, gb = color(params.green)
  local dr, dg, db = color(params.dark)
  local fr, fg, fb = color(params.flash)

  -- Fixed veins: the thin ridges where two noise fields cross over.
  local n = fbm(x * 5.5, ly * 2.6)
  local vein = math.exp(-((n - 0.5) * 22) ^ 2)
  vein = math.max(vein, 0.7 * math.exp(-((fbm(x * 9 + 3, ly * 4) - 0.5) * 26) ^ 2))

  -- The veins light up outward from the middle as the power rises.
  local dx, dy = (x - 0.5) * ASPECT, ly - 0.5
  local d = math.sqrt(dx * dx + dy * dy)
  local reach = power * 1.6
  local lit = clamp((reach - d) * 5 + (noise(x * 7, ly * 3) - 0.5), 0, 1)

  -- Crackle: sparks race along the lit veins, more of them the stronger it gets.
  local run = noise(x * 20 - t_now * 9, ly * 6 + t_now * 5)
  local zap = (run > 1 - params.crackle * 0.45 * (0.4 + power)) and 1 or 0
  local glow = vein * lit * (0.35 + 0.5 * power + 0.6 * zap)

  local r, g, b = dr, dg, db
  local aura = 0.12 * power * pulse(t_now, 0.8) * lit
  r, g, b = mix_rgb(r, g, b, gr, gg, gb, clamp(glow + aura, 0, 1))
  r, g, b = mix_rgb(r, g, b, fr, fg, fb, clamp(vein * lit * (zap * 0.5 * power + step_flash * 0.8), 0, 1))

  -- The smash: a white wall blasting out from the middle, then the green afterglow fades.
  if smash >= 0 then
    local front = smash * 2.2
    local wave = math.exp(-((d - front) * 5) ^ 2)
    local behind = clamp((front - d) * 3, 0, 1) * math.max(0, 1 - smash / 1.6) ^ 2
    r, g, b = mix_rgb(r, g, b, gr, gg, gb, behind)
    r, g, b = mix_rgb(r, g, b, fr, fg, fb, clamp(wave + math.max(0, 1 - smash * 6), 0, 1))
  end

  local k = params.brightness
  return clamp(r * k, 0, 1), clamp(g * k, 0, 1), clamp(b * k, 0, 1)
end
