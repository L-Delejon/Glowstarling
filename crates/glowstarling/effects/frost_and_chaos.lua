-- Frost & Chaos. Ice on the left, fire on the right: frost crystals glint and spread from one
-- side while chained blades swing burning arcs on the other, and where they meet the line
-- hisses with steam. Every so often a rage meter fills from the bottom and floods it all red.
effect = {
  name = "Frost & Chaos",
  params = {
    speed = 1.0, brightness = 1.0, rage = 14,
    frost = "#7fd8ff", ice = "#0a2a55", fire = "#ff5a00", ember = "#3a0800", fury = "#ff1010",
  },
}

local t_now, split, fill, flood, chains = 0, 0.5, 0, 0, {}

function frame(t)
  t_now = t * params.speed
  -- The two sides push each other back and forth.
  split = 0.5 + 0.12 * math.sin(t_now * 0.45) + 0.04 * math.sin(t_now * 1.7)

  -- Two chains hanging from the right edge, swinging in wide arcs.
  chains = {}
  for i = 1, 2 do
    local a = math.pi + (i == 1 and 1 or -1) * (0.25 + 0.75 * (0.5 + 0.5 * math.sin(t_now * 1.9 + i * 2.1)))
    chains[i] = { px = 1.02, py = 0.5, dx = math.cos(a), dy = math.sin(a), len = 0.55 + 0.1 * math.sin(t_now * 1.3 + i) }
  end

  -- The rage: two seconds filling up, two seconds of red, a second fading back.
  local c = math.max(params.rage, 6)
  local p = t_now % c
  local s = p - (c - 5)
  if s < 0 then
    fill, flood = 0, 0
  elseif s < 2 then
    fill, flood = s / 2, 0
  elseif s < 4 then
    fill, flood = 1, 1
  else
    fill, flood = 1 - (s - 4), 1 - (s - 4)
  end
end

local function frost(x, ly)
  local fr, fg, fb = color(params.frost)
  local ir, ig, ib = color(params.ice)
  -- Facets: sharp ridges in two crossing noise fields, thicker toward the left edge.
  local a = math.abs(noise(x * 16, ly * 5) - 0.5)
  local b2 = math.abs(noise(x * 9 + 7, ly * 8 + 3) - 0.5)
  local facet = math.exp(-(math.min(a, b2) * 18) ^ 2)
  local depth = clamp(1 - x / math.max(split, 0.05), 0, 1)
  local k = 0.12 + 0.88 * facet * (0.45 + 0.55 * depth)
  -- A glint running over the crystals.
  local glint = hash2(math.floor(x * 40), math.floor(ly * 9) + math.floor(t_now * 6) * 0.37) > 0.96 and 0.8 or 0
  local r, g, b = mix_rgb(ir, ig, ib, fr, fg, fb, clamp(k, 0, 1))
  return mix_rgb(r, g, b, 1, 1, 1, glint * facet)
end

local function chaos(x, ly)
  local fr, fg, fb = color(params.fire)
  local er, eg, eb = color(params.ember)
  local heat = fbm(x * 6, ly * 2.5 + t_now * 2.2)
  local r, g, b = mix_rgb(er, eg, eb, fr, fg, fb, clamp((heat - 0.25) * 1.3, 0, 1))
  -- The chains: dashed links along a line from the pivot, with a hot blade at the end.
  for _, ch in ipairs(chains) do
    local vx, vy = (x - ch.px) * ASPECT, ly - ch.py
    local along = vx * ch.dx + vy * ch.dy
    local across = math.abs(vx * ch.dy - vy * ch.dx)
    if along > 0 and along < ch.len then
      local link = 0.55 + 0.45 * math.cos(along * 40)
      local k = math.exp(-(across / 0.08) ^ 2) * link
      r, g, b = mix_rgb(r, g, b, 1, 0.75, 0.3, clamp(k, 0, 1))
    end
    local bx, by = along - ch.len, across
    local blade = math.exp(-((bx / 0.14) ^ 2 + (by / 0.1) ^ 2))
    r, g, b = mix_rgb(r, g, b, 1, 0.9, 0.6, clamp(blade, 0, 1))
  end
  return r, g, b
end

function pixel(x, y, lx, ly)
  local edge = split + 0.05 * (noise(ly * 4, t_now * 1.5) - 0.5)
  local side = clamp((x - edge) / 0.03 + 0.5, 0, 1)
  local r, g, b
  if side <= 0 then
    r, g, b = frost(x, ly)
  elseif side >= 1 then
    r, g, b = chaos(x, ly)
  else
    local ar, ag, ab = frost(x, ly)
    local br, bg, bb = chaos(x, ly)
    r, g, b = mix_rgb(ar, ag, ab, br, bg, bb, side)
  end
  -- Steam where they clash.
  local steam = math.exp(-((x - edge) / 0.03) ^ 2) * (0.5 + 0.5 * noise(ly * 10, t_now * 8))
  r, g, b = mix_rgb(r, g, b, 1, 1, 1, clamp(steam * 0.8, 0, 1))

  -- Rage: red climbs from the bottom, then floods everything with a heavy pulse.
  local rr, rg, rb = color(params.fury)
  if fill > 0 then
    local below = clamp(((1 - ly) - (1 - fill) * 1.1 + 0.1) * 10, 0, 1)
    r, g, b = mix_rgb(r, g, b, rr, rg, rb, below * 0.7 * (1 - flood))
  end
  if flood > 0 then
    local throb = 0.7 + 0.3 * math.sin(t_now * 9)
    r, g, b = mix_rgb(r, g, b, rr * throb, rg * throb, rb * throb, clamp(flood, 0, 1) * 0.9)
  end

  local k = params.brightness
  return clamp(r * k, 0, 1), clamp(g * k, 0, 1), clamp(b * k, 0, 1)
end
