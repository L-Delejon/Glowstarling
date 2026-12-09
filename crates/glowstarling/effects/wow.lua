-- World of Warcraft integration. Needs the Glowstarling addon in the game.
--
-- style = "auto": keyboards show health (top half) and power (bottom half) as
--                 bars; every other device glows in your class color.
-- style = "bars" or "ambient" forces one look on every device using this effect.
--
-- On top of that: combat tints everything red, low health pulses deep red (faster
-- as health drops), death goes grey, a level-up sends a gold sweep across the
-- setup, and DBM/BigWigs warnings flash orange. A proc (Clearcasting, Nightfall,
-- ...) sparkles, a long buff wearing off gives two soft blue pulses, a ready
-- check blinks yellow, and a hostile target below the execute line (20% by
-- default) makes the setup throb orange.
--
-- Spells get a look by kind, which the addon tells from the spell's name:
--   fire (Immolate, Incinerate, ...)   flickering flames while casting, a fiery flash
--   shadow (Shadow Bolt, Corruption)   swirling violet while casting, a ring pulling in
--   drain (Drain Life, Drain Soul)     green and red life streaming into the middle
--   fel (summons, Hand of Gul'dan)     fel green with bubbling sparks, a green ring
--   chaos (Chaos Bolt)                 magenta crackling harder as the cast fills, a white-hot flash
--   lightning (Lightning Bolt)         blue crackling arcs while casting, a strobe flash
--   blood (bleeds, Blood DK)           a crimson heartbeat, a red ring
--   plague (Unholy DK, poisons)        sickly green-yellow bubbling, a green ring
--   water (Mistweaver, Resto Shaman)   teal waves flowing outwards, a teal ring
--   physical (melee, shots)            a quick light slash across the setup
--   frost, arcane, nature, holy        a charge filling left to right in their color, a ring
-- Other spells use your class color the same way.
effect = {
  name = "World of Warcraft",
  params = {
    style = "auto",
    ambient = 0.8,         -- brightness of the class-color glow
    low_health = 0.35,     -- start the warning pulse below this health fraction
    low_health_color = "#ff0000",
    spell_effects = true,  -- cast charge-up and spell bursts
    execute = 0.2,         -- throb while a hostile target is below this health (0 = off)
    events = true,         -- procs, faded buffs and ready checks
    idle_color = "#1e3a8a" -- shown while WoW isn't in front
  },
}

local game, t_now = false, 0
local br, bg, bb = 0, 0, 0     -- base color this frame
local danger = 0               -- 0..1 share of the low-health color
local beat = 0                 -- 0..1 low-health pulse
local cast, cast_age = 0, nil
local spell, landed            -- styles of the spell being cast and the last one that went off
local ev, ev_age
local execute = 0              -- 0..1 strength of the execute throb

local SPELL_COLORS = {
  fire = { 1, 0.32, 0 }, shadow = { 0.45, 0, 1 }, drain = { 0.25, 1, 0.1 }, fel = { 0.35, 1, 0 },
  chaos = { 0.85, 0, 1 }, frost = { 0.2, 0.7, 1 }, arcane = { 1, 0.3, 1 }, nature = { 0.2, 1, 0.3 },
  holy = { 1, 0.8, 0.25 }, physical = { 0.85, 0.9, 1 }, lightning = { 0.25, 0.45, 1 },
  blood = { 0.85, 0, 0.05 }, plague = { 0.6, 1, 0.05 }, water = { 0, 0.6, 1 },
}

local function spell_color(style)
  local c = SPELL_COLORS[style]
  if c then return c[1], c[2], c[3] end
  return wow.class_r, wow.class_g, wow.class_b
end

local function hash(n)
  return (math.sin(n) * 43758.5453) % 1
end

-- 0..1 per LED, changing smoothly about 14 times a second: flames and sparks.
local function flicker(x, y, t, rate)
  rate = rate or 14
  local seed = math.floor(x * 53) + math.floor(y * 97) * 131
  local f = t * rate
  local i = math.floor(f)
  return mix(hash(seed + i * 7.13), hash(seed + (i + 1) * 7.13), f - i)
end

function frame(t)
  t_now = t
  game = wow.active
  if not game then
    local k = mix(0.15, 0.45, pulse(t, 6))
    local r, g, b = color(params.idle_color)
    br, bg, bb = r * k, g * k, b * k
    return
  end

  if wow.dead then
    br, bg, bb = 0.12, 0.12, 0.12
  else
    local r, g, b = wow.class_r, wow.class_g, wow.class_b
    local k = params.ambient
    if wow.in_combat then
      r, g, b = mix_rgb(r, g, b, 1, 0, 0, 0.6)
      k = clamp(k * mix(0.7, 1.15, pulse(t, 1.2)), 0, 1)
    end
    br, bg, bb = r * k, g * k, b * k
  end

  -- Low health takes over the lights in strong red, pulsing between dim and full.
  danger = 0
  local lim = params.low_health
  if not wow.dead and lim > 0 and wow.health < lim then
    local urgency = 1 - wow.health / lim
    danger = mix(0.8, 1, urgency)
    beat = mix(0.3, 1, pulse(t, mix(1.2, 0.35, urgency)))
  end

  cast, cast_age, spell, landed = 0, nil, nil, nil
  if params.spell_effects and not wow.dead then
    if wow.casting or wow.channeling then
      cast = math.max(wow.cast, 0.01) -- a cast just started still shows
      spell = wow.spell
    end
    cast_age = wow.cast_age
    landed = wow.landed
  end

  ev, ev_age = wow.event, wow.event_age

  execute = 0
  local th = wow.target_health
  if params.execute > 0 and not wow.dead and wow.has_target and wow.target_hostile and th > 0 and th < params.execute then
    execute = pulse(t, 0.5) ^ 2
  end
end

-- Health on the top rows of the keys, power on the bottom rows. Positions are
-- inside the key grid (zx, zy), so an underglow or logo zone doesn't squeeze the
-- keys into one bar; a line of LEDs (underglow, zy 0.5) shows health.
local function bars(zx, zy, r, g, b)
  if zy <= 0.5 then
    if zx <= wow.health then
      return mix_rgb(1, 0, 0, 0, 1, 0, smoothstep(0.2, 0.8, wow.health))
    end
  elseif zx <= wow.power then
    return wow.power_r, wow.power_g, wow.power_b
  end
  return r * 0.25, g * 0.25, b * 0.25
end

-- While casting: the look of the spell's kind, growing with the cast.
local function charge(x, y, r, g, b)
  local c, t = cast, t_now
  local sr, sg, sb = spell_color(spell)
  -- These replace the glow outright, so your class color doesn't tint them.
  if spell == "fire" then
    -- Flames: deep red to orange, flickering, brighter low down and as the cast fills.
    local f = flicker(x, y, t)
    local fr, fg, fb = mix_rgb(1, 0.06, 0, 1, 0.45, 0, f)
    local k = mix(0.6, 1, c) * mix(0.55, 1, f) * mix(0.75, 1, 1 - y)
    return fr * k, fg * k, fb * k
  elseif spell == "shadow" then
    local v = 0.5 + 0.5 * math.sin((x * 1.3 + y) * 10 - t * 5 + math.sin(t * 2 + y * 6))
    local k = mix(0.25, 1, v) * mix(0.6, 1, c)
    return sr * k, sg * k, sb * k
  elseif spell == "drain" then
    -- Life streaming in from both sides: green waves with bright crests.
    local v = 0.5 + 0.5 * math.sin(math.abs(x - 0.5) * 18 + t * 9)
    local k = mix(0.3, 1, v)
    local dr, dg, db = mix_rgb(0.05, 1, 0.1, 0.35, 1, 0.25, v * v)
    return dr * k, dg * k, db * k
  elseif spell == "fel" or spell == "plague" then
    local k = mix(0.45, 0.9, c)
    if flicker(x, y, t, 12) > 0.85 then return mix(sr, 1, 0.4), 1, mix(sb, 1, 0.4) end
    return sr * k, sg * k, sb * k
  elseif spell == "lightning" then
    if flicker(x, y, t, 25) > 1 - mix(0.15, 0.4, c) then return 0.75, 0.85, 1 end
    local k = mix(0.3, 0.8, c) * mix(0.6, 1, flicker(x, y, t, 8))
    return sr * k, sg * k, sb * k
  elseif spell == "blood" then
    local beat = pulse(t, 0.8) ^ 3
    local k = mix(0.35, 1, beat) * mix(0.7, 1, c)
    return sr * k, sg * k, sb * k
  elseif spell == "water" then
    -- Waves flowing out from the middle.
    local v = 0.5 + 0.5 * math.sin(math.abs(x - 0.5) * 16 - t * 6)
    local wr, wg, wb = mix_rgb(sr, sg, sb, 0.4, 0.9, 1, v * v)
    local k = mix(0.35, 1, v)
    return wr * k, wg * k, wb * k
  elseif spell == "chaos" then
    if flicker(x, y, t, 20) > 1 - 0.3 * c then return 1, 0.85, 1 end
    local k = mix(0.4, 1, c)
    return sr * k, sg * k, sb * k
  end
  -- Other spells: the filled part glows in the spell color, brighter than the rest,
  -- which dims so the charge stands out; a white-hot edge at the front.
  if x <= c then
    local hr, hg, hb = mix_rgb(sr, sg, sb, 1, 1, 1, 0.3)
    r, g, b = mix_rgb(r, g, b, hr, hg, hb, mix(0.5, 0.9, c))
  else
    r, g, b = r * 0.5, g * 0.5, b * 0.5
  end
  local edge = clamp(1 - math.abs(x - c) * 10, 0, 1)
  if edge > 0 then
    r, g, b = mix_rgb(r, g, b, mix(sr, 1, 0.3), mix(sg, 1, 0.3), mix(sb, 1, 0.3), edge)
  end
  return r, g, b
end

-- A spell went off: the look of its kind, for a moment.
local function burst(x, y, r, g, b)
  local a = cast_age
  local sr, sg, sb = spell_color(landed)
  local d = math.sqrt((x - 0.5) ^ 2 + (y - 0.5) ^ 2)
  if landed == "fire" then
    if a >= 0.7 then return r, g, b end
    local k = (1 - a / 0.7) ^ 1.5 * mix(0.7, 1, flicker(x, y, t_now))
    return mix_rgb(r, g, b, sr, sg, sb, k)
  elseif landed == "chaos" then
    if a >= 0.8 then return r, g, b end
    local hot = clamp(1 - a / 0.15, 0, 1)
    local cr2, cg2, cb2 = mix_rgb(sr, sg, sb, 1, 0.9, 1, hot)
    return mix_rgb(r, g, b, cr2, cg2, cb2, (1 - a / 0.8) ^ 1.2)
  elseif landed == "drain" then
    return r, g, b -- the channel itself shows
  elseif landed == "lightning" then
    if a >= 0.35 or math.floor(a * 20) % 3 ~= 0 then return r, g, b end
    return 0.75, 0.85, 1
  elseif landed == "physical" then
    -- A quick, light diagonal slash: melee uses this every global cooldown.
    if a >= 0.35 then return r, g, b end
    local front = a / 0.35 * 1.8 - 0.3
    local k = clamp(1 - math.abs(x + y * 0.5 - front) * 3, 0, 1) * (1 - a / 0.35) * 0.7
    return mix_rgb(r, g, b, sr, sg, sb, k)
  end
  if a >= 0.6 then return r, g, b end
  -- Shadow pulls in from the edges; everything else rushes out from the middle.
  local radius = landed == "shadow" and 0.8 * (1 - a / 0.6) or a / 0.6 * 0.8
  local k = clamp(1 - math.abs(d - radius) * 3, 0, 1) * math.sqrt(1 - a / 0.6)
  return mix_rgb(r, g, b, sr, sg, sb, k)
end

function pixel(x, y, lx, ly, zx, zy)
  local r, g, b = br, bg, bb
  if not game then return r, g, b end

  local style = params.style
  if style == "auto" then
    style = device_type == "keyboard" and "bars" or "ambient"
  end
  if style == "bars" and not wow.dead then
    r, g, b = bars(zx or lx, zy or ly, r, g, b)
  end

  if cast > 0 then r, g, b = charge(x, y, r, g, b) end
  if cast_age then r, g, b = burst(x, y, r, g, b) end

  if danger > 0 then
    local hr, hg, hb = color(params.low_health_color)
    r, g, b = mix_rgb(r, g, b, hr * beat, hg * beat, hb * beat, danger)
  end

  if execute > 0 then
    r, g, b = mix_rgb(r, g, b, 1, 0.35, 0, execute * 0.45)
  end

  if not params.events and (ev == "proc" or ev == "buff_faded" or ev == "ready_check") then
    -- turned off
  elseif ev == "proc" and ev_age < 0.8 then
    -- Bright sparks all over, fading fast.
    if flicker(x, y, t_now, 30) > mix(0.55, 1, ev_age / 0.8) then
      r, g, b = mix_rgb(r, g, b, 1, 1, 0.85, 0.9)
    end
  elseif ev == "buff_faded" and ev_age < 1.6 then
    local k = math.sin(ev_age / 0.8 * math.pi) ^ 2 * 0.5
    r, g, b = mix_rgb(r, g, b, 0.45, 0.6, 1, k)
  elseif ev == "ready_check" and ev_age < 3 then
    if math.floor(ev_age * 2) % 2 == 0 then
      r, g, b = mix_rgb(r, g, b, 1, 0.85, 0.1, 0.85)
    end
  elseif ev == "level_up" and ev_age < 2.5 then
    local front = ev_age / 1.5
    local k = clamp(1 - math.abs(x - front) * 4, 0, 1) * (1 - ev_age / 2.5)
    r, g, b = mix_rgb(r, g, b, 1, 0.78, 0.1, k)
  elseif ev == "death" and ev_age < 3 then
    r, g, b = mix_rgb(r, g, b, 0.6, 0, 0, 1 - ev_age / 3)
  elseif ev == "alert" and ev_age < 1.2 then
    if math.floor(ev_age * 5) % 2 == 0 then
      r, g, b = mix_rgb(r, g, b, 1, 0.45, 0, 0.9)
    end
  end
  return r, g, b
end
