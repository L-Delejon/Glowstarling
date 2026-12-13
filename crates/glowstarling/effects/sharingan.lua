-- Sharingan. A red eye opens in the middle of the board, its three marks circling the pupil
-- faster and faster until the pattern snaps into a sharp three-bladed pinwheel. Then black
-- flames with a violet edge creep in from the sides, and burn out before the eye resets.
effect = {
  name = "Sharingan",
  params = {
    speed = 1.0, brightness = 1.0, cycle = 12, size = 1.0, flames = 1.0,
    iris = "#e0101c", mark = "#120004", glow = "#ff5a4a", flame = "#8a3cff",
  },
}

local TAU = 2 * math.pi
local t_now, spin, last_t = 0, 0, nil
local morph, flash, burn, open_k = 0, 0, 0, 1

local function ease(v) v = clamp(v, 0, 1) return v * v * (3 - 2 * v) end

function frame(t)
  t_now = t * params.speed
  local dt = last_t and clamp(t_now - last_t, 0, 0.1) or 0
  last_t = t_now
  local c = math.max(params.cycle, 5)
  local p = (t_now % c) / c

  -- The eye opens at the start of each cycle and shuts briefly at the end.
  open_k = ease(p / 0.06) * ease((1 - p) / 0.04)
  -- The marks spin up, the pattern snaps over at the halfway point, then turns slowly.
  local rate
  if p < 0.5 then
    rate = 0.25 + 2.6 * (p / 0.5) ^ 2
    morph = 0
  else
    rate = 0.35
    morph = ease((p - 0.5) / 0.03)
  end
  spin = spin + dt * rate * TAU
  flash = math.max(0, 1 - math.abs(p - 0.5) / 0.03)
  burn = (p > 0.62) and ease((p - 0.62) / 0.15) * ease((0.97 - p) / 0.1) * params.flames or 0
end

-- One comma-shaped mark: a round head and a tail curling backwards along the ring.
local function tomoe(dx, dy, a0, ring, sz)
  local hx, hy = math.cos(a0) * ring, math.sin(a0) * ring
  local head = math.exp(-((dx - hx) ^ 2 + (dy - hy) ^ 2) / (sz * sz))
  local d = math.sqrt(dx * dx + dy * dy)
  local behind = (a0 - math.atan(dy, dx)) % TAU -- how far behind the head, going round
  local tail = 0
  if behind < 1.2 then
    local w = sz * 0.75 * (1 - behind / 1.2)
    tail = math.exp(-((d - ring - behind * sz * 0.4) / math.max(w, 0.004)) ^ 2) * (1 - behind / 1.2)
  end
  return math.max(head, tail)
end

function pixel(x, y, lx, ly)
  local R = 0.42 * math.max(params.size, 0.2)
  local dx, dy = (x - 0.5) * ASPECT, ly - 0.5
  local d = math.sqrt(dx * dx + dy * dy)
  local ang = math.atan(dy, dx)
  local ir, ig, ib = color(params.iris)
  local mr, mg, mb = color(params.mark)

  -- Around the eye: a dim, smouldering red.
  local smoke = fbm(x * 4 + t_now * 0.2, ly * 2 - t_now * 0.3)
  local r, g, b = ir * (0.08 + 0.1 * smoke), ig * 0.05, ib * 0.06

  local rr = d / R
  local iris_k = clamp((1 - rr) * 12, 0, 1) * open_k
  if iris_k > 0 then
    -- The iris: brighter toward the middle, a dark rim, a thin inner ring and a pupil.
    local er, eg, eb = ir * (1.05 - 0.35 * rr), ig, ib
    local mark = math.exp(-((rr - 0.97) / 0.06) ^ 2)
    mark = math.max(mark, 0.6 * math.exp(-((rr - 0.6) / 0.025) ^ 2) * (1 - morph))
    mark = math.max(mark, clamp((0.17 - rr) * 30, 0, 1))
    -- Three marks, then the pinwheel.
    if morph < 1 then
      local tm = 0
      for i = 0, 2 do tm = math.max(tm, tomoe(dx / R, dy / R, spin + i * TAU / 3, 0.6, 0.12)) end
      mark = math.max(mark, tm * (1 - morph))
    end
    if morph > 0 then
      local blade = math.cos(3 * (ang - spin) + rr * 4.5)
      local shape = clamp((blade - 0.35) * 6, 0, 1) * clamp((rr - 0.15) * 20, 0, 1) * clamp((0.93 - rr) * 20, 0, 1)
      mark = math.max(mark, shape * morph)
    end
    er, eg, eb = mix_rgb(er, eg, eb, mr, mg, mb, clamp(mark, 0, 1))
    r, g, b = mix_rgb(r, g, b, er, eg, eb, iris_k)
  end

  -- The halo glows on the snap.
  local gr, gg, gb = color(params.glow)
  r, g, b = mix_rgb(r, g, b, gr, gg, gb, clamp(flash * math.exp(-((rr - 1) * 2.5) ^ 2), 0, 1))

  -- Black flames creeping in from the left and right.
  if burn > 0 then
    local edge = math.min(x, 1 - x) * ASPECT
    local lick = fbm(x * 9, ly * 3 + t_now * 2.5)
    local reach = burn * 0.45
    local inside = (reach - edge) * 14 + (lick - 0.5) * 3
    local fr, fg, fb = color(params.flame)
    local rim = math.exp(-(inside * 1.2) ^ 2) * burn
    local fill = clamp(inside, 0, 1)
    r, g, b = mix_rgb(r, g, b, 0.01, 0, 0.015, fill)
    r, g, b = mix_rgb(r, g, b, fr, fg, fb, clamp(rim, 0, 1))
  end

  local k = params.brightness
  return clamp(r * k, 0, 1), clamp(g * k, 0, 1), clamp(b * k, 0, 1)
end
