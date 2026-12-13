-- A shadow summoner's aura. Violet smoke swirls up from the bottom while the shadows build:
-- tendrils climb higher, a heartbeat thumps faster and faster, embers drift up and eyes open
-- in the dark. Then a white-violet wave sweeps up and the shadows rise as a wall of purple
-- flame, which burns down into embers before the next build begins.
effect = {
  name = "Shadow Rise",
  params = {
    speed = 1.0, power = 1.0, brightness = 1.0, cycle = 10, eyes = 0.6, embers = 0.6,
    shadow = "#6a2bff", core = "#efe2ff", glow = "#3fb4ff",
  },
}

local t_now, last_t, beat_phase = 0, nil, 0
local build, beat, front, burst, after = 0, 0, 0, 0, 0
local watchers, sparks = {}, {}

local function frac(v) return v - math.floor(v) end

function frame(t)
  t_now = t * params.speed
  local dt = last_t and clamp(t_now - last_t, 0, 0.1) or 0
  last_t = t_now

  -- The cycle: half of it building up, then the rise, then the flames burning down.
  local c = math.max(params.cycle, 5)
  local phase = t_now % c
  local build_len, rise_len = c * 0.5, c * 0.3
  if phase < build_len then
    build = (phase / build_len) ^ 1.6
    front, burst, after = 0, 0, 0
  else
    local since = phase - build_len
    build = 0
    front = clamp(since / 0.45, 0, 1)                    -- the wave sweeping bottom to top
    burst = math.max(0, 1 - since / rise_len) ^ 1.3     -- the flames, burning down
    after = clamp(1 - (since - rise_len) / (c - build_len - rise_len), 0, 1) * (since > rise_len and 1 or 0)
  end

  -- A heartbeat that speeds up from about one beat a second to four as the build peaks.
  beat_phase = beat_phase + dt * (0.9 + 3.2 * build * build)
  beat = (1 - frac(beat_phase)) ^ 5 * build

  -- Eyes open more often as the shadows gather.
  watchers = {}
  local slot = math.floor(t_now / 0.5)
  for s = slot - 5, slot do
    if hash(s * 3.17) < params.eyes * (0.25 + 0.75 * math.max(build, burst)) then
      local age = t_now - s * 0.5
      local open = clamp(age / 0.3, 0, 1) * clamp((2.5 - age) / 0.4, 0, 1)
      watchers[#watchers + 1] = { x = 0.05 + hash(s * 7.91) * 0.85, y = 0.2 + hash(s * 1.43) * 0.55, k = open }
    end
  end

  -- Embers drifting up, thicker during the build and the rise.
  sparks = {}
  local eslot = math.floor(t_now * 12)
  local rate = params.embers * (0.15 + 0.6 * build + 0.9 * burst + 0.3 * after)
  for s = eslot - 18, eslot do
    if hash(s * 1.91) < rate then
      local age = t_now - s / 12
      local vel = 0.5 + hash(s * 4.3) * 0.9
      local y = 1.05 - age * vel
      if y > -0.05 then
        sparks[#sparks + 1] = { x = hash(s * 6.7) + math.sin(age * 3 + s) * 0.03, y = y, k = clamp(1 - age / 1.5, 0, 1) }
      end
    end
  end
end

function pixel(x, y, lx, ly)
  local sr, sg, sb = color(params.shadow)
  local cr, cg, cb = color(params.core)
  local h = 1 - ly  -- height above the bottom edge

  -- Two layers of smoke moving against each other; never fully dark.
  local s1 = fbm(x * 4 + t_now * 0.25, ly * 2.5 + t_now * 0.9)
  local s2 = fbm(x * 7 - t_now * 0.4, ly * 4 + t_now * 1.7)
  local smoke = clamp(((s1 * 0.6 + s2 * 0.4) - 0.3) * 1.9, 0, 1)
  local base = (0.22 + 0.5 * smoke) * (0.55 + 0.45 * ly)
  local r, g, b = sr * base, sg * base, sb * base

  -- The build: tendrils climbing higher and thumping with the heartbeat.
  if build > 0 then
    local reach = 0.12 + 0.9 * build
    local tendril = fbm(x * 11, ly * 3 + t_now * (2.5 + 4 * build))
    local inside = clamp((reach - h) / 0.25 + (tendril - 0.5) * 1.6, 0, 1)
    local k = inside * (0.35 + 0.65 * build) * (0.75 + 0.6 * beat)
    r, g, b = mix_rgb(r, g, b, sr, sg, sb, clamp(k, 0, 1))
    -- The edge of the climbing shadows and the floor flare up on every beat.
    local rim = math.exp(-((h - reach) * 7) ^ 2) * beat * 0.8
    local floor_glow = build * clamp((ly - 0.55) * 2.2, 0, 1) * (0.35 + 0.65 * beat)
    r, g, b = mix_rgb(r, g, b, cr, cg, cb, clamp(rim + floor_glow * 0.7, 0, 1))
  end

  -- The rise: flames below the sweeping front, and a blinding edge on the front itself.
  if front > 0 and (burst > 0 or front < 1) then
    local streak = fbm(x * 14, ly * 2 + t_now * 5)
    local below = clamp((front * 1.15 - h) * 8, 0, 1)
    local heat = below * (burst * (0.65 + 0.6 * ly) + (streak - 0.5) * 1.3 * burst) * params.power
    heat = clamp(heat, 0, 1.3)
    if heat < 0.55 then
      r, g, b = mix_rgb(r, g, b, sr, sg, sb, heat / 0.55)
    else
      r, g, b = mix_rgb(sr, sg, sb, cr, cg, cb, clamp((heat - 0.55) / 0.75, 0, 1))
    end
    if front < 1 then
      local edge = math.exp(-((h - front * 1.15) * 9) ^ 2)
      r, g, b = mix_rgb(r, g, b, cr, cg, cb, clamp(edge * params.power, 0, 1))
    end
  end

  -- After the flames: the bottom keeps smouldering.
  if after > 0 then
    local ember = fbm(x * 9, t_now * 1.5) * clamp((ly - 0.5) * 2, 0, 1)
    r, g, b = mix_rgb(r, g, b, sr, sg, sb, clamp(after * ember * 1.4, 0, 1))
  end

  for _, e in ipairs(sparks) do
    local d = ((x - e.x) * 28) ^ 2 + ((ly - e.y) * 14) ^ 2
    r, g, b = mix_rgb(r, g, b, cr, cg, cb, clamp(math.exp(-d) * e.k, 0, 1))
  end

  -- Eyes in the dark: two blue points side by side.
  local er, eg, eb = color(params.glow)
  for _, w in ipairs(watchers) do
    local dy = (ly - w.y) * 9
    local e = math.exp(-((x - w.x) * 26) ^ 2 - dy * dy) + math.exp(-((x - w.x - 0.065) * 26) ^ 2 - dy * dy)
    r, g, b = mix_rgb(r, g, b, er, eg, eb, clamp(e * w.k * 1.2, 0, 1))
  end

  local k = params.brightness * 1.25
  return clamp(r * k, 0, 1), clamp(g * k, 0, 1), clamp(b * k, 0, 1)
end
