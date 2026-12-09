-- Lights move with the sound playing on your PC.
--   style = "spectrum"  bass on the left of the layout, treble on the right, each
--                       part as bright as its notes are loud
--   style = "bars"      the same, as bars rising from the bottom of each device
--   style = "pulse"     the whole setup pulses with the bass, treble flashes on top
effect = {
  name = "Audio Visualizer",
  params = { style = "spectrum", color_low = "#ff0050", color_high = "#00c8ff", sensitivity = 1.0, idle = 0.04 },
}

local BANDS = 16
local lr, lg, lb, hr, hg, hb

function frame()
  lr, lg, lb = color(params.color_low)
  hr, hg, hb = color(params.color_high)
end

-- Loudness of the band under position x (0 = lowest notes, 1 = highest).
local function band_at(x)
  local f = clamp(x, 0, 1) * (BANDS - 1) + 1
  local i = math.floor(f)
  local a, b = audio.bands[i] or 0, audio.bands[math.min(i + 1, BANDS)] or 0
  return clamp(mix(a, b, f - i) * params.sensitivity, 0, 1)
end

function pixel(x, y, lx, ly)
  if params.style == "pulse" then
    local bass = clamp(audio.bass * params.sensitivity, 0, 1) ^ 1.5
    local treble = clamp(audio.treble * params.sensitivity, 0, 1) ^ 2
    local r, g, b = mix_rgb(lr, lg, lb, hr, hg, hb, treble * 0.7)
    local k = math.max(params.idle, bass)
    return r * k, g * k, b * k
  end
  local r, g, b = mix_rgb(lr, lg, lb, hr, hg, hb, x)
  local level = band_at(x)
  local k
  if params.style == "bars" then
    -- Lit up to the level, with a soft edge; ly runs top (0) to bottom (1).
    k = smoothstep(-0.08, 0.08, level - (1 - ly))
  else
    k = level ^ 1.6
  end
  k = math.max(params.idle, k)
  return r * k, g * k, b * k
end
