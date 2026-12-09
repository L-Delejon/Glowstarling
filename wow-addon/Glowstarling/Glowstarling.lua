-- Glowstarling: shows a small 100x12 pixel strip in the bottom-right corner that the
-- Glowstarling app reads to light your keyboard, fans and strips. It is dark grey on
-- black so it hardly shows; /glowstarling bright makes it white if reading fails.
--
-- The strip is drawn turned 180 degrees, so its first bit sits in the window's
-- corner; the app turns it back. Layout as read (physical pixels from that corner;
-- keep in sync with crates/glowstarling/src/wow.rs):
--   rows 0-1  50 bits, 2 px wide each, dark = 0 / light = 1, most significant first:
--             sync 0xB2, flags, class id, power type, frame counter,
--             event id (4 bits), event sequence (4 bits), end bits 1 0
--   rows 2-3  health bar (100 px)
--   rows 4-5  power bar
--   rows 6-7  target health bar
--   rows 8-9  cast or channel progress bar
--   rows 10-11 16 more bits: marker 1001, style of the spell being cast (4 bits),
--             style of the last spell that went off (4 bits), spell sequence
--             (4 bits, steps each time a spell goes off); see Spells.lua
--
-- The addon only reads the game state any addon can see, and never sends data
-- anywhere. Bars use the game's own status bars, so they work even where health
-- values are display-only for addons.

local STRIP_W, STRIP_H, ROW, BIT_W, BITS, BAR_W = 100, 12, 2, 2, 50, 100
local MORE_BITS = 16 -- in row 5, numbered after the first BITS
local SYNC = 0xB2
local UPDATE_INTERVAL = 1 / 30
local DIM = 0.25 -- light level of the strip unless /glowstarling bright

-- Spells that go off have their own sequence (row 5), so a cast in the same
-- frame never hides one of these.
local EVENT_LEVEL_UP, EVENT_DEATH, EVENT_ALERT = 1, 2, 3
local EVENT_PROC, EVENT_BUFF_FADED, EVENT_READY_CHECK = 5, 6, 7

-- Buffs that mean "use me now". Classic and later names; the app flashes for these.
local PROCS = {}
for name in ([[clearcasting, shadow trance, nightfall, backlash, molten core, flurry, enrage,
  holy strength, vengeance, quick shots, surge of light, hot streak, brain freeze,
  fingers of frost, sudden death, the art of war, art of war, lock and load, maelstrom weapon,
  lava surge, eclipse (solar), eclipse (lunar), omen of clarity, blood surge, killing machine,
  rime, decimation, empowered imp, missile barrage, impact, infusion of light, daybreak]]):gmatch("[^,]+") do
  PROCS[name:match("^%s*(.-)%s*$")] = true
end

-- Buffs lasting at least this long count as "long buffs": when one of them wears
-- off while you're alive, the lights let you know.
local LONG_BUFF = 300

GlowstarlingDB = GlowstarlingDB or {}

local function lightLevel()
  return GlowstarlingDB.bright and 1 or DIM
end

-- No parent, so the strip stays visible when the interface is hidden (Alt+Z).
local strip = CreateFrame("Frame", "GlowstarlingStrip", nil)
strip:SetFrameStrata("TOOLTIP")
strip:SetFrameLevel(9000)
strip:SetSize(STRIP_W, STRIP_H)
strip:SetPoint("BOTTOMRIGHT", UIParent, "BOTTOMRIGHT", 0, 0)

local bg = strip:CreateTexture(nil, "BACKGROUND")
bg:SetAllPoints()
bg:SetColorTexture(0, 0, 0, 1)

-- One texture per bit, counted from the corner leftwards; redrawn only on change.
local bitTex, bitVal = {}, {}
for i = 0, BITS + MORE_BITS - 1 do
  local t = strip:CreateTexture(nil, "ARTWORK")
  t:SetSize(BIT_W, ROW)
  if i < BITS then
    t:SetPoint("BOTTOMRIGHT", strip, "BOTTOMRIGHT", -i * BIT_W, 0)
  else
    t:SetPoint("BOTTOMRIGHT", strip, "BOTTOMRIGHT", -(i - BITS) * BIT_W, 5 * ROW)
  end
  t:SetColorTexture(0, 0, 0, 1)
  bitTex[i], bitVal[i] = t, false
