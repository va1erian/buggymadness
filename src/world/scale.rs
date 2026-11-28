//! How big the world's natural features are: provinces, mountains, lakes, hills.
//!
//! Every knob here is read once, when a world is generated - each is baked
//! into the residual grids, the mountain mask and the road network, so
//! changing one mid-race would leave the ground disagreeing with itself. The
//! tuning panel's "World" group (see [`crate::tuning::Tuning`]) edits them for
//! the *next* world; `--world <preset>` and `--world-scale key=value,...`
//! override them from the command line. The tools that build a terrain
//! without a game around it (`--map`, the benches, `--race-sim`) never read
//! the panel: they take the command line's scale, or [`WorldScale::default`].
//!
//! The horizontal and vertical knobs of a feature are deliberately separate,
//! but scaling both by the same factor keeps its slopes unchanged. `hill_size`
//! does exactly that, which is why it can grow the hills without making any
//! of them harder to drive.

use std::sync::RwLock;

/// The size of the world's natural features. See the module docs.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct WorldScale {
    /// Biome province size, as a multiple of the original 240 m Worley cell.
    pub biome_size: f32,
    /// Peak height of a mountain massif above the ground around it, metres.
    pub mountain_height: f32,
    /// Wavelength of a massif's ridge lines, metres.
    pub mountain_width: f32,
    /// Amplitude of the continental basins, metres: the ground swings up to
    /// about this far above and below its mean, so the full range is twice
    /// it. Lakes are what of a basin sinks below
    /// [`crate::config::WATER_LEVEL`], so this decides how deep they get and
    /// how high the uplands between sit.
    pub basin_relief: f32,
    /// Basin wavelength, as a multiple of the original ~450 m - how wide a
    /// lake is, and how far apart two of them sit.
    pub basin_size: f32,
    /// Size of the rolling, drivable hills: scales their height and their
    /// wavelength together, so grades stay what the buggy was tuned on.
    pub hill_size: f32,
    /// Height at which bare ground turns to snow, metres.
    pub snow_line: f32,
}

impl WorldScale {
    /// The world as it first shipped: 30 m hills, ~25 m alpine crests and
    /// lakes a few hundred metres across.
    pub const CLASSIC: Self = Self {
        biome_size: 1.0,
        mountain_height: 30.0,
        mountain_width: 220.0,
        basin_relief: 34.0,
        basin_size: 1.0,
        hill_size: 1.0,
        snow_line: 40.0,
    };

    /// The default: provinces kilometres across, massifs a few hundred
    /// metres tall and lakes you can lose a race in.
    pub const GRAND: Self = Self {
        biome_size: 2.5,
        mountain_height: 380.0,
        mountain_width: 1100.0,
        basin_relief: 95.0,
        basin_size: 3.0,
        hill_size: 1.4,
        snow_line: 260.0,
    };

    /// Everything as big as the arena holds: kilometre-tall massifs and
    /// basins the width of the map.
    pub const EPIC: Self = Self {
        biome_size: 4.0,
        mountain_height: 750.0,
        mountain_width: 1800.0,
        basin_relief: 150.0,
        basin_size: 5.0,
        hill_size: 1.8,
        snow_line: 480.0,
    };

    /// The named presets, for `--world` and the docs.
    pub const PRESETS: [(&'static str, Self); 3] = [
        ("classic", Self::CLASSIC),
        ("grand", Self::GRAND),
        ("epic", Self::EPIC),
    ];

    pub fn preset(name: &str) -> Option<Self> {
        Self::PRESETS
            .iter()
            .find(|(preset, _)| preset.eq_ignore_ascii_case(name))
            .map(|&(_, scale)| scale)
    }

    /// Applies `key=value` pairs separated by commas, e.g.
    /// `mountain=600,lake-size=4`. Keys are the field names, with `-` or
    /// `_`, and a few short aliases; an unknown key or a bad number is an
    /// error naming it, so a typo is never silently ignored.
    pub fn apply_overrides(mut self, spec: &str) -> Result<Self, String> {
        for pair in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let (key, value) = pair
                .split_once('=')
                .ok_or_else(|| format!("`{pair}` is not key=value"))?;
            let value: f32 = value
                .trim()
                .parse()
                .map_err(|_| format!("`{value}` is not a number (in `{pair}`)"))?;
            if !value.is_finite() || value < 0.0 {
                return Err(format!("`{pair}` must be a non-negative number"));
            }
            let field = match key.trim().replace('_', "-").as_str() {
                "biome" | "biome-size" => &mut self.biome_size,
                "mountain" | "mountain-height" => &mut self.mountain_height,
                "mountain-width" => &mut self.mountain_width,
                "basin" | "lake-depth" | "basin-relief" => &mut self.basin_relief,
                "lake" | "lake-size" | "basin-size" => &mut self.basin_size,
                "hills" | "hill-size" => &mut self.hill_size,
                "snow" | "snow-line" => &mut self.snow_line,
                other => return Err(format!("unknown world-scale key `{other}`")),
            };
            *field = value;
        }
        Ok(self.sanitised())
    }

