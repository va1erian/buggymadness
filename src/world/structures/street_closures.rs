//! Town side streets closed where they open onto the lap: the same barrier,
//! signs and cones as a fork's side road (see [`super::forks`]), so the field
//! keeps to the circuit through town.

use macroquad::math::Vec2;

use super::forks::{closure_at, mouth_cones};
use super::*;
use crate::world::settlements::PAVEMENT;

/// How near the lap's centreline a side street's end must be for the street
/// to open onto the lap there, in metres: a street running out from a corner
/// of the lap starts at the grid's crossing, off the corner's rounded line.
const MOUTH_REACH: f32 = HALF_WIDTH + 8.0;
/// Sections of street a closure leaves past its barrier, at least.
const BEYOND: usize = 2;

/// The closures of a town's side streets `streets` (each one's
/// cross-sections) against the stamped circuit `circuit`: one across each end
/// of a street that opens onto the lap, a little way in.
pub(crate) fn plan(circuit: &[CrossSection], streets: &[Vec<CrossSection>]) -> Vec<Fork> {
    let Some(first) = streets.first().and_then(|s| s.first()) else {
        return Vec::new();
    };
    // Only the lap near the town matters.
    let reach = streets
        .iter()
        .flatten()
        .map(|c| c.pos.distance(first.pos))
        .fold(0.0f32, f32::max)
        + 100.0;
    let near: Vec<usize> = (0..circuit.len())
        .filter(|&k| circuit[k].pos.distance(first.pos) < reach)
        .collect();
    let circuit_points: Vec<Vec2> = near.iter().map(|&k| circuit[k].pos).collect();
    let along = crate::world::settlements::arc_lengths(circuit);
    let nearest = |p: Vec2| {
        near.iter()
            .copied()
            .min_by(|&a, &b| {
                circuit[a]
                    .pos
                    .distance(p)
                    .total_cmp(&circuit[b].pos.distance(p))
            })
            .filter(|&k| circuit[k].pos.distance(p) < MOUTH_REACH)
    };

    let mut closures = Vec::new();
    for street in streets {
        // The barrier's fence and wall stop at the pavement's back, short of
        // the buildings lining the street.
        let mut sections = street.clone();
        for section in &mut sections {
            section.extent = section.extent.min(PAVEMENT);
        }
        let mut taken = 0;
        for reversed in [false, true] {
            let mut sections = sections.clone();
            if reversed {
                sections.reverse();
            }
            let Some(i) = sections.first().and_then(|c| nearest(c.pos)) else {
                continue;
            };
            // Never the first section: the barrier faces back along the
            // street towards the one before it.
            let Some(closure) = closure_at(&sections, &circuit_points).map(|c| c.max(1)) else {
                continue;
            };
            // Clear of the far end, and of a closure already across it.
            if closure + BEYOND + taken >= sections.len() {
                continue;
            }
            taken = closure + 1;
            let cones = mouth_cones(circuit, i, &[-1.0, 1.0], &sections[..closure]);
            closures.push(Fork {
                s: along[i],
                sections,
                closure,
                joins: false,
                cones,
            });
        }
    }
    closures
}
