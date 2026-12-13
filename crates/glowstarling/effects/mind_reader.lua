-- Mind Reader. A soft pink glow where little thought bubbles float up, wobble and pop into
-- sparkles; every few seconds a wavy pink pulse of telepathy sweeps across the board.
effect = {
  name = "Mind Reader",
  params = {
    speed = 1.0, brightness = 1.0, bubbles = 1.2, reading = 7,
    pink = "#ff7ab8", glow = "#3a0f2a", sparkle = "#fff4a8",
  },
}

local TAU = 2 * math.pi
local t_now, bubbles, pops, wave = 0, {}, {}, nil

function frame(t)
  t_now = t * params.speed
  local rate = math.max(params.bubbles, 0.1) * 1.5
  bubbles, pops = {}, {}
  local n = math.floor(t_now * rate)
  for s = n - math.ceil(3.5 * rate), n do
    local age = t_now - s / rate
    local rise = 0.3 + hash(s * 2.1) * 0.25
    local life = 1.6 + hash(s * 5.3) * 1.6 -- when it pops
    local bx = hash(s * 9.7) + math.sin(age * 2.5 + s) * 0.025
    local by = 1.3 - age * rise
    local size = 0.16 + hash(s * 4.1) * 0.12
    if age >= 0 and age < life then
      bubbles[#bubbles + 1] = { x = bx, y = by, r = size * smoothstep(0, 0.3, age), wob = age * 7 }
    elseif age >= life and age < life + 0.6 then
      pops[#pops + 1] = { x = bx, y = 1.3 - life * rise, age = age - life, r = size, seed = s }
    end
  end
  -- The telepathy pulse: a wavy band sweeping from left to right.
  local c = math.max(params.reading, 2)
  local p = t_now % c
  wave = (p < 1.4) and (p / 1.4 * 1.5 - 0.25) or nil
end

function pixel(x, y, lx, ly)
  local pr, pg, pb = color(params.pink)
  local gr, gg, gb = color(params.glow)
  local swirl = fbm(x * 3 + t_now * 0.15, ly * 2 + t_now * 0.1)
  local r, g, b = mix_rgb(gr, gg, gb, pr, pg, pb, 0.15 + 0.3 * swirl)

  -- Bubbles: a bright, slightly wobbly outline around a faint fill.
  for _, bub in ipairs(bubbles) do
    local dx, dy = (x - bub.x) * ASPECT, ly - bub.y
    local d = math.sqrt(dx * dx + dy * dy)
    if bub.r > 0.005 and d < bub.r * 1.6 then
      local ang = math.atan(dy, dx)
      local edge = bub.r * (1 + 0.08 * math.sin(ang * 3 + bub.wob))
      local outline = math.exp(-((d - edge) / (bub.r * 0.22)) ^ 2)
      local fill = clamp((edge - d) / edge, 0, 1) * 0.3
      r, g, b = mix_rgb(r, g, b, 1, 0.85, 0.95, clamp(outline * 0.9 + fill, 0, 1))
    end
  end

  -- Pops: a ring of sparkles flying out and fading.
  local sr, sg, sb = color(params.sparkle)
  for _, pop in ipairs(pops) do
    local spread = pop.r * 0.6 + pop.age * 0.5
    local fade = (1 - pop.age / 0.6) ^ 2
    for i = 0, 5 do
      local a = i * TAU / 6 + hash(pop.seed * 1.7) * TAU
      local sx, sy = pop.x + math.cos(a) * spread / ASPECT, pop.y + math.sin(a) * spread
      local dd = ((x - sx) * ASPECT) ^ 2 + (ly - sy) ^ 2
      r, g, b = mix_rgb(r, g, b, sr, sg, sb, clamp(math.exp(-dd / 0.004) * fade * 1.5, 0, 1))
    end
  end

  if wave then
    local front = wave + 0.05 * math.sin(ly * 9 + t_now * 6)
    local band = math.exp(-((x - front) / 0.07) ^ 2)
    local trail = clamp((front - x) * 4, 0, 1) * math.exp(-(front - x) * 3) * 0.35
    r, g, b = mix_rgb(r, g, b, pr, pg, pb, clamp(trail, 0, 1))
    r, g, b = mix_rgb(r, g, b, 1, 0.9, 0.96, clamp(band, 0, 1))
  end

  local k = params.brightness
  return clamp(r * k, 0, 1), clamp(g * k, 0, 1), clamp(b * k, 0, 1)
end
