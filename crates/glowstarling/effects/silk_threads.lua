-- Silk Threads. Thin, bright white threads whip across a dark board in fast diagonal slashes,
-- fade to crimson as they slacken, and leave red knots glowing where two of them crossed.
effect = {
  name = "Silk Threads",
  params = {
    speed = 1.0, brightness = 1.0, slashes = 2.5, linger = 1.4,
    background = "#10151d", thread = "#f4f7ff", accent = "#d1102e",
  },
}

local t_now, threads = 0, {}

function frame(t)
  t_now = t * params.speed
  local rate = math.max(params.slashes, 0.2)
  local linger = math.max(params.linger, 0.3)
  threads = {}
  local n = math.floor(t_now * rate)
  for s = n - math.ceil((linger + 0.2) * rate), n do
    local age = t_now - s / rate - hash(s * 2.3) / rate
    if age >= 0 and age < linger + 0.15 then
      -- A line through a random point, steeply or gently diagonal, either way.
      local ang = (0.3 + hash(s * 5.9) * 0.5) * (hash(s * 1.1) < 0.5 and 1 or -1)
      local dir = hash(s * 7.7) < 0.5 and 1 or -1
      threads[#threads + 1] = {
        cx = (0.1 + hash(s * 3.3) * 0.8) * ASPECT, cy = 0.2 + hash(s * 8.1) * 0.6,
        dx = math.cos(ang) * dir, dy = math.sin(ang) * dir,
        head = (age / 0.15) * 4 - 2, -- the tip whips from one end to the other
        k = age < 0.15 and 1 or math.max(0, 1 - (age - 0.15) / linger),
      }
    end
  end
end

function pixel(x, y, lx, ly)
  local r, g, b = color(params.background)
  local base = 0.75 + 0.25 * fbm(x * 4, ly * 2 + t_now * 0.1)
  r, g, b = r * base, g * base, b * base

  local tr, tg, tb = color(params.thread)
  local ar, ag, ab = color(params.accent)
  local px, py = x * ASPECT, ly
  local hits, sum = 0, 0
  for _, th in ipairs(threads) do
    local vx, vy = px - th.cx, py - th.cy
    local along = vx * th.dx + vy * th.dy
    if along < th.head then
      local across = math.abs(vx * th.dy - vy * th.dx)
      local line = math.exp(-(across / 0.07) ^ 2) * th.k
      if line > 0.02 then
        -- White while taut, crimson as it fades; the tip burns brightest.
        local cr, cg, cb = mix_rgb(ar, ag, ab, tr, tg, tb, smoothstep(0.15, 0.6, th.k))
        local tip = math.exp(-((along - th.head) / 0.12) ^ 2)
        r, g, b = mix_rgb(r, g, b, cr, cg, cb, clamp(line * (0.8 + tip), 0, 1))
        hits, sum = hits + 1, sum + line
      end
    end
  end
  -- Knots: where two threads cross, a crimson glow.
  if hits >= 2 then
    r, g, b = mix_rgb(r, g, b, ar, ag, ab, clamp(sum * 0.5, 0, 1))
  end

  local k = params.brightness
  return clamp(r * k, 0, 1), clamp(g * k, 0, 1), clamp(b * k, 0, 1)
end
