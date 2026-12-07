-- Glowstarling spell looks: sorts spells into kinds so the lights can tell an
-- Immolate from a Drain Life or a Mortal Strike. Names are WoW Forever's
-- English spell names. Kept apart from Glowstarling.lua so the Glowstarling app's
-- tests can check it without the game.
--
-- To give a spell another look, move its name to another line of its class.

-- Kind ids, shared with the app (SPELL_STYLES in crates/glowstarling/src/wow.rs).
local STYLES = {
  fire = 1, shadow = 2, drain = 3, fel = 4, chaos = 5, frost = 6, arcane = 7, nature = 8, holy = 9,
  physical = 10, lightning = 11, blood = 12, plague = 13, water = 14,
}

-- Per class (the game's class names), per kind: spell names, comma separated.
-- WoW Forever has Classic's nine classes and Classic's spell names (Curse of
-- Agony, not Agony), plus the abilities Forever adds (Frostfire Bolt, Riptide,
-- Shank, Bane of Havoc...).
local CLASSES = {
  DRUID = {
    arcane = "moonfire, starfire, moonkin form, eclipse, faerie fire, faerie fire (feral), starfall",
    nature = "wrath, insect swarm, entangling roots, hurricane, nature's grasp, thorns, mark of the wild, "
      .. "gift of the wild, barkskin, innervate, hibernate, rejuvenation, regrowth, healing touch, tranquility, "
      .. "swiftmend, wild growth, bloom, revive, rebirth, remove curse, abolish poison, cure poison, "
      .. "soothe animal, omen of clarity, nature's swiftness, teleport: moonglade",
    blood = "rip, rake, lacerate, pounce, tiger's fury, primal bite",
    physical = "claw, shred, ravage, ferocious bite, maul, swipe, bash, feral charge, demoralizing roar, enrage, "
      .. "frenzied regeneration, growl, challenging roar, cower, dash, prowl, bear form, dire bear form, cat form, "
      .. "travel form, aquatic form, track humanoids, berserk, shifting power",
  },
  HUNTER = {
    physical = "raptor strike, mongoose bite, wing clip, aimed shot, multi-shot, concussive shot, distracting shot, "
      .. "scatter shot, tranquilizing shot, volley, rapid fire, intimidation, counterattack, deterrence, "
      .. "disengage, feign death, sniper shot, flare, eagle eye, eyes of the beast, scare beast, beast lore, "
      .. "tame beast, call pet, dismiss pet, revive pet, feed pet, summon hawk",
    arcane = "arcane shot, hunter's mark",
    plague = "serpent sting, viper sting, scorpid sting, wyvern sting",
    fire = "immolation trap, explosive trap",
    frost = "freezing trap, frost trap",
    blood = "bestial wrath, lacerate, lacerating strikes",
    nature = "mend pet, aspect of the hawk, aspect of the monkey, aspect of the cheetah, aspect of the pack, "
      .. "aspect of the wild, aspect of the beast, trueshot aura",
  },
  MAGE = {
    fire = "fireball, fire blast, flamestrike, scorch, pyroblast, blast wave, combustion, fire ward, "
      .. "frostfire bolt, heating up",
    frost = "frostbolt, frost nova, cone of cold, blizzard, ice barrier, ice block, cold snap, frost armor, "
      .. "ice armor, frost ward, ice lance",
    arcane = "arcane missiles, arcane explosion, arcane blast, arcane power, arcane intellect, arcane brilliance, "
      .. "polymorph, counterspell, blink, evocation, presence of mind, mana shield, mage armor, dampen magic, "
      .. "amplify magic, slow fall, remove lesser curse, detect magic, conjure food, conjure water, "
      .. "conjure mana agate, conjure mana jade, conjure mana citrine, conjure mana ruby, "
      .. "teleport: stormwind, teleport: ironforge, teleport: darnassus, teleport: orgrimmar, "
      .. "teleport: undercity, teleport: thunder bluff, portal: stormwind, portal: ironforge, "
      .. "portal: darnassus, portal: orgrimmar, portal: undercity, portal: thunder bluff",
  },
  PALADIN = {
    holy = "holy light, flash of light, holy shock, holy strike, crusader strike, judgement, judgment, "
      .. "seal of righteousness, seal of the crusader, seal of command, seal of light, seal of wisdom, "
      .. "seal of justice, seal of fury, consecration, exorcism, holy wrath, hammer of wrath, hammer of justice, "
      .. "lay on hands, divine shield, divine protection, divine intervention, blessing of might, "
      .. "blessing of wisdom, blessing of kings, blessing of salvation, blessing of light, blessing of sanctuary, "
      .. "blessing of protection, blessing of freedom, blessing of sacrifice, greater blessing of might, "
      .. "greater blessing of wisdom, greater blessing of kings, greater blessing of salvation, "
      .. "greater blessing of light, greater blessing of sanctuary, holy shield, repentance, redemption, "
      .. "purify, cleanse, turn undead, righteous fury, devotion aura, retribution aura, concentration aura, "
      .. "sanctity aura, light's vigil, shieldsworn, unsealed wrath, templar's bulwark",
  },
  PRIEST = {
    holy = "smite, holy fire, heal, lesser heal, greater heal, flash heal, renew, prayer of healing, "
      .. "prayer of mending, power word: shield, power word: fortitude, prayer of fortitude, divine spirit, "
      .. "prayer of spirit, inner fire, holy nova, lightwell, penance, binding heal, holy binding, resurrection, "
      .. "dispel magic, abolish disease, cure disease, fear ward, power infusion, inner focus, desperate prayer, "
      .. "levitate, chastise, elune's grace, confounding flash",
    shadow = "shadow word: pain, shadow word: death, mind blast, mind flay, mind control, mind soothe, "
      .. "mind vision, psychic scream, shadowform, shadow protection, prayer of shadow protection, "
      .. "devouring plague, hex of weakness, touch of weakness, fade, silence, shadowguard",
    drain = "vampiric embrace, mana burn",
    arcane = "starshards",
  },
  ROGUE = {
    physical = "sinister strike, backstab, eviscerate, ambush, gouge, kick, kidney shot, cheap shot, "
      .. "slice and dice, sprint, evasion, blade flurry, adrenaline rush, riposte, expose armor, feint, sap, "
      .. "blind, preparation, shank, mutilate, distract, pick pocket, pick lock, disarm trap, "
      .. "hack and slash",
    shadow = "ghostly strike, vanish, stealth, premeditation, cold blood",
    blood = "hemorrhage, garrote, rupture, death mark",
    plague = "deadly poison, instant poison, crippling poison, wound poison, mind-numbing poison, venom",
  },
  SHAMAN = {
    lightning = "lightning bolt, chain lightning, lightning shield, stormstrike, lightning mastery, "
      .. "elemental mastery, windfury weapon, windfury totem, rage of the farseer",
    fire = "flame shock, fire nova totem, searing totem, magma totem, flametongue weapon, flametongue totem, "
      .. "lava burst, fire resistance totem",
    nature = "earth shock, earthbind totem, stoneskin totem, stoneclaw totem, strength of earth totem, "
      .. "tremor totem, grounding totem, grace of air totem, windwall totem, tranquil air totem, "
      .. "nature resistance totem, sentry totem, purge, ghost wolf, far sight, astral recall, rockbiter weapon, "
      .. "ancestral spirit, reincarnation, nature's swiftness",
    frost = "frost shock, frostbrand weapon, frost resistance totem",
    water = "healing wave, lesser healing wave, chain heal, riptide, healing stream totem, mana spring totem, "
      .. "mana tide totem, water breathing, water walking, cure poison, cure disease, poison cleansing totem, "
      .. "disease cleansing totem",
  },
  WARLOCK = {
    fire = "immolate, searing pain, soul fire, rain of fire, hellfire, conflagrate, incinerate, inferno, "
      .. "create firestone",
    shadow = "shadow bolt, corruption, curse of agony, bane of agony, curse of doom, bane of doom, bane of havoc, "
      .. "curse of weakness, curse of recklessness, curse of tongues, curse of the elements, curse of shadow, "
      .. "curse of exhaustion, amplify curse, death coil, fear, howl of terror, banish, shadowburn, shadow ward, "
      .. "wrack",
    drain = "drain life, drain soul, drain mana, health funnel, siphon life, life tap, dark pact",
    fel = "summon imp, summon voidwalker, summon succubus, summon felhunter, summon felsteed, summon dreadsteed, "
      .. "ritual of doom, ritual of summoning, enslave demon, eye of kilrogg, demon armor, demon skin, "
      .. "fel domination, soul link, demonic sacrifice, demonic pact, create healthstone, create soulstone, "
      .. "create spellstone, sense demons, unending breath, detect invisibility",
  },
  WARRIOR = {
    physical = "heroic strike, mortal strike, overpower, slam, execute, whirlwind, cleave, sunder armor, "
      .. "shield slam, revenge, shield block, shield bash, shield wall, last stand, charge, intercept, "
      .. "intimidating shout, pummel, disarm, taunt, mocking blow, hamstring, piercing howl, berserker rage, "
      .. "retaliation, sweeping strikes, battle shout, demoralizing shout, challenging shout, concussion blow, "
      .. "spearing strike, reckless swings, battle stance, defensive stance, berserker stance",
    blood = "rend, bloodthirst, bloodrage, victory rush, recklessness, death wish",
    lightning = "thunder clap",
  },
}

-- Repeating attacks and wand shots: no look of their own, and no class default,
-- so they don't flash the lights every swing.
local IGNORED = { ["auto shot"] = true, ["shoot"] = true, ["attack"] = true, ["auto attack"] = true }

-- For spells not listed above (new ones, racials, items): the first of these
-- that starts a word of the spell's name decides. "ice" matches "Ice Lance" but
-- not "Sacrifice".
local WORDS = {
  { "chaos", "chaos" },
  { "bane", "shadow" }, { "sting", "plague" }, { "seal", "holy" }, { "blessing", "holy" },
  { "drain", "drain" }, { "siphon", "drain" }, { "funnel", "drain" }, { "leech", "drain" },
  { "summon", "fel" }, { "fel", "fel" }, { "demon", "fel" },
  { "lightning", "lightning" }, { "thunder", "lightning" }, { "storm", "lightning" },
  { "fire", "fire" }, { "flame", "fire" }, { "burn", "fire" }, { "blaze", "fire" }, { "pyro", "fire" },
  { "scorch", "fire" }, { "immolat", "fire" }, { "incinerat", "fire" }, { "meteor", "fire" }, { "lava", "fire" },
  { "hellfire", "fire" }, { "wildfire", "fire" },
  { "frost", "frost" }, { "ice", "frost" }, { "blizzard", "frost" }, { "glacial", "frost" }, { "freez", "frost" },
  { "plague", "plague" }, { "poison", "plague" }, { "venom", "plague" }, { "blight", "plague" },
  { "blood", "blood" }, { "bleed", "blood" },
  { "shadow", "shadow" }, { "void", "shadow" }, { "dark", "shadow" }, { "curse", "shadow" },
  { "corrupt", "shadow" }, { "doom", "shadow" }, { "mind", "shadow" },
  { "arcane", "arcane" }, { "astral", "arcane" }, { "star", "arcane" }, { "moon", "arcane" },
  { "mist", "water" }, { "water", "water" }, { "tide", "water" }, { "rain", "water" },
  { "nature", "nature" }, { "earth", "nature" }, { "wrath", "nature" }, { "regrowth", "nature" },
  { "rejuv", "nature" }, { "bloom", "nature" }, { "wild", "nature" },
  { "holy", "holy" }, { "light", "holy" }, { "heal", "holy" }, { "smite", "holy" }, { "divine", "holy" },
  { "prayer", "holy" },
}

-- What a class's other abilities look like: melee classes swing, the rest keep
-- their class color.
local CLASS_DEFAULT = { WARRIOR = "physical", ROGUE = "physical", HUNTER = "physical", PALADIN = "holy" }

-- name -> kind, per class, built from the lists above.
local byClass = {}
for class, kinds in pairs(CLASSES) do
  local names = {}
  for kind, list in pairs(kinds) do
    for name in string.gmatch(list, "[^,]+") do
      names[(name:gsub("^%s+", ""):gsub("%s+$", ""))] = kind
    end
  end
  byClass[class] = names
end

-- Every class's spells, for abilities shared across classes or gained another way.
local anyClass = {}
for _, names in pairs(byClass) do
  for name, kind in pairs(names) do
    if anyClass[name] == nil then anyClass[name] = kind end
  end
end

GlowstarlingSpells = {
  STYLES = STYLES,

  -- Repeating attacks, which never light up.
  ignored = function(name)
    return IGNORED[string.lower(name)] == true
  end,

  -- Kind of a spell for a player of `class` ("WARLOCK", ...), or nil. A second
  -- value of true means no list or word knew the spell: the kind is only the
  -- class's default.
  kind = function(name, class)
    local n = string.lower(name)
    if IGNORED[n] then return nil end
    local own = class and byClass[class]
    local kind = own and own[n] or anyClass[n]
    if not kind then
      for _, w in ipairs(WORDS) do
        local key = w[1]
        for word in string.gmatch(n, "[%a'-]+") do
          if string.sub(word, 1, #key) == key then
            kind = w[2]
            break
          end
        end
        if kind then break end
      end
    end
    if kind then return kind end
    local default = class and CLASS_DEFAULT[class]
    return default, default ~= nil
  end,
}
