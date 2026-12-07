# Glowstarling

A lightweight, open-source RGB lighting engine for Windows. No ads, no account,
no browser engine running in the background.

Glowstarling draws effects across all your devices at once and sends the colors to
[OpenRGB](https://openrgb.org), which talks to the hardware. That means Glowstarling
works with every device OpenRGB supports.

**Resource use** (measured: tray app, 7 devices, 384 LEDs, Windows 11):

| Effect | CPU | Memory |
|---|---|---|
| Rainbow wave, 30 fps | under 1% of one CPU core | 12 MB |

The tray app is a 1.3 MB executable. The settings page runs in your browser only while you have it open.

## Getting started

1. Install [OpenRGB](https://openrgb.org) 1.0 or newer and let it install its
   Windows service. The service runs with administrator rights, which RAM and some
   motherboards need, and starts the SDK server with Windows. (Without the service,
   start OpenRGB yourself and click **Start Server** in its **SDK Server** tab.)
2. Turn off other RGB apps (SignalRGB, iCUE, Armoury Crate, G HUB lighting),
   including their background services. They fight over the same devices.
3. Run **Glowstarling-Setup.exe**. It installs Glowstarling for you only (no
   administrator rights) in `%LOCALAPPDATA%\Programs\Glowstarling`, adds it to the
   Start menu, starts it in the notification area and sets it to start with
   Windows. If WoW Forever is installed, it offers to add the WoW addon too, and
   it tells you if OpenRGB isn't running yet. Run a newer setup to update; your
   settings stay. To remove Glowstarling, use **Settings > Apps > Installed apps**.

   For scripts: `Glowstarling-Setup.exe --quiet` installs without asking.

Windows may warn that the setup is from an unknown publisher, as it isn't
code-signed: choose **More info > Run anyway**.

Click the tray icon to open the **settings page**: drag your devices into place on
the layout canvas (with a live preview of every LED), pick the effect and its
settings, set the brightness, and turn devices or World of Warcraft lighting on
and off. Right-click the icon for a quick menu: effect, brightness, lights off,
start with Windows, the settings file and the log (`%APPDATA%\Glowstarling\glowstarling.log`).

The settings page is served on 127.0.0.1 only and needs a random key that the
tray app puts in the link it opens, so other web pages can't change your settings.

Command line (in the install folder):

```
glowstarling devices         list what OpenRGB can control
glowstarling effects         list effects
glowstarling run             run the engine in this window instead of the tray
glowstarling autostart on    start the tray app with Windows (or off)
glowstarling wow-status      show what Glowstarling reads from World of Warcraft
glowstarling install-addon   install the World of Warcraft addon
```

Fans and LED strips on controller or motherboard headers have **0 LEDs** until
you give each zone its LED count in the config (Glowstarling sets it in OpenRGB every
time it connects):

```toml
[[device]]
match = "Commander Core"
[device.zones]
"Corsair Fan Header 1" = 8     # Corsair ML fan
"Corsair Fan Header 4" = 34    # Corsair QL fan
```

## Configuration

Edit `%APPDATA%\Glowstarling\config.toml`; Glowstarling picks up changes immediately.

```toml
fps = 30
brightness = 1.0

[effect]                 # effect for every device...
name = "rainbow_wave"
[effect.params]
speed = 1.0

[[device]]               # ...except this one
match = "Apex Pro"       # part of the name shown by `glowstarling devices`
x = 0.0                  # position and size on the canvas, 0.0 to 1.0
y = 0.4
width = 1.0
height = 0.3
[device.effect]
name = "wow"
```

Devices you don't list are stacked on the canvas automatically. Set
`enabled = false` on a device to leave it alone. Two devices with the same name
(RAM sticks) are told apart with `location = "address 0x59"` (see `glowstarling devices`).
Boxes taller than wide run their LEDs top to bottom, so upright RAM and strips
light up the way they stand.

## Effects

Built in: `static`, `breathing`, `rainbow_wave`, `spectrum_cycle`, `color_wave`, `wow`.

Effects are small Lua scripts. Put your own in `%APPDATA%\Glowstarling\effects\`;
a file with the same name as a built-in effect replaces it. Glowstarling reloads them
as soon as you save, and the settings page shows a control for each of its `params`.

```lua
effect = { name = "Red Gradient", params = { speed = 1.0 } }

local shift = 0
function frame(t, dt)          -- optional, once per frame
  shift = t * params.speed
end

function pixel(x, y, lx, ly)   -- once per LED, returns r, g, b (0.0 to 1.0)
  return 0.5 + 0.5 * math.sin(x * 6 - shift), 0, 0
end
```

`x, y` is the LED's spot on the whole canvas; `lx, ly` its spot inside its own
device. Helpers: `hsv(h, s, v)`, `color("#rrggbb")`, `mix`, `mix_rgb`, `clamp`,
`smoothstep`, `pulse(t, period)`. Also available: `params`, `device_type`
(`"keyboard"`, `"ram"`, ...) and the `wow` table. Set `static = true` in
`effect` for effects that never change; Glowstarling then sends them once and goes idle.

Effects run in a sandbox: no file, network or system access.

## World of Warcraft

Glowstarling is made for WoW Forever.

1. Let the setup add the addon, or run `glowstarling install-addon` later (or copy
   `wow-addon/Glowstarling` into `World of Warcraft\_forever_\Interface\AddOns`).
2. That's it: while WoW is in front, every device switches to the WoW effect, and
   your normal effect comes back when you leave the game. Set `takeover = false`
   under `[wow]` to turn that off, and use the `wow` effect only where you choose.

Keyboards show health and power as bars; other devices glow in your class color.
Combat tints everything red, low health pulses deep red faster as it drops, death
goes grey, level-ups send a gold sweep, and DBM/BigWigs warnings flash orange.

Spells get a look by kind, for all nine of WoW Forever's classes. The addon's
`Spells.lua` lists each class's spells by kind, with Classic's spell names plus
the abilities Forever adds:

| Kind | For example | Looks like |
|---|---|---|
| fire | Immolate, Fireball, Flame Shock, Explosive Trap | flickering flames, a fiery flash |
| shadow | Shadow Bolt, Curse of Agony, Mind Flay, Vanish | swirling violet, a ring pulling in |
| drain | Drain Life, Life Tap, Vampiric Embrace | green life streaming in |
| fel | demon summons, Demon Armor, Ritual of Summoning | fel green with sparks |
| chaos | spells with "chaos" in the name | magenta crackle, a white-hot flash |
| lightning | Lightning Bolt, Stormstrike, Thunder Clap | blue arcs, a strobe flash |
| blood | Rip, Rupture, Rend, Bloodthirst | a crimson heartbeat |
| plague | Serpent Sting, Deadly Poison, Venom | sickly green bubbling |
| water | Healing Wave, Chain Heal, Riptide | teal waves flowing out |
| frost, arcane, nature, holy | Frostbolt, Starfire, Rejuvenation, Flash of Light | a charge in their color, a ring |
| physical | Mortal Strike, Sinister Strike, Aimed Shot | a quick light slash |

Spells not on the lists are sorted by words in their names, then by class
(melee abilities slash, paladin spells are holy); the rest use your class color.
Auto Shot, wand Shoot and auto attack never light up, and out of combat only
listed spells do (no flashes for crafting, mounts or your Hearthstone).
To change a spell's look, move it to another line in `Spells.lua`. Turn spell
looks off with `spell_effects = false` in the WoW effect's settings.

Effects can read the same data: `wow.health`, `wow.power`, `wow.in_combat`,
`wow.dead`, `wow.casting`, `wow.cast` (cast progress 0 to 1), `wow.spell` and
`wow.landed` (kind of the spell being cast and of the last one that went off),
`wow.cast_r/g/b`, `wow.cast_age` (seconds since a spell went off), `wow.class`,
`wow.class_r/g/b`, `wow.event` and `wow.event_age`, among others.

**How it works:** the addon draws a tiny dark-grey strip (100x12 pixels) in the
bottom-right corner of the game. Glowstarling reads only that strip, only while WoW is
the window in front. It never reads or changes the game's memory. In game,
`/glowstarling hide` pauses it, `/glowstarling bright` makes the strip white if your
brightness settings keep Glowstarling from reading it (`/glowstarling dim` goes back),
and `/glowstarling test` plays the level-up effect.

## Building

Needs Rust and the Visual Studio C++ build tools.

```
cargo build --release
cargo test
```

To build the installer, `dist\Glowstarling-Setup-<version>.exe`, which holds the
programs and the WoW addon:

```
powershell -ExecutionPolicy Bypass -File scripts\build-installer.ps1
```

## License

MIT
