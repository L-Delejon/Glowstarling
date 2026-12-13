-- Field of Flowers. A calm, all-day effect: pale blue flowers open one after another across
-- a soft green meadow, sway, then slowly wilt away, and now and then a faint golden magic
-- circle turns over the field.
effect = {
  name = "Field of Flowers",
  params = {
    speed = 1.0, brightness = 1.0, blooms = 1.5, life = 7, rings = 0.5,
    meadow = "#123a24", petal = "#9fd2ff", heart = "#fff6cf", magic = "#ffcf5a",
  },
}

local TAU = 2 * math.pi
local t_now, flowers, circle = 0, {}, nil

function frame(t)
  t_now = t * params.speed
  local rate = math.max(params.blooms, 0.1)
  local life = math.max(params.life, 2)
  flowers = {}
  -- A flower may open in each slot; most open close to one that is already there, so
  -- they spread across the meadow in patches.
  local n = math.floor(t_now * rate)
  for s = n - math.ceil(life * rate), n do
    if hash(s * 1.37) < 0.85 then
      local age = t_now - s / rate
      if age >= 0 and age < life then
        local grow = smoothstep(0, 1.4, age)
        local wilt = smoothstep(life - 2.5, life, age)
        local patch = math.floor(s / 6)
        local px, py = hash(patch * 5.1), 0.2 + hash(patch * 2.3) * 0.6
        local fx = px + (hash(s * 7.3) - 0.5) * 0.4
        local fy = py + (hash(s * 3.9) - 0.5) * 0.7
        flowers[#flowers + 1] = {
          x = fx, y = fy, size = (0.17 + hash(s * 4.4) * 0.12) * grow * (1 - 0.3 * wilt),
          spin = hash(s * 8.8) * TAU, k = 1 - wilt, wilt = wilt,
        }
      end
    end
  end
  -- Every 9 seconds there may be a magic circle somewhere.
  local cslot = math.floor(t_now / 9)
  local age = t_now - cslot * 9
  circle = nil
  if hash(cslot * 6.1) < params.rings and age < 5 then
    circle = { x = 0.2 + hash(cslot * 2.9) * 0.6, k = math.sin(age / 5 * math.pi), turn = age * 0.6 }
  end
end

function pixel(x, y, lx, ly)
  -- The meadow: grass that sways a little, lighter toward the top.
  local mr, mg, mb = color(params.meadow)
  local sway = fbm(x * 8 + math.sin(t_now * 0.7 + ly * 2) * 0.4, ly * 3)
  local m = 0.55 + 0.5 * sway + 0.25 * (1 - ly)
  local r, g, b = mr * m, mg * m, mb * m

  local pr, pg, pb = color(params.petal)
  local hr, hg, hb = color(params.heart)
  for _, f in ipairs(flowers) do
    local dx, dy = (x - f.x) * ASPECT, ly - f.y
    local d = math.sqrt(dx * dx + dy * dy)
    if d < f.size * 1.4 then
      -- Five petals; the flower droops and fades to a duller colour as it wilts.
      local ang = math.atan(dy, dx) + f.spin + 0.25 * math.sin(t_now * 0.8 + f.spin)
      local edge = f.size * (0.65 + 0.35 * math.abs(math.cos(ang * 2.5)))
      local petal = clamp((edge - d) / math.max(f.size * 0.25, 0.003), 0, 1) * f.k
      local cr, cg, cb = mix_rgb(pr, pg, pb, pr * 0.5 + 0.2, pg * 0.45 + 0.15, pb * 0.3, f.wilt)
      r, g, b = mix_rgb(r, g, b, cr, cg, cb, petal)
      local heart = math.exp(-(d / math.max(f.size * 0.25, 0.002)) ^ 2) * f.k
      r, g, b = mix_rgb(r, g, b, hr, hg, hb, clamp(heart, 0, 1))
    end
  end

  -- The magic circle: two thin rings with turning runes between them.
  if circle then
    local dx, dy = (x - circle.x) * ASPECT, ly - 0.5
    local d = math.sqrt(dx * dx + dy * dy)
    local ang = math.atan(dy, dx)
    local ring = math.exp(-((d - 0.42) / 0.02) ^ 2) + math.exp(-((d - 0.32) / 0.018) ^ 2)
    local runes = (math.sin(ang * 12 + circle.turn * 3) > 0.6 and 1 or 0) * math.exp(-((d - 0.37) / 0.025) ^ 2)
    local gr, gg, gb = color(params.magic)
    r, g, b = mix_rgb(r, g, b, gr, gg, gb, clamp((ring + runes * 0.8) * circle.k * 0.6, 0, 1))
  end

  local k = params.brightness
  return clamp(r * k, 0, 1), clamp(g * k, 0, 1), clamp(b * k, 0, 1)
end
