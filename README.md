# Glowstarling

![Glowstarling: effects on a real setup, the live preview, the effect generator and World of Warcraft spells lighting up the PC](docs/showcase.gif)

A lightweight, open-source RGB lighting engine for Windows. No ads, no account,
nothing running in the background but the lighting itself.

Glowstarling draws effects across all your devices at once and sends the colors to
[OpenRGB](https://openrgb.org), which talks to the hardware. That means Glowstarling
works with every device OpenRGB supports.

**Resource use** (measured: tray app, 7 devices, 384 LEDs, Windows 11):

| Effect | CPU | Memory |
|---|---|---|
| Rainbow wave, 30 fps | under 1% of one CPU core | 12 MB |

The tray app is a 2 MB executable. The settings window is shown by WebView2, which comes with
Windows 11, and only runs while the window is open: close it and it's gone.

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
   it tells you if OpenRGB isn't running yet. To remove Glowstarling, use
   **Settings > Apps > Installed apps**.

   **Updates:** once a day Glowstarling asks GitHub whether a new version is out.
   If one is, it downloads and installs it right away, then restarts (the lights
   pause for a few seconds) and tells you. Your settings and effects stay. To be
   asked first, untick **Install updates automatically** in the tray menu; then
   **Update to Glowstarling X** (the notification, or the tray menu) installs it
   when you click. The download must be
   exactly the file listed on this project's GitHub release (same name, size and
   SHA-256 checksum) and signed with the project's release key, which is kept
   offline and never on GitHub, or it is refused. You can also run a newer setup yourself.

   For scripts: `Glowstarling-Setup.exe --quiet` installs without asking.

Windows may warn that the setup is from an unknown publisher, as it isn't
code-signed: choose **More info > Run anyway**.

Click the tray icon to open the **settings window**. **Home** shows a live preview
of every LED with the effect, brightness and profile; **Effects** shows every effect
as a cover to pick from, with its settings; **Layout** is where you drag your devices
into place; and there are pages for creating effects, devices and World of Warcraft.
Press **Ctrl+K** anywhere to jump to an effect, profile or page. Right-click the icon for a quick menu: effect, brightness, lights off,
start with Windows, the settings file and the log (`%APPDATA%\Glowstarling\glowstarling.log`).

