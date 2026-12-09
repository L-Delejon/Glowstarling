-- Stars twinkling on and off at random all over your setup.
effect = {
  name = "Starry Night",
  params = { background = "#020414", star_color = "#ffffff", colorful = true, density = 0.12, speed = 1.0 },
}

local t_now = 0
function frame(t) t_now = t * params.speed * 0.6 end

function pixel(x, y, lx, ly)
  local br, bg, bb = color(params.background)
  local seed = hash2(x * 97 + lx * 13, y * 89 + ly * 7)
  -- Each LED takes its turn as a star: a new chance every cycle, at its own pace.
  local phase = t_now * mix(0.6, 1.4, seed) + seed * 10
  local cycle = math.floor(phase)
  if hash(seed * 1000 + cycle) > params.density then return br, bg, bb end
  local k = math.sin((phase - cycle) * math.pi) ^ 2
  local r, g, b
  if params.colorful then
    r, g, b = hsv(hash(seed * 77 + cycle), 0.35, 1)
  else
    r, g, b = color(params.star_color)
  end
  return mix_rgb(br, bg, bb, r, g, b, k)
end
