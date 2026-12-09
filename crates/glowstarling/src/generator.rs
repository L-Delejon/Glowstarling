//! The effect generator: turns a few colors, a pattern and a random seed into a
//! new Lua effect. The same recipe always gives the same effect, so the settings
//! page can show one, and save it under a name when you like it.

use anyhow::{Result, bail};

/// Patterns to pick from: id and the name the settings page shows.
pub const PATTERNS: &[(&str, &str)] = &[
    ("wave", "Waves"),
    ("flow", "Flowing colors"),
    ("pulse", "Pulse"),
    ("twinkle", "Twinkle"),
    ("rings", "Rings"),
    ("spiral", "Spiral"),
    ("chase", "Chase"),
    ("plasma", "Plasma"),
    ("rain", "Rain"),
];

pub const MAX_COLORS: usize = 5;

/// What the generator makes an effect from.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
pub struct Recipe {
    /// One to `MAX_COLORS` colors, "#rrggbb".
    pub colors: Vec<String>,
    pub pattern: String,
    pub seed: u64,
}

impl Recipe {
    pub fn check(&self) -> Result<()> {
        if self.colors.is_empty() || self.colors.len() > MAX_COLORS {
            bail!("pick 1 to {MAX_COLORS} colors");
        }
        for c in &self.colors {
            let ok = c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|ch| ch.is_ascii_hexdigit());
            if !ok {
                bail!("{c:?} is not a color like #ff8800");
            }
        }
        if !PATTERNS.iter().any(|(id, _)| *id == self.pattern) {
            bail!("unknown pattern {:?}", self.pattern);
        }
        Ok(())
    }
}

/// A small, steady random number source: the same seed, the same numbers.
struct Dice(u64);

impl Dice {
    fn new(seed: u64) -> Dice {
        Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    /// A number from `lo` to `hi`.
    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (self.next() >> 11) as f64 / (1u64 << 53) as f64 * (hi - lo)
    }
    fn chance(&mut self, p: f64) -> bool {
        self.range(0.0, 1.0) < p
    }
    fn pick<'a, T>(&mut self, list: &'a [T]) -> &'a T {
        &list[(self.next() % list.len() as u64) as usize]
    }
}

const ADJECTIVES: &[&str] = &[
    "Velvet", "Neon", "Silent", "Electric", "Molten", "Frozen", "Cosmic", "Golden", "Hidden", "Wild", "Lunar", "Solar",
    "Crystal", "Midnight", "Drifting", "Burning", "Gentle", "Restless", "Hollow", "Twilight", "Stormy", "Dreaming",
];
const NOUNS: &[&str] = &[
    "Tide", "Ember", "Bloom", "Nebula", "Circuit", "Lagoon", "Aurora", "Comet", "Mirage", "Cascade", "Prism", "Ripple",
    "Orchid", "Vortex", "Harbor", "Meadow", "Pulse", "Lantern", "Reef", "Horizon", "Glacier", "Firefly",
];

/// A name for the effect, chosen by the seed.
pub fn name_for(recipe: &Recipe) -> String {
    let mut d = Dice::new(recipe.seed ^ 0x51_7cc1_b727_220a);
    format!("{} {}", d.pick(ADJECTIVES), d.pick(NOUNS))
}

