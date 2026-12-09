-- Your setup takes on the colors of your screen, like a TV backlight: each LED
-- shows the part of the screen at the same place on the layout canvas.
effect = { name = "Screen Ambience", params = { saturation = 1.3, min = 0.0 } }

function pixel(x, y)
  local r, g, b = screen.color(x, y)
  -- A little extra color: screens are mostly greyish, LEDs look best saturated.
  local m = (r + g + b) / 3
  local s = params.saturation
  r, g, b = m + (r - m) * s, m + (g - m) * s, m + (b - m) * s
  local lo = params.min
  return math.max(clamp(r, 0, 1), lo), math.max(clamp(g, 0, 1), lo), math.max(clamp(b, 0, 1), lo)
end
