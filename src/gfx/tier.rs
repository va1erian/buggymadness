//! Graphics quality tiers: what each class of machine draws, picked once at start-up.

use std::sync::atomic::{AtomicU8, Ordering};

/// How much the renderer spends on a frame.
///
/// Every choice that used to hang off `cfg!(target_os = "android")` - shadow
/// map size, multisampling, bloom, whether the scene shaders tone map
/// straight to the screen - hangs off this instead, so a desktop can run the
/// handheld's frame (`--tier handheld`) to measure or look at it without a
/// phone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    /// A desktop GPU with room to spare: the full frame.
    Ultra,
    /// A weaker desktop or laptop GPU: the full frame, with a smaller shadow
    /// map.
    High,
    /// A handheld (Retroid Pocket Duo): no scene target or post passes, a
    /// cheaper reflection and shorter draw distances.
    Handheld,
}

/// The tier in force, as its index in [`Tier::ALL`]; `UNSET` until
/// [`set_tier`] runs, which reads as [`Tier::platform_default`].
static TIER: AtomicU8 = AtomicU8::new(UNSET);
const UNSET: u8 = u8::MAX;

/// The tier this run draws at.
pub fn tier() -> Tier {
    Tier::ALL
        .get(TIER.load(Ordering::Relaxed) as usize)
        .copied()
        .unwrap_or_else(Tier::platform_default)
}

/// Sets the tier. Only before the renderer and the tuning are made: shaders
/// are compiled and render targets sized for the tier in force then.
pub fn set_tier(tier: Tier) {
    let index = Tier::ALL.iter().position(|&t| t == tier).unwrap_or(0);
    TIER.store(index as u8, Ordering::Relaxed);
}

impl Tier {
    pub const ALL: [Tier; 3] = [Tier::Ultra, Tier::High, Tier::Handheld];

    /// What this platform gets unless told otherwise.
    pub fn platform_default() -> Self {
        if cfg!(target_os = "android") {
            Tier::Handheld
        } else {
            Tier::Ultra
        }
    }

    /// The tier called `name` (`ultra`, `high`, `handheld`), case ignored.
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|tier| tier.name().eq_ignore_ascii_case(name))
    }

    pub fn name(self) -> &'static str {
        match self {
            Tier::Ultra => "ultra",
            Tier::High => "high",
            Tier::Handheld => "handheld",
        }
    }

    pub fn is_handheld(self) -> bool {
        self == Tier::Handheld
    }

    /// Side of the sun's shadow map, in texels.
    ///
    /// A texture size, not a distance: it does not follow
    /// `Tuning::shadow_distance`, so widening that spends the same texels over
    /// more ground and coarsens the shadows rather than growing the map.
    ///
    /// A handheld's GPU is bound by fill and memory bandwidth, and 4096
    /// squared is sixteen million texels cleared and written every frame: it
    /// gets 1536 squared, a seventh of that, which still leaves the volume
    /// (55 m there, 85 m on a desktop) 4-7 cm a texel.
    pub fn shadow_resolution(self) -> u32 {
        match self {
            Tier::Ultra => 4096,
            Tier::High => 2048,
            Tier::Handheld => 1536,
        }
    }

    /// The water reflection is rendered at the window size divided by this.
    ///
    /// Full size on a desktop, because halving it buys nothing there: the
    /// pass is a second run over the whole visible world, bound by that
    /// geometry rather than by fill - on a lake view it measured 2.5 ms
    /// either way, while a half-size buffer lands visibly blocky on screen.
    /// On a handheld it is bound by fill, so there it is half size.
    pub fn reflection_divisor(self) -> u32 {
        if self.is_handheld() {
            2
        } else {
            1
        }
    }

    /// Multisampling of the scene target.
    pub fn scene_samples(self) -> i32 {
        if self.is_handheld() {
            1
        } else {
            4
        }
    }

    /// How many cars' headlights light the scene - see
    /// `shaders::lighting::beams`. Each is a few instructions on every lit
    /// pixel, which a handheld's GPU feels: there only the player's.
    pub fn beam_slots(self) -> usize {
        if self.is_handheld() {
            1
        } else {
            3
        }
    }

    /// How many lamps may light one cell of the light grid - see
    /// `lightgrid`. A pixel reads two texels for each lamp its cell lists.
    pub fn grid_slots(self) -> usize {
        if self.is_handheld() {
            4
        } else {
            8
        }
    }

    /// Whether the bloom chain runs: not on a handheld, where each of its
    /// three render passes is expensive.
    pub fn bloom(self) -> bool {
        !self.is_handheld()
    }

    /// Whether the scene shaders write display-ready colour straight to the
    /// screen instead of linear colour for the composite pass - see
    /// `shaders::display`.
    pub fn direct_display(self) -> bool {
        self.is_handheld()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tier_parses_back_from_its_name() {
        for tier in Tier::ALL {
            assert_eq!(Tier::parse(tier.name()), Some(tier));
            assert_eq!(Tier::parse(&tier.name().to_uppercase()), Some(tier));
        }
        assert_eq!(Tier::parse("potato"), None);
    }

    #[test]
    fn only_the_handheld_finishes_colour_in_the_scene_shaders() {
        for tier in Tier::ALL {
            assert_eq!(tier.direct_display(), tier == Tier::Handheld);
            assert_eq!(tier.bloom(), !tier.direct_display());
        }
    }
}
