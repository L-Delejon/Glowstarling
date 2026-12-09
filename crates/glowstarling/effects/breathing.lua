-- One color fading in and out.
effect = { name = "Breathing", uniform = true, params = { color = "#00a2ff", speed = 1.0, min = 0.05 } }

local r, g, b

function frame(t)
  local period = 4 / math.max(params.speed, 0.05)
  local k = mix(params.min, 1, smoothstep(0, 1, pulse(t, period)))
  r, g, b = color(params.color)
  r, g, b = r * k, g * k, b * k
end

function pixel()
  return r, g, b
end
