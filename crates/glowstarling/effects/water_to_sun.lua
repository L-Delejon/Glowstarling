-- Water to Sun Breathing. Flowing blue waves with white foam crests roll across the board
-- like a woodblock print; then a spark catches somewhere and the water turns, ring by ring,
-- into blazing orange and gold sun-flame, which cools back into water before the next form.
effect = {
  name = "Water to Sun",
  params = {
    speed = 1.0, brightness = 1.0, cycle = 12,
    water = "#1f6fe0", deep = "#06204a", foam = "#e8f6ff", sun = "#ff5a0a", gold = "#ffd23a",
  },
}

local t_now, ignite_x, ignite_y, radius, sun_k = 0, 0.5, 0.5, 0, 0

local function ease(v) v = clamp(v, 0, 1) return v * v * (3 - 2 * v) end

function frame(t)
  t_now = t * params.speed
  local c = math.max(params.cycle, 4)
  local n = math.floor(t_now / c)
  local p = (t_now % c) / c
  -- Each cycle the flame catches at a different spot.
  ignite_x, ignite_y = 0.15 + hash(n * 3.7) * 0.7, 0.25 + hash(n * 9.1) * 0.5
  if p < 0.45 then
    radius, sun_k = 0, 0
  elseif p < 0.6 then
    radius, sun_k = ease((p - 0.45) / 0.15) * 2.2, 1
  elseif p < 0.85 then
    radius, sun_k = 2.2, 1
  else
    radius, sun_k = 2.2, 1 - ease((p - 0.85) / 0.15)
  end
end

local function water(x, ly)
  -- Wave bands that curl: each crest is a wobbling line, the water darkens between them.
  local wob = 0.18 * math.sin(x * 9 - t_now * 2.2) + 0.12 * math.sin(x * 4.3 + t_now * 1.1)
    + 0.15 * (fbm(x * 3 - t_now * 0.4, ly * 2) - 0.5)
  local v = (ly * 2.2 + wob - t_now * 0.12) % 1
  local wr, wg, wb = color(params.water)
  local dr, dg, db = color(params.deep)
  local r, g, b = mix_rgb(wr, wg, wb, dr, dg, db, smoothstep(0, 0.9, v))
  -- Foam on the leading edge of each crest, broken up into spray.
  local spray = noise(x * 18 - t_now * 3, ly * 10)
  local crest = math.exp(-((v - 0.03) * 22) ^ 2) * (0.55 + 0.6 * spray)
  local fr, fg, fb = color(params.foam)
  return mix_rgb(r, g, b, fr, fg, fb, clamp(crest, 0, 1))
end

local function sun(x, ly, d)
  -- Rings of flame rolling outward from where it caught, flickering with heat.
  local flick = fbm(x * 10, ly * 4 - t_now * 3)
  local ring = 0.5 + 0.5 * math.cos((d * 7 - t_now * 3.2 + flick * 1.5) * math.pi * 2 / 2)
  local heat = clamp(0.35 + ring * 0.55 + (flick - 0.5) * 0.7, 0, 1)
  local sr, sg, sb = color(params.sun)
  local gr, gg, gb = color(params.gold)
  if heat < 0.5 then
    local k = heat / 0.5
    return sr * (0.3 + 0.7 * k), sg * (0.2 + 0.8 * k) * k, sb * k
  end
  return mix_rgb(sr, sg, sb, gr, gg, gb, (heat - 0.5) / 0.5)
end

function pixel(x, y, lx, ly)
  local r, g, b = water(x, ly)
  if sun_k > 0 then
    local dx, dy = (x - ignite_x) * ASPECT, ly - ignite_y
    local d = math.sqrt(dx * dx + dy * dy)
    local inside = clamp((radius - d) * 6 + (noise(x * 8, ly * 4 + t_now) - 0.5), 0, 1)
    local k = inside * sun_k
    if k > 0 then
      local sr, sg, sb = sun(x, ly, d)
      r, g, b = mix_rgb(r, g, b, sr, sg, sb, k)
    end
    -- The burning edge where water turns to flame.
    if radius < 2.2 then
      local gr, gg, gb = color(params.gold)
      local edge = math.exp(-((d - radius) * 10) ^ 2)
      r, g, b = mix_rgb(r, g, b, gr, gg, gb, clamp(edge, 0, 1))
    end
  end
  local k = params.brightness
  return clamp(r * k, 0, 1), clamp(g * k, 0, 1), clamp(b * k, 0, 1)
end
