-- A golden power-up aura: bright flames streaming upward, surging every few seconds,
-- with blue-white electricity crackling through it (turn sparks to 0 for a calmer aura).
effect = {
  name = "Super Saiyan",
  params = { speed = 1.0, power = 1.0, sparks = 0.5, aura = "#ffc400", core = "#fff4b0", electric = "#9fd4ff" },
}

local t_now, charge, bolts = 0, 1, {}
function frame(t)
  t_now = t * params.speed
  -- Breathing with the effort, plus a big surge every 6 seconds that fades out.
  local surge = math.max(0, 1 - (t_now % 6) / 1.2) ^ 2
  charge = (0.75 + 0.15 * pulse(t_now, 1.4) + 0.5 * surge) * params.power
  -- Every twentieth of a second may throw a short-lived crackle of electricity
  -- (about 6 a second at sparks = 0.5).
  bolts = {}
  local slot = math.floor(t_now * 20)
  for s = slot - 6, slot do
    if hash(s * 5.31) < params.sparks * 0.6 then
      local age = t_now - s / 20
      local flick = (math.floor(age * 40) % 2 == 0) and 1 or 0.4
      bolts[#bolts + 1] = { x = hash(s * 2.77), seed = s, k = math.max(0, 1 - age / 0.3) * flick }
    end
  end
end

function pixel(x, y, lx, ly)
  -- Thin streaks racing upward: stretched noise rising fast, like an aura's flames.
  local streak = fbm(x * 16, ly * 2.2 + t_now * 3.5)
  local rise = clamp(1 - (1 - ly) / math.max(charge, 0.1), 0, 1)
  local heat = clamp(0.25 * charge + rise * 0.7 + (streak - 0.5) * 1.4 * (0.5 + rise), 0, 1.2)

  local ar, ag, ab = color(params.aura)
  local cr, cg, cb = color(params.core)
  local r, g, b
  if heat < 0.6 then
    local k = heat / 0.6
    r, g, b = ar * k, ag * k * k, ab * k
  else
    r, g, b = mix_rgb(ar, ag, ab, cr, cg, cb, clamp((heat - 0.6) / 0.6, 0, 1))
  end

  -- Electricity: jagged vertical arcs zigzagging through the aura.
  local er, eg, eb = color(params.electric)
  for _, bolt in ipairs(bolts) do
    local path = bolt.x + (noise(ly * 7, bolt.seed) - 0.5) * 0.12
    local near = math.exp(-((x - path) * 70) ^ 2) + 0.15 * math.exp(-((x - path) * 12) ^ 2)
    r, g, b = mix_rgb(r, g, b, er, eg, eb, clamp(near * bolt.k, 0, 1))
  end
  return r, g, b
end
