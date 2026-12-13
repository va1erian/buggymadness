//! Dirt sectors: the stretches of the race circuit left unsealed.
//!
//! The circuit is tarmac, except for one or two seeded stretches of dirt - a
//! rally-style change of surface the driver has to brake and steer for. Each
//! is a span of arc length along the circuit's own cross-sections (the same
//! measure the race ribbon's `TrackPoint::s` reads), kept clear of the grid
//! and start line near the start of the loop, so a race always starts on
//! tarmac, and of the run to the finish at its end.

use crate::noise::Rng;
use crate::world::road_geometry::Pavement;

/// Arc length after the circuit's first cross-section kept tarmac: the race's
/// start line and its first run up to speed.
const CLEAR_AFTER_START: f32 = 320.0;
/// Arc length before the loop closes kept tarmac: the run to the finish line.
const CLEAR_BEFORE_START: f32 = 220.0;
/// Shortest and longest a dirt sector runs, in metres.
const SECTOR_LENGTH: (f32, f32) = (260.0, 850.0);
/// Tarmac kept between two dirt sectors, at least, in metres.
const SECTOR_GAP: f32 = 120.0;
/// Length over which the drawn surface blends from tarmac to dirt, centred on
/// a sector's end. Physics switches at the centre.
pub(crate) const DIRT_BLEND: f32 = 24.0;

const SALT: u64 = 0xD127_5EC7_0125_0001;

/// The circuit's dirt sectors.
#[derive(Clone, Debug, Default)]
pub(crate) struct DirtSectors {
    /// Lap length the sectors were laid out on, in metres.
    length: f32,
    /// `(start, end)` arc lengths, in order and apart.
    sectors: Vec<(f32, f32)>,
}

impl DirtSectors {
    /// Seeded dirt sectors for a lap `length` metres long, each `share`
    /// times as long as usual ([`crate::world::GenParams::dirt`]; `0` is
    /// none). A lap too short to fit one clear of the start gets none.
    pub(crate) fn generate(seed: u64, length: f32, share: f32) -> Self {
        let mut rng = Rng::new(seed ^ SALT);
        let lo = CLEAR_AFTER_START;
        let hi = length - CLEAR_BEFORE_START;
        let span = hi - lo;
        let mut sectors = Vec::new();
        let sector = (SECTOR_LENGTH.0 * share, SECTOR_LENGTH.1 * share);
        if share > 0.0 && span >= sector.0 {
            let count = if span >= 2.0 * sector.1 && rng.next_f32() < 0.6 {
                2
            } else {
                1
            };
            // One equal slot each, so sectors can never overlap; each sector
            // lies somewhere inside its own slot, gap trimmed off both sides.
            let slot = span / count as f32;
            for k in 0..count {
                let slot_lo = lo + slot * k as f32 + if k > 0 { SECTOR_GAP } else { 0.0 };
                let slot_hi = lo + slot * (k + 1) as f32;
                let room = slot_hi - slot_lo;
                let longest = sector.1.min(room);
                let len = rng.range(sector.0.min(longest), longest);
                let start = slot_lo + rng.range(0.0, room - len);
                sectors.push((start, start + len));
            }
        }
        Self { length, sectors }
    }

    /// These sectors with every stretch in `keep` (arc-length spans) cut out
    /// of them, plus enough either side for the surface's blend - the paved
    /// main streets of the towns the circuit runs through. A piece left
    /// shorter than a real sector's minimum is dropped rather than kept as a
    /// patch.
    pub(crate) fn clear_of(mut self, keep: &[(f32, f32)]) -> Self {
        const MARGIN: f32 = DIRT_BLEND + 20.0;
        for &(lo, hi) in keep {
            let (lo, hi) = (lo - MARGIN, hi + MARGIN);
            self.sectors = self
                .sectors
                .into_iter()
                .flat_map(|(start, end)| {
                    if end <= lo || start >= hi {
                        vec![(start, end)]
                    } else {
                        vec![(start, lo.min(end)), (hi.max(start), end)]
                    }
                })
                .filter(|&(start, end)| end - start >= SECTOR_LENGTH.0 * 0.5)
                .collect();
        }
        self
    }

    /// How much dirt the drawn surface shows at arc length `s`, `0` (tarmac)
    /// to `1` (dirt), blending over [`DIRT_BLEND`] at each sector end. `s`
    /// wraps round the lap.
    pub(crate) fn dirtiness(&self, s: f32) -> f32 {
        if self.length <= 0.0 {
            return 0.0;
        }
        let s = s.rem_euclid(self.length);
        let half = DIRT_BLEND * 0.5;
        self.sectors
            .iter()
            .map(|&(start, end)| {
                smoothstep(start - half, start + half, s)
                    * (1.0 - smoothstep(end - half, end + half, s))
            })
            .fold(0.0, f32::max)
    }

    /// The share of the lap that is dirt, `0..1`.
    pub(crate) fn share(&self) -> f32 {
        if self.length <= 0.0 {
            return 0.0;
        }
        let dirt: f32 = self.sectors.iter().map(|&(start, end)| end - start).sum();
        (dirt / self.length).clamp(0.0, 1.0)
    }

    /// What the carriageway is made of at arc length `s`.
    pub(crate) fn pavement_at(&self, s: f32) -> Pavement {
        if self.dirtiness(s) >= 0.5 {
            Pavement::Dirt
        } else {
            Pavement::Tarmac
        }
    }
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sectors_stay_clear_of_the_start_and_of_each_other() {
        for seed in 0..200 {
            let length = 1500.0 + (seed as f32 * 37.0) % 3000.0;
            let dirt = DirtSectors::generate(seed, length, 1.0);
            assert!(
                !dirt.sectors.is_empty(),
                "seed {seed}: no dirt on a {length} m lap"
            );
            let mut previous_end = CLEAR_AFTER_START - SECTOR_GAP;
            for &(start, end) in &dirt.sectors {
                assert!(
                    start >= CLEAR_AFTER_START,
                    "seed {seed}: dirt too near the start"
                );
                assert!(
                    end <= length - CLEAR_BEFORE_START,
                    "seed {seed}: dirt on the grid"
                );
                assert!(
                    start - previous_end >= SECTOR_GAP - 1e-3,
                    "seed {seed}: sectors touch"
                );
                assert!(
                    end - start >= SECTOR_LENGTH.0 - 1e-3,
                    "seed {seed}: sector too short"
                );
                previous_end = end;
            }
        }
    }

    #[test]
    fn dirtiness_blends_and_pavement_switches_at_the_sector_ends() {
        let dirt = DirtSectors {
            length: 2000.0,
            sectors: vec![(500.0, 900.0)],
        };
        assert_eq!(dirt.dirtiness(100.0), 0.0);
        assert_eq!(dirt.dirtiness(700.0), 1.0);
        assert!((dirt.dirtiness(500.0) - 0.5).abs() < 1e-4);
        assert_eq!(dirt.pavement_at(490.0), Pavement::Tarmac);
        assert_eq!(dirt.pavement_at(510.0), Pavement::Dirt);
        assert_eq!(dirt.pavement_at(910.0), Pavement::Tarmac);
        // Wraps round the lap.
        assert_eq!(dirt.dirtiness(2700.0), 1.0);
        assert!((dirt.share() - 0.2).abs() < 1e-6);
        assert_eq!(DirtSectors::default().share(), 0.0);
    }

    #[test]
    fn a_lap_too_short_gets_no_dirt() {
        let dirt = DirtSectors::generate(1, 600.0, 1.0);
        assert!(dirt.sectors.is_empty());
        assert_eq!(dirt.dirtiness(400.0), 0.0);
    }
}
