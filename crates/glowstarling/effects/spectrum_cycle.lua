-- Every LED shows the same color, slowly cycling through the rainbow.
effect = { name = "Spectrum Cycle", uniform = true, fps = 15, params = { speed = 1.0, saturation = 1.0 } }

local r, g, b

function frame(t)
  r, g, b = hsv(t * 0.05 * params.speed, params.saturation, 1)
end

function pixel()
  return r, g, b
end
