-- Hollow Purple. A blue orb gathers on the left and a red one on the right; they pulse, drift
-- together and collide into a purple sphere with a blinding core, which launches across the
-- board and leaves an erased, empty trail that slowly fills back in.
effect = {
  name = "Hollow Purple",
  params = {
    speed = 1.0, brightness = 1.0, cycle = 9, size = 1.0,
    blue = "#2f7bff", red = "#ff2a3c", purple = "#a43cff", core = "#f6ecff",
  },
}

local t_now = 0
local orbs, sphere, void_x, void_k, gather = {}, nil, nil, 0, 0

local function ease(v) v = clamp(v, 0, 1) return v * v * (3 - 2 * v) end

function frame(t)
  t_now = t * params.speed
  local c = math.max(params.cycle, 4)
  local p = (t_now % c) / c
  local s = math.max(params.size, 0.2)
  orbs, sphere, void_x, void_k = {}, nil, nil, 0

  if p < 0.62 then
    -- The orbs appear, charge up with a growing pulse, then drift into the middle.
    local appear = ease(p / 0.15)
    local drift = ease((p - 0.4) / 0.22)
    local throb = 0.85 + 0.15 * math.sin(t_now * (6 + 10 * drift))
    local r = (0.2 + 0.12 * ease(p / 0.4)) * s * appear * throb
    local off = 0.3 * (1 - drift) + 0.04
    gather = ease(p / 0.6)
    orbs[1] = { x = 0.5 - off, y = 0.5 + 0.06 * math.sin(t_now * 1.3), r = r, col = params.blue, k = appear }
    orbs[2] = { x = 0.5 + off, y = 0.5 - 0.06 * math.sin(t_now * 1.3), r = r, col = params.red, k = appear }
  elseif p < 0.72 then
    -- They collide: a purple sphere swells in the middle with a white-hot heart.
    local m = (p - 0.62) / 0.1
    sphere = { x = 0.5, r = (0.18 + 0.22 * ease(m)) * s, flash = 1 - m, core = 1 }
    gather = 1
  elseif p < 0.82 then
    -- It launches, tearing everything in its path out of existence.
    local m = ease((p - 0.72) / 0.1)
    local x = 0.5 + m * 0.95
    sphere = { x = x, r = 0.4 * s, flash = 0, core = 1 - 0.5 * m }
    void_x, void_k = x, 1
    gather = 1 - m
  else
    -- The emptiness fills back in.
    void_x, void_k = 2, 1 - ease((p - 0.82) / 0.18)
    gather = 0
  end
end

function pixel(x, y, lx, ly)
  local ar, ag, ab = color(params.purple)

  -- The background: deep indigo dark with a few faint stars, pulled toward the middle as
  -- the orbs gather.
  local swirl = fbm(x * 5 + t_now * 0.1 * (1 + 4 * gather), ly * 3 - t_now * 0.15)
  local base = 0.05 + 0.08 * swirl
  local r, g, b = 0.25 * base, 0.12 * base, base
  local star = hash2(math.floor(x * 60), math.floor(ly * 12))
  if star > 0.96 then
    local tw = pulse(t_now + star * 40, 2.5 + star * 2)
    r, g, b = r + 0.18 * tw, g + 0.18 * tw, b + 0.25 * tw
  end

  for _, o in ipairs(orbs) do
    local or_, og, ob = color(o.col)
    local dx, dy = (x - o.x) * ASPECT, ly - o.y
    local d = math.sqrt(dx * dx + dy * dy) / math.max(o.r, 0.001)
    -- A soft halo that ripples outward, and a bright edge-lit ball.
    local halo = math.exp(-d * 0.9) * (0.6 + 0.4 * math.sin(d * 6 - t_now * 8)) * 0.5
    local ball = math.exp(-d * d * 1.5)
    local k = clamp(halo + ball, 0, 1) * o.k
    r, g, b = mix_rgb(r, g, b, or_, og, ob, k)
    r, g, b = mix_rgb(r, g, b, 1, 1, 1, clamp(math.exp(-d * d * 6) * 0.7 * o.k, 0, 1))
  end

  -- The erased trail: almost black, a faint violet static where reality was torn away.
  if void_x and void_k > 0 then
    local behind = clamp((void_x - x) * 6, 0, 1)
    local edge = 0.6 + 0.4 * noise(ly * 6, t_now * 3)
    local k = behind * void_k
    local static = hash2(math.floor(x * 90), math.floor(t_now * 20) + ly * 7) > 0.97 and 0.25 or 0
    r, g, b = mix_rgb(r, g, b, ar * static, ag * static * 0.4, ab * static, clamp(k * edge + k * 0.4, 0, 1))
  end

  if sphere then
    local dx, dy = (x - sphere.x) * ASPECT, ly - 0.5
    local d = math.sqrt(dx * dx + dy * dy) / sphere.r
    local churn = fbm(math.atan(dy, dx) * 2 + t_now * 2, d * 3 - t_now * 4)
    local body = clamp(1.4 - d + (churn - 0.5) * 0.6, 0, 1)
    r, g, b = mix_rgb(r, g, b, ar, ag, ab, body)
    local cr, cg, cb = color(params.core)
    r, g, b = mix_rgb(r, g, b, cr, cg, cb, clamp(math.exp(-d * d * 4) * sphere.core + sphere.flash * 0.8, 0, 1))
  end

  local k = params.brightness
  return clamp(r * k, 0, 1), clamp(g * k, 0, 1), clamp(b * k, 0, 1)
end