    /// A short, stable identity for this scale: two worlds of the same seed
    /// share a course only if this matches. FNV-1a over every knob's bits.
    pub fn fingerprint(&self) -> u32 {
        self.knobs().iter().fold(0x811C_9DC5u32, |hash, knob| {
            knob.to_bits()
                .to_le_bytes()
                .iter()
                .fold(hash, |h, &b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193))
        })
    }

    fn knobs(&self) -> [f32; 7] {
        [
            self.biome_size,
            self.mountain_height,
            self.mountain_width,
            self.basin_relief,
            self.basin_size,
            self.hill_size,
            self.snow_line,
        ]
    }

    /// Clamps every knob into a range the generators can work with: a zero
    /// wavelength would divide by zero, and a province smaller than the
    /// biome grid's own cells would alias. A knob that is not a number at
    /// all (a hand-edited `nan`) falls back to the default's, since a clamp
    /// passes NaN straight through.
    pub fn sanitised(self) -> Self {
        let d = Self::GRAND;
        let ok = |v: f32, fallback: f32| if v.is_finite() { v } else { fallback };
        Self {
            biome_size: ok(self.biome_size, d.biome_size).clamp(0.25, 8.0),
            mountain_height: ok(self.mountain_height, d.mountain_height).clamp(0.0, 2000.0),
            mountain_width: ok(self.mountain_width, d.mountain_width).clamp(100.0, 6000.0),
            basin_relief: ok(self.basin_relief, d.basin_relief).clamp(0.0, 400.0),
            basin_size: ok(self.basin_size, d.basin_size).clamp(0.25, 10.0),
            hill_size: ok(self.hill_size, d.hill_size).clamp(0.25, 4.0),
            snow_line: ok(self.snow_line, d.snow_line).max(0.0),
        }
    }

    /// How much taller the lowlands run than they did at [`Self::CLASSIC`],
    /// never below 1 - what the surface colouring stretches its
    /// grass-to-scrub altitude ramp by, so a deeper basin's uplands do not
    /// all read as parched.
    pub fn lowland_stretch(&self) -> f32 {
        (self.basin_relief / Self::CLASSIC.basin_relief).max(1.0)
    }

    /// The scale a world generated now should use: the command line's, if it
    /// set one, otherwise `fallback` (the tuning panel's, for the game).
    pub fn active_or(fallback: Self) -> Self {
        OVERRIDE
            .read()
            .ok()
            .and_then(|guard| *guard)
            .unwrap_or(fallback)
    }

    /// The scale a world generated now should use when nothing else asks:
    /// the command line's, or [`Self::default`].
    pub fn active() -> Self {
        Self::active_or(Self::default())
    }

    /// Makes `scale` win over everything else for the rest of the process.
    pub fn set_override(scale: Self) {
        if let Ok(mut guard) = OVERRIDE.write() {
            *guard = Some(scale.sanitised());
        }
    }
}

impl Default for WorldScale {
    fn default() -> Self {
        Self::GRAND
    }
}

/// Set once from the command line; `None` means "use the tuning panel's".
static OVERRIDE: RwLock<Option<WorldScale>> = RwLock::new(None);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tuning_panel_defaults_are_the_default_scale() {
        assert_eq!(
            crate::tuning::Tuning::default().world_scale(),
            WorldScale::default()
        );
    }

    #[test]
    fn presets_are_found_by_name_in_any_case() {
        assert_eq!(WorldScale::preset("Epic"), Some(WorldScale::EPIC));
        assert_eq!(WorldScale::preset("nope"), None);
    }

    #[test]
    fn overrides_change_only_the_keys_named() {
        let scale = WorldScale::CLASSIC
            .apply_overrides("mountain=600, lake_size=4")
            .unwrap();
        assert_eq!(scale.mountain_height, 600.0);
        assert_eq!(scale.basin_size, 4.0);
        assert_eq!(scale.hill_size, WorldScale::CLASSIC.hill_size);
    }

    #[test]
    fn a_bad_override_is_an_error_not_ignored() {
        assert!(WorldScale::GRAND.apply_overrides("mountian=600").is_err());
        assert!(WorldScale::GRAND.apply_overrides("mountain=tall").is_err());
        assert!(WorldScale::GRAND.apply_overrides("mountain").is_err());
    }

    #[test]
    fn sanitising_replaces_nan_rather_than_passing_it_on() {
        let scale = WorldScale {
            mountain_width: f32::NAN,
            ..WorldScale::CLASSIC
        }
        .sanitised();
        assert!(scale.mountain_width.is_finite());
    }

    #[test]
    fn a_different_scale_has_a_different_fingerprint() {
        assert_ne!(
            WorldScale::GRAND.fingerprint(),
            WorldScale::EPIC.fingerprint()
        );
        assert_eq!(
            WorldScale::GRAND.fingerprint(),
            WorldScale::GRAND.fingerprint()
        );
    }

    #[test]
    fn sanitising_keeps_wavelengths_away_from_zero() {
        let scale = WorldScale::GRAND
            .apply_overrides("mountain-width=0,biome=0")
            .unwrap();
        assert!(scale.mountain_width >= 100.0);
        assert!(scale.biome_size > 0.0);
    }
}