end

local function paintBit(i)
  local c = bitVal[i] and lightLevel() or 0
  bitTex[i]:SetColorTexture(c, c, c, 1)
end

local function setBit(i, on)
  if bitVal[i] ~= on then
    bitVal[i] = on
    paintBit(i)
  end
end

-- Writes `value` into `len` bits starting at bit `start`, most significant first.
local function setField(start, len, value)
  value = value or 0
  for i = len - 1, 0, -1 do
    setBit(start + (len - 1 - i), math.floor(value / 2 ^ i) % 2 == 1)
  end
end

-- Bars fill from the corner leftwards, rows counted upwards from the bottom.
local bars = {}
local function makeBar(row)
  local bar = CreateFrame("StatusBar", nil, strip)
  bar:SetSize(BAR_W, ROW)
  bar:SetPoint("BOTTOMRIGHT", strip, "BOTTOMRIGHT", 0, row * ROW)
  bar:SetStatusBarTexture("Interface\\Buttons\\WHITE8X8")
  bar:SetReverseFill(true)
  bar:SetMinMaxValues(0, 1)
  bar:SetValue(0)
  bars[#bars + 1] = bar
  return bar
end

local healthBar, powerBar, targetBar, castBar = makeBar(1), makeBar(2), makeBar(3), makeBar(4)

local function applyLevel()
  local c = lightLevel()
  for _, bar in ipairs(bars) do bar:SetStatusBarColor(c, c, c, 1) end
  for i = 0, BITS + MORE_BITS - 1 do paintBit(i) end
end
applyLevel()

-- The screen's height in physical pixels, or nil.
local function physicalHeight()
  if GetPhysicalScreenSize then
    -- Keep this a plain call: `a and f()` would keep only the first return value.
    local _, height = GetPhysicalScreenSize()
    if height and height > 0 then return height end
  end
  for _, cvar in ipairs({ "gxFullscreenResolution", "gxWindowedResolution" }) do
    local value = GetCVar and GetCVar(cvar)
    local height = value and tonumber(value:match("^%d+x(%d+)$"))
    if height and height > 0 then return height end
  end
end

-- Size the strip so one unit is one physical pixel, whatever the UI scale.
local function applyScale()
  local height = physicalHeight()
  if height then strip:SetScale(768 / height) end
end

-- Calls fn safely; anything the game refuses to share counts as false. The test
-- runs inside pcall too: a value the game keeps secret errors when tested.
local function flag(fn, ...)
  if not fn then return false end
  local args = { ... }
  local ok, v = pcall(function() return fn(unpack(args)) and true or false end)
  return ok and v or false
end

-- Style id for a spell name (kinds and lists are in Spells.lua), 0 if none fits.
-- The second value is true when only the class default gave the style.
local function styleOf(name)
  local ok, id, guessed = pcall(function()
    local class = select(2, UnitClass("player"))
    local kind, default = GlowstarlingSpells.kind(name, class)
    return kind and GlowstarlingSpells.STYLES[kind] or 0, default
  end)
  if not ok then return 0, false end
  return id, guessed
end

local function spellName(spellId)
  local ok, name = pcall(function()
    if C_Spell and C_Spell.GetSpellInfo then
      local info = C_Spell.GetSpellInfo(spellId)
      return info and info.name
    end
    return GetSpellInfo and GetSpellInfo(spellId)
  end)
  return ok and name or nil
end

-- Combat from the game's combat events: addons always get those.
local inCombat = false

local function setBar(bar, cur, max)
  -- Values may be display-only on some game versions: pass them straight to the bar.
  local ok = pcall(bar.SetMinMaxValues, bar, 0, max or 1)
  if ok then pcall(bar.SetValue, bar, cur or 0) end
end

local counter, eventId, eventSeq, spellSeq = 0, 0, 0, 0

-- Cast or channel progress into the cast bar. Times go straight to the bar, as
-- the game may hand addons values they can display but not compute with.
local landedStyle = 0

-- Cast or channel progress into the cast bar; returns the spell's style.
local function updateCast()
  local now = GetTime() * 1000
  for _, info in ipairs({ UnitCastingInfo, UnitChannelInfo }) do
    if info then
      local ok, name, _, _, startMs, endMs = pcall(info, "player")
      if ok and name and startMs and endMs then
        if pcall(castBar.SetMinMaxValues, castBar, startMs, endMs) and pcall(castBar.SetValue, castBar, now) then
          return styleOf(name)
        end
      end
    end
  end
  castBar:SetMinMaxValues(0, 1)
  castBar:SetValue(0)
  return 0
end

local function fire(id)
  eventId = id
  eventSeq = (eventSeq + 1) % 16
end

-- Calls fn(name, duration) for each of the player's buffs. Values the game keeps
-- secret are skipped.
local function eachBuff(fn)
  for i = 1, 40 do
    local ok, name, duration = pcall(function()
      if C_UnitAuras and C_UnitAuras.GetAuraDataByIndex then
        local a = C_UnitAuras.GetAuraDataByIndex("player", i, "HELPFUL")
        if a then return a.name, a.duration end
        return nil
      end
      local n, _, _, _, d = UnitBuff("player", i)
      return n, d
    end)
    if not ok or not name then return end
    pcall(fn, name, duration)
  end
end

-- Buffs seen last time, to notice new procs and long buffs wearing off.
local procsUp, longUp = {}, nil

local function checkBuffs()
  local procs, long = {}, {}
  eachBuff(function(name, duration)
    local key = name:lower()
    if PROCS[key] then procs[key] = true end
    if duration and duration >= LONG_BUFF then long[key] = true end
  end)
  local gained = false
  for key in pairs(procs) do
    if not procsUp[key] then gained = true end
  end
  local faded = false
  -- Dying drops every buff; that's not worth a reminder.
  if longUp and not flag(UnitIsDeadOrGhost, "player") then
    for key in pairs(longUp) do
      if not long[key] then faded = true end
    end
  end
  procsUp, longUp = procs, long
  if gained then fire(EVENT_PROC) elseif faded then fire(EVENT_BUFF_FADED) end
end

local function update()
  local flags = 0
  local function add(bit, on) if on then flags = flags + 2 ^ bit end end
  add(0, inCombat or flag(UnitAffectingCombat, "player"))
  add(1, flag(UnitIsDeadOrGhost, "player"))
  add(2, flag(UnitCastingInfo, "player"))
  add(3, flag(UnitChannelInfo, "player"))
  local hasTarget = flag(UnitExists, "target")
  add(4, hasTarget)
  add(5, hasTarget and flag(UnitCanAttack, "player", "target"))
  add(6, flag(IsResting))
  add(7, flag(IsMounted))

  local classId = select(3, UnitClass("player")) or 0
  local okPower, powerType = pcall(UnitPowerType, "player")
  counter = (counter + 1) % 256

  setField(0, 8, SYNC)
  setField(8, 8, flags)
  setField(16, 8, classId)
  setField(24, 8, okPower and powerType or 0)
  setField(32, 8, counter)
  setField(40, 4, eventId)
  setField(44, 4, eventSeq)
  setBit(48, true)
  setBit(49, false)

  setBar(healthBar, UnitHealth("player"), UnitHealthMax("player"))
  setBar(powerBar, UnitPower("player"), UnitPowerMax("player"))
  if hasTarget then
    setBar(targetBar, UnitHealth("target"), UnitHealthMax("target"))
  else
    setBar(targetBar, 0, 1)
  end
  local castStyle = updateCast()
  setField(BITS, 4, 9) -- marker 1001
  setField(BITS + 4, 4, castStyle)
  setField(BITS + 8, 4, landedStyle)
  setField(BITS + 12, 4, spellSeq)
end

local elapsed = 0
strip:SetScript("OnUpdate", function(_, dt)
  elapsed = elapsed + dt
  if elapsed >= UPDATE_INTERVAL then
    elapsed = 0
    update()
  end
end)

-- Boss-mod warnings become an "alert" event. Both hooks are optional.
local function hookBossMods()
  if DBM and DBM.RegisterCallback then
    pcall(DBM.RegisterCallback, DBM, "DBM_Announce", function() fire(EVENT_ALERT) end)
  end
  if BigWigsLoader and BigWigsLoader.RegisterMessage then
    pcall(BigWigsLoader.RegisterMessage, strip, "BigWigs_Message", function() fire(EVENT_ALERT) end)
  end
end

local events = CreateFrame("Frame")
events:RegisterEvent("PLAYER_LOGIN")
events:RegisterEvent("PLAYER_LEVEL_UP")
events:RegisterEvent("PLAYER_DEAD")
events:RegisterEvent("UI_SCALE_CHANGED")
events:RegisterEvent("DISPLAY_SIZE_CHANGED")
events:RegisterUnitEvent("UNIT_SPELLCAST_SUCCEEDED", "player")
events:RegisterEvent("PLAYER_REGEN_DISABLED")
events:RegisterEvent("PLAYER_REGEN_ENABLED")
events:RegisterUnitEvent("UNIT_AURA", "player")
events:RegisterEvent("READY_CHECK")
events:RegisterEvent("PLAYER_ENTERING_WORLD")
events:SetScript("OnEvent", function(_, event, ...)
  if event == "UNIT_SPELLCAST_SUCCEEDED" then
    local spellId = select(3, ...)
    local name = spellId and spellName(spellId)
    if not name or GlowstarlingSpells.ignored(name) then return end
    local style, guessed = styleOf(name)
    -- Out of combat, only spells the lists know: crafting, mounts or a
    -- Hearthstone shouldn't flash the room.
    local fighting = inCombat or flag(UnitAffectingCombat, "player")
    if not fighting and (style == 0 or guessed) then return end
    landedStyle = style
    spellSeq = (spellSeq + 1) % 16
  elseif event == "UNIT_AURA" then
    checkBuffs()
  elseif event == "READY_CHECK" then
    fire(EVENT_READY_CHECK)
  elseif event == "PLAYER_ENTERING_WORLD" then
    -- Loading screens can drop and restore buffs: start counting afresh.
    longUp = nil
    checkBuffs()
  elseif event == "PLAYER_REGEN_DISABLED" then
    inCombat = true
  elseif event == "PLAYER_REGEN_ENABLED" then
    inCombat = false
  elseif event == "PLAYER_LOGIN" then
    applyScale()
    hookBossMods()
    applyLevel() -- saved settings are loaded by now
    if GlowstarlingDB.hidden then strip:Hide() end
  elseif event == "PLAYER_LEVEL_UP" then
    fire(EVENT_LEVEL_UP)
  elseif event == "PLAYER_DEAD" then
    fire(EVENT_DEATH)
  else
    applyScale()
  end
end)

SLASH_GLOWSTARLING1 = "/glowstarling"
SLASH_GLOWSTARLING2 = "/gls"
SlashCmdList.GLOWSTARLING = function(msg)
  msg = (msg or ""):lower()
  if msg == "hide" then
    GlowstarlingDB.hidden = true
    strip:Hide()
    print("|cff00ccffGlowstarling|r: strip hidden, lighting paused. Type /glowstarling show to resume.")
  elseif msg == "show" then
    GlowstarlingDB.hidden = false
    strip:Show()
    print("|cff00ccffGlowstarling|r: strip shown, lighting active.")
  elseif msg == "bright" or msg == "dim" then
    GlowstarlingDB.bright = msg == "bright"
    applyLevel()
    print("|cff00ccffGlowstarling|r: strip is now " .. (GlowstarlingDB.bright and "white." or "dim."))
  elseif msg == "test" then
    fire(EVENT_LEVEL_UP)
    print("|cff00ccffGlowstarling|r: sent a test level-up effect.")
  else
    print("|cff00ccffGlowstarling|r commands (or /gls): /glowstarling show, hide, dim, bright, test")
  end
end
