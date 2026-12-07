-- Helpers available to every effect. Runs before the effect script.

-- Close the base-library functions that can read files or load bytecode.
dofile, loadfile, load, loadstring = nil, nil, nil, nil

local floor, abs, sin, pi = math.floor, math.abs, math.sin, math.pi

function clamp(v, lo, hi)
  if v < lo then return lo elseif v > hi then return hi end
  return v
end

function mix(a, b, t)
  return a + (b - a) * t
end

function mix_rgb(r1, g1, b1, r2, g2, b2, t)
  return r1 + (r2 - r1) * t, g1 + (g2 - g1) * t, b1 + (b2 - b1) * t
end

function smoothstep(e0, e1, x)
  local t = clamp((x - e0) / (e1 - e0), 0, 1)
  return t * t * (3 - 2 * t)
end

-- 0..1 sine pulse with the given period in seconds.
function pulse(t, period)
  return 0.5 + 0.5 * sin(t * 2 * pi / period)
end

-- Hue, saturation, value in 0..1 to r, g, b in 0..1. Hue wraps.
function hsv(h, s, v)
  h = (h % 1) * 6
  local i = floor(h)
  local f = h - i
  local p, q, t = v * (1 - s), v * (1 - s * f), v * (1 - s * (1 - f))
  if i == 0 then return v, t, p
  elseif i == 1 then return q, v, p
  elseif i == 2 then return p, v, t
  elseif i == 3 then return p, q, v
  elseif i == 4 then return t, p, v
  else return v, p, q end
end

local color_cache = {}

-- "#rrggbb" (or "rrggbb") to r, g, b in 0..1. Unknown text gives white.
function color(hex)
  local c = color_cache[hex]
  if not c then
    local h = tostring(hex):gsub("^#", "")
    local r, g, b = tonumber(h:sub(1, 2), 16), tonumber(h:sub(3, 4), 16), tonumber(h:sub(5, 6), 16)
    if not (r and g and b) or #h ~= 6 then r, g, b = 255, 255, 255 end
    c = { r / 255, g / 255, b / 255 }
    color_cache[hex] = c
  end
  return c[1], c[2], c[3]
end