**Keyboard screen:** on a SteelSeries keyboard with a screen (Apex Pro, Apex 7),
Glowstarling shows:
- while a game is in front: its frames per second, and your CPU and GPU temperatures.
  This needs [MSI Afterburner](https://www.msi.com/Landing/afterburner) with RivaTuner
  Statistics Server running, and **CPU temperature** and **GPU temperature** ticked
  in Afterburner's monitoring settings;
- otherwise, the song playing (title and artist, from Spotify, a browser or any app
  in Windows' media controls);
- with no music, WoW while you play it (your class, and whether you're in combat),
  or else the effect name.

Long text scrolls. It goes through SteelSeries GG, which must be running. Turn it off
with **Song or effect on keyboard screen** in the tray menu (`keyboard_screen` in the
settings file).

The settings window talks to the tray app over 127.0.0.1 only, with a random key, so
web pages can't change your settings. Without WebView2, the settings open in your
browser instead.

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

More settings, all optional:

```toml
start_openrgb = true       # start OpenRGB (as administrator) if it isn't running
off_while_away = true      # lights off while the PC is locked or asleep
check_for_updates = true   # ask GitHub once a day whether a new version is out
auto_update = true         # and install it right away (false: the tray menu asks)

active_profile = "Work"    # profiles: an effect and brightness under a name,
[[profile]]                # picked from the tray menu or the settings page
name = "Work"
brightness = 0.3
[profile.effect]
name = "static"

[[device]]
match = "QCK Prism"
brightness = 0.6           # this device only
red = 1.0                  # color balance, for LEDs that run too blue or too green
green = 0.85
blue = 0.7
```

The settings page has an **Adjust** panel per device for brightness and color
balance; while you move a slider the device shows white, so you can match it to the rest.

Devices you don't list are stacked on the canvas automatically. Set
`enabled = false` on a device to leave it alone. Two devices with the same name
(RAM sticks) are told apart with `location = "address 0x59"` (see `glowstarling devices`).
Boxes taller than wide run their LEDs top to bottom, so upright RAM and strips
light up the way they stand.

## Effects

Built in:

| Effect | What it does |
|---|---|
| `static`, `breathing`, `spectrum_cycle` | one color, a slow pulse, all colors in turn |
| `rainbow_wave`, `color_wave` | colors flowing across your setup |
| `spiral` | a rainbow spiral turning around the middle |
| `comet`, `visor`, `marquee` | a comet with a tail, a sweeping scanner bar, chasing theater lights |
| `starry_night`, `digital_rain` | twinkling stars, falling streaks of code |
| `fire`, `aurora`, `lightning` | flames rising from the bottom, northern lights, a thunderstorm |
| `super_saiyan` | a golden power-up aura streaming upward, surging, crackling with electricity |
| `shadow_rise` | dark violet smoke and glowing eyes; the shadows gather, then rise in a burst of purple flame |
| `hollow_purple` | a blue and a red orb drift together and collide into a purple sphere that tears across the board |
| `water_to_sun` | rolling blue waves with foam crests that catch fire and turn into rings of orange and gold flame |
| `drums_of_liberation` | a joyful heartbeat drum sending rubbery rings over cream and lavender clouds |
| `one_for_all` | emerald veins spreading as the power climbs to 100%, then a white-green smash |
| `sharingan` | a red eye whose three marks spin faster until they snap into a pinwheel; black flames creep in |
| `field_of_flowers` | pale blue flowers opening and wilting across a green meadow, with the odd golden magic circle |
| `mind_reader` | pink thought bubbles floating up and popping into sparkles, with wavy telepathy pulses |
| `invincible_star` | a frantic rainbow strobe with racing twinkles that blinks and wears off, then starts again |
| `frost_and_chaos` | frost crystals against swinging chains of fire, and a rage meter that floods it all red |
| `silk_threads` | white threads whipping across a dark board, fading to crimson with red knots where they cross |
| `police` | red and blue emergency lights |
| `screen_ambience` | each device takes the colors of the part of the screen it sits under |
| `audio_visualizer` | an equalizer that moves with whatever your PC is playing |
| `typing_ripple` | ripples spreading from each key you press |
| `wow` | World of Warcraft (below) |

Screen and sound are only read while an effect that uses them is on.

### Make your own, no code needed

In the settings page, **Create an effect**: pick up to five colors (or press
**Random colors**), a pattern (waves, flowing colors, pulse, twinkle, rings,
spiral, chase, plasma, rain) and press **Generate**. Each press makes a new effect
from them and shows it on your devices right away. Press **Keep it** to add the one
you like to your effects, under a name you choose. It's an ordinary Lua file in
your effects folder: change its colors and speed in the settings page, or open it
and tinker.

![The effect generator: random colors and patterns, previewed live on every device](docs/generator.gif)

### Writing effects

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
device. A fifth and sixth argument, `zx, zy`, give its spot inside its own zone
(a keyboard's key grid, without its underglow or logo). Helpers: `hsv(h, s, v)`,
`color("#rrggbb")`, `mix`, `mix_rgb`, `clamp`, `smoothstep`, `pulse(t, period)`,
`hash(n)` and `hash2(x, y)` (steady random numbers), `noise(x, y)` and `fbm(x, y)`
(smooth random hills), and `ASPECT` (the canvas's width over height). Also
available: `params`, `device_type` (`"keyboard"`, `"ram"`, ...), the `wow` table, and:

- `screen.color(x, y)`: the screen's color around a spot, as r, g, b
- `audio.level`, `audio.bass`, `audio.mid`, `audio.treble` and `audio.bands[1..16]`, 0 to 1
- `keys.hits`: recent key presses, each with `x`, `y` and `age` in seconds

In `effect`, `static = true` marks effects that never change (sent once, then
Glowstarling goes idle), `uniform = true` effects that give a whole device one
color (`pixel` runs once per device), and `fps = 15` a slower frame rate the
effect is happy with. All three save CPU.

Effects run in a sandbox: no file, network or system access.

## World of Warcraft

Glowstarling is made for WoW Forever.

1. Let the setup add the addon, or run `glowstarling install-addon` later (or copy
   `wow-addon/Glowstarling` into `World of Warcraft\_forever_\Interface\AddOns`).
2. That's it: while WoW is in front, every device switches to the WoW effect, and
   your normal effect comes back when you leave the game. Set `takeover = false`
   under `[games.wow]` to turn that off, and use the `wow` effect only where you choose.

Keyboards show health and power as bars (health on the top rows of keys, power
on the bottom rows); other devices glow in your class color. Combat tints
everything red, low health pulses deep red faster as it drops, a target under 20%
health makes the lights throb (time to execute), death goes grey, level-ups send a
gold sweep, and DBM/BigWigs warnings flash orange. Procs sparkle, a long buff
running out pulses blue, and a ready check blinks yellow.

Each class can have its own look: in the settings page, pick the class under
**Settings for** and change what you like; it applies to every character of that
class (in the config: `[games.wow.class.warlock]`).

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

### Adding another game

Games plug in the same way WoW does (see `crates/glowstarling/src/games/mod.rs`):

1. Add a module under `src/games/` with a `GameInfo` (id, name, the Lua table
   effects read it from, its effect, and what its look can be set per, if
   anything) and a type implementing `Game`: read the game, say whether it is
   active, and put its state into its Lua table.
2. Add its effect in `effects/` and list it in `effects::BUILTIN`.
3. Register it in `games::ALL` and `Games::all`.

The config (`[games.<id>]`), the settings page's **Games** section, taking over
the lights while you play, per-variant settings and the tray tooltip then work
for it with no further changes. Configs that still say `[wow]` keep working.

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

To sign it, set `GLOWSTARLING_SIGN_THUMBPRINT` (a code-signing certificate in your
certificate store) or `GLOWSTARLING_SIGN_PFX` and `GLOWSTARLING_SIGN_PASSWORD`
first; `GLOWSTARLING_SIGN_TIMESTAMP` picks the timestamp server. The script then
signs the programs and the setup with `signtool` from the Windows SDK.

`glowstarling check-update` asks GitHub whether a newer version is out.

## License

MIT
