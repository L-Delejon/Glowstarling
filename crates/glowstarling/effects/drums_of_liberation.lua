-- Drums of Liberation. A joyful heartbeat drum, ba-dum... ba-dum: every beat sends a soft,
-- rubbery ring bouncing out from the middle over a bright sky of cream and lavender clouds.
effect = {
  name = "Drums of Liberation",
  params = {
    speed = 1.0, brightness = 1.0, bpm = 100, clouds = 0.7,
    sky = "#fff1d6", cloud = "#c6b4ff", ring = "#ffffff",
  },
}

local t_now, rings, thump = 0, {}, 0

function frame(t)
  t_now = t * params.speed
  -- One heartbeat is a strong hit and a softer echo right behind it.
  local period = 60 / math.max(params.bpm, 20)
  rings, thump = {}, 0
  local n = math.floor(t_now / period)
  for i = n - 4, n do
    for _, hit in ipairs({ { 0, 1 }, { 0.22, 0.6 } }) do
      local age = t_now - (i + hit[1]) * period
      if age >= 0 and age < 2.4 then
        rings[#rings + 1] = { age = age, k = hit[2] }
        thump = math.max(thump, hit[2] * math.exp(-age * 9))
      end
    end
  end
end

function pixel(x, y, lx, ly)
  local sr, sg, sb = color(params.sky)
  local cr, cg, cb = color(params.cloud)

  -- Puffy clouds drifting by; the whole sky jumps a little brighter on each beat.
  local puff = fbm(x * 3.5 - t_now * 0.12, ly * 1.6 + 0.3 * math.sin(t_now * 0.2))
  local cloud = smoothstep(0.42, 0.68, puff) * params.clouds
  local r, g, b = mix_rgb(sr, sg, sb, cr, cg, cb, cloud)
  local dim = 0.4 + 0.6 * thump
  r, g, b = r * dim, g * dim, b * dim

  -- Rubbery rings: they wobble as they spread, like a stretched drum skin.
  local dx, dy = (x - 0.5) * ASPECT, ly - 0.5
  local d = math.sqrt(dx * dx + dy * dy)
  local ang = math.atan(dy, dx)
  local wr, wg, wb = color(params.ring)
  for _, ring in ipairs(rings) do
    local rad = ring.age * 0.9 * (1 + 0.15 * math.sin(ring.age * 14) * math.exp(-ring.age * 3))
    local wobble = 0.035 * math.sin(ang * 5 + ring.age * 9) * math.exp(-ring.age)
    local e = (d + wobble - rad) / (0.05 + 0.04 * ring.age)
    local fade = math.max(0, 1 - ring.age / 2.4) ^ 1.5
    r, g, b = mix_rgb(r, g, b, wr, wg, wb, clamp(math.exp(-e * e) * fade * ring.k * 1.3, 0, 1))
  end

  local k = params.brightness
  return clamp(r * k, 0, 1), clamp(g * k, 0, 1), clamp(b * k, 0, 1)
end