/// Lua code for the recipe, called `name`.
pub fn generate(recipe: &Recipe, name: &str) -> Result<String> {
    recipe.check()?;
    let name: String = name.chars().filter(|c| c.is_alphanumeric() || " -'".contains(*c)).take(40).collect();
    let name = if name.trim().is_empty() { name_for(recipe) } else { name.trim().to_string() };
    let mut d = Dice::new(recipe.seed);
    let n = recipe.colors.len();

    // Knobs every pattern shares.
    let sharp = d.chance(0.3);
    let speed = d.range(0.6, 1.4);
    let dim = d.range(0.15, 0.55); // how dark the darkest parts get
    let sparkle = if d.chance(0.25) { d.range(0.02, 0.06) } else { 0.0 };
    let angle = d.range(0.0, std::f64::consts::TAU);
    let (ca, sa) = (angle.cos(), angle.sin());

    let body = match recipe.pattern.as_str() {
        "wave" => format!(
            "  local v = (x * {ca:.3} + y * {sa:.3}) * {scale:.3} - t_now * {spd:.3}
  v = v + {wob:.3} * math.sin(y * {wf:.3} + t_now * {ws:.3})
  local r, g, b = palette(v)
  local k = {dim:.3} + {rest:.3} * (0.5 + 0.5 * math.sin(v * 6.283 * {kf:.3}))
  return r * k, g * k, b * k",
            scale = d.range(0.6, 2.5),
            spd = 0.25 * speed,
            wob = d.range(0.0, 0.25),
            wf = d.range(2.0, 9.0),
            ws = d.range(0.5, 2.0),
            rest = 1.0 - dim,
            kf = *d.pick(&[0.0, 1.0, 2.0]),
        ),
        "flow" => format!(
            "  local v = fbm(x * {s:.3} * ASPECT, y * {s:.3} + t_now * {spd:.3}) * {range:.3} + t_now * {drift:.3}
  local r, g, b = palette(v)
  local k = {dim:.3} + {rest:.3} * noise(x * {s2:.3} - t_now * {spd:.3}, y * {s2:.3} + 4.1)
  return r * k, g * k, b * k",
            s = d.range(1.0, 3.5),
            spd = 0.3 * speed,
            range = d.range(1.0, 2.5),
            drift = d.range(0.0, 0.08),
            s2 = d.range(2.0, 6.0),
            rest = 1.0 - dim,
        ),
        "pulse" => format!(
            "  local d = math.sqrt(((x - 0.5) * ASPECT) ^ 2 + (y - 0.5) ^ 2)
  local ph = t_now * {spd:.3} - d * {delay:.3}
  local beat = math.floor(ph)
  local r, g, b = palette(beat * {step:.3})
  local k = {dim:.3} + {rest:.3} * math.sin((ph - beat) * math.pi) ^ {shape:.3}
  return r * k, g * k, b * k",
            spd = 0.6 * speed,
            delay = *d.pick(&[0.0, 0.8, 1.6]),
            step = 1.0 / n as f64,
            rest = 1.0 - dim,
            shape = d.range(1.0, 4.0),
        ),
        "twinkle" => format!(
            "  local br, bg, bb = palette({bgpos:.3})
  br, bg, bb = br * {bgk:.3}, bg * {bgk:.3}, bb * {bgk:.3}
  local seed = hash2(x * 97 + lx * 13, y * 89 + ly * 7)
  local phase = t_now * mix(0.5, 1.5, seed) * {spd:.3} + seed * 10
  local cycle = math.floor(phase)
  if hash(seed * 1000 + cycle) > {density:.3} then return br, bg, bb end
  local r, g, b = palette(hash(seed * 77 + cycle))
  return mix_rgb(br, bg, bb, r, g, b, math.sin((phase - cycle) * math.pi) ^ 2)",
            bgpos = d.range(0.0, 1.0),
            bgk = d.range(0.0, 0.25),
            spd = 0.6 * speed,
            density = d.range(0.08, 0.3),
        ),
        "rings" => format!(
            "  local cx = {cx:.3} + {mv:.3} * math.sin(t_now * 0.31)
  local cy = {cy:.3} + {mv:.3} * math.cos(t_now * 0.23)
  local d = math.sqrt(((x - cx) * ASPECT) ^ 2 + (y - cy) ^ 2)
  local v = d * {scale:.3} - t_now * {spd:.3}
  local r, g, b = palette(v)
  local k = {dim:.3} + {rest:.3} * (0.5 + 0.5 * math.cos(v * 6.283)) ^ {shape:.3}
  return r * k, g * k, b * k",
            cx = d.range(0.2, 0.8),
            cy = d.range(0.3, 0.7),
            mv = d.range(0.0, 0.25),
            scale = d.range(1.5, 5.0),
            spd = 0.35 * speed,
            rest = 1.0 - dim,
            shape = d.range(0.5, 3.0),
        ),
        "spiral" => format!(
            "  local dx, dy = (x - 0.5) * ASPECT, y - 0.5
  local v = math.atan(dy, dx) / 6.283 * {arms} + math.sqrt(dx * dx + dy * dy) * {twist:.3} - t_now * {spd:.3}
  local r, g, b = palette(v)
  local k = {dim:.3} + {rest:.3} * (0.5 + 0.5 * math.cos(v * 6.283 * {kf}))
  return r * k, g * k, b * k",
            arms = *d.pick(&[1, 1, 2, 3]),
            twist = d.range(-4.0, 4.0),
            spd = 0.25 * speed,
            rest = 1.0 - dim,
            kf = *d.pick(&[0, 1, 2]),
        ),
        "chase" => format!(
            "  local v = (x * {ca:.3} + y * {sa:.3} * 0.3) * {count:.3} - t_now * {spd:.3}
  local seg = math.floor(v)
  local f = v - seg
  local r, g, b = palette(seg * {step:.3})
  local k = smoothstep(0, {soft:.3}, f) * (1 - smoothstep({duty:.3} - {soft:.3}, {duty:.3}, f))
  k = {low:.3} + (1 - {low:.3}) * k
  return r * k, g * k, b * k",
            ca = if ca.abs() < 0.3 { 1.0 } else { ca },
            count = d.range(4.0, 16.0),
            spd = 1.2 * speed,
            step = 1.0 / n as f64,
            soft = d.range(0.02, 0.2),
            duty = d.range(0.4, 0.8),
            low = dim * 0.3,
        ),
        "plasma" => format!(
            "  local v = math.sin(x * {a:.3} + t_now * {s1:.3}) + math.sin(y * {b:.3} - t_now * {s2:.3})
    + math.sin((x + y) * {c:.3} + t_now * {s3:.3})
    + math.sin(math.sqrt(((x - 0.5) * ASPECT) ^ 2 + (y - 0.5) ^ 2) * {e:.3} - t_now)
  v = v / 8 + 0.5
  local r, g, b = palette(v * {range:.3})
  local k = {dim:.3} + {rest:.3} * (0.5 + 0.5 * math.sin(v * 12.566))
  return r * k, g * k, b * k",
            a = d.range(3.0, 12.0),
            b = d.range(3.0, 12.0),
            c = d.range(2.0, 9.0),
            e = d.range(4.0, 14.0),
            s1 = d.range(0.4, 1.2) * speed,
            s2 = d.range(0.4, 1.2) * speed,
            s3 = d.range(0.2, 0.9) * speed,
            range = d.range(1.0, 2.0),
            rest = 1.0 - dim,
        ),
        "rain" => format!(
            "  local col = math.floor(x * {cols})
  local s = hash(col * 13.7 + 0.5)
  local head = (t_now * mix(0.3, 0.9, s) * {spd:.3} + s * 7) % 1.6 - 0.3
  local dist = {dir} (head - y)
  local r, g, b = palette(s * {range:.3} + t_now * {drift:.3})
  local k = (dist >= 0 and dist < {len:.3}) and (1 - dist / {len:.3}) ^ 2 or 0
  k = {low:.3} + (1 - {low:.3}) * k
  return r * k, g * k, b * k",
            cols = d.range(10.0, 32.0).round() as u32,
            spd = speed,
            dir = if d.chance(0.25) { "-" } else { "" },
            range = d.range(0.5, 1.0),
            drift = d.range(0.0, 0.1),
            len = d.range(0.2, 0.5),
            low = dim * 0.2,
        ),
        _ => unreachable!("checked above"),
    };

    let blend = if sharp { "smoothstep(0.42, 0.58, f)" } else { "f * f * (3 - 2 * f)" };
    let color_params: Vec<String> =
        recipe.colors.iter().enumerate().map(|(i, c)| format!("color{} = \"{}\"", i + 1, c.to_lowercase())).collect();
    let sparkle_code = if sparkle > 0.0 {
        format!(
            "
  -- Now and then an LED sparkles white.
  local s = hash2(x * 91 + lx * 7, y * 83 + math.floor(t_now * 6))
  if s < {sparkle:.3} then return 1, 1, 1 end"
        )
    } else {
        String::new()
    };
    let pattern_name = PATTERNS.iter().find(|(id, _)| *id == recipe.pattern).map_or("", |p| p.1);
    Ok(format!(
        "-- {name}: made with the Glowstarling effect generator
-- (pattern: {pattern_name}, seed: {seed}). Change its colors and speed in the
-- settings page, or edit this file: it's yours.
effect = {{ name = \"{name}\", params = {{ {params}, speed = 1.0 }} }}

local COLORS, n, t_now = {{}}, {n}, 0

-- A color from the palette for any number: whole steps go from one color to
-- the next and wrap around.
local function palette(v)
  v = (v % 1) * n
  local i = math.floor(v)
  local f = v - i
  f = {blend}
  local a, b = COLORS[i + 1], COLORS[(i + 1) % n + 1]
  return mix_rgb(a[1], a[2], a[3], b[1], b[2], b[3], f)
end

function frame(t)
  t_now = t * params.speed
  for i = 1, n do
    local r, g, b = color(params[\"color\" .. i])
    COLORS[i] = {{ r, g, b }}
  end
end

function pixel(x, y, lx, ly){sparkle_code}
{body}
end
",
        seed = recipe.seed,
        params = color_params.join(", "),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effects::{Effect, EffectSource};
    use crate::layout::LedPos;
    use crate::wow::WowState;

    #[test]
    fn every_pattern_makes_a_working_effect() {
        let palettes: [&[&str]; 3] = [&["#ff0055"], &["#00e1ff", "#7a00ff"], &["#ff0000", "#ffaa00", "#00ff66", "#0066ff", "#cc00ff"]];
        for (pattern, _) in PATTERNS {
            for seed in 0..12u64 {
                for colors in palettes {
                    let recipe = Recipe { colors: colors.iter().map(|c| c.to_string()).collect(), pattern: pattern.to_string(), seed };
                    let code = generate(&recipe, &name_for(&recipe)).unwrap();
                    let src = EffectSource { id: "gen".into(), code: code.clone(), builtin: false };
                    let fx = Effect::load(&src, &toml::Table::new()).unwrap_or_else(|e| panic!("{pattern} {seed}: {e:#}\n{code}"));
                    let mut lit = 0.0f32;
                    for t in [0.3, 1.7, 3.2] {
                        fx.begin_frame(t, 0.033, &WowState::default(), &Default::default()).unwrap();
                        for i in 0..40 {
                            let (x, y) = ((i % 8) as f32 / 7.0, (i / 8) as f32 / 4.0);
                            let c = fx.pixel(LedPos { x, y, lx: x, ly: y, zx: x, zy: y }).unwrap();
                            assert!(c.iter().all(|v| v.is_finite()), "{pattern} {seed}: {c:?}");
                            lit += c.iter().sum::<f32>();
                        }
                    }
                    assert!(lit > 1.0, "{pattern} seed {seed} is dark");
                }
            }
        }
    }

    #[test]
    fn same_recipe_same_effect() {
        let r = Recipe { colors: vec!["#112233".into()], pattern: "wave".into(), seed: 42 };
        assert_eq!(generate(&r, "A").unwrap(), generate(&r, "A").unwrap());
        let other = Recipe { seed: 43, ..r.clone() };
        assert_ne!(generate(&r, "A").unwrap(), generate(&other, "A").unwrap());
        assert_eq!(name_for(&r), name_for(&r));
    }

    #[test]
    fn bad_recipes_and_names_are_refused_or_cleaned() {
        let ok = Recipe { colors: vec!["#112233".into()], pattern: "wave".into(), seed: 1 };
        assert!(generate(&Recipe { colors: vec![], ..ok.clone() }, "x").is_err());
        assert!(generate(&Recipe { colors: vec!["red\"".into()], ..ok.clone() }, "x").is_err());
        assert!(generate(&Recipe { pattern: "nope".into(), ..ok.clone() }, "x").is_err());
        let code = generate(&ok, "My \"Effect\"\n end os.exit()").unwrap();
        assert!(code.contains("name = \"My Effect end osexit\""), "{}", code.lines().nth(3).unwrap());
    }
}
