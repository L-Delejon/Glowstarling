-- Every key you press sends a ripple across your setup from where that key sits
-- on the keyboard. Needs a keyboard placed on the layout canvas.
effect = {
  name = "Typing Ripple",
  params = { color = "#00e1ff", background = "#0a0014", speed = 0.6, width = 0.05, fade = 1.5 },
}

local ASPECT = 16 / 9 -- canvas width over height, so ripples stay round
local rings = {}
local br, bg, bb, cr, cg, cb

function frame()
  br, bg, bb = color(params.background)
  cr, cg, cb = color(params.color)
  rings = {}
  for _, h in ipairs(keys.hits) do
    local fade = 1 - h.age / params.fade
    if fade > 0 then
      rings[#rings + 1] = { x = h.x, y = h.y, radius = h.age * params.speed, fade = fade * fade, age = h.age }
    end
  end
end

function pixel(x, y)
  local k = 0
  local w = math.max(params.width, 0.005)
  for i = 1, #rings do
    local h = rings[i]
    local dx, dy = (x - h.x) * ASPECT, y - h.y
    local d = math.sqrt(dx * dx + dy * dy)
    local e = (d - h.radius) / w
    local ring = math.exp(-e * e) * h.fade
    -- The key itself lights up for a moment.
    local key = d < 0.04 and math.max(0, 1 - h.age * 4) or 0
    k = math.max(k, ring, key)
  end
  return mix_rgb(br, bg, bb, cr, cg, cb, clamp(k, 0, 1))
end
