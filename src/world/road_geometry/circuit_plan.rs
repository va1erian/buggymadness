//! The race circuit's plan - its profile, structures and dirt - and its stamp.

use super::*;
use crate::world::circuit::{DirtSectors, Zone};
use crate::world::structures::{Kind as StructureKind, Structure};

/// Picks the arc-length spans of a circuit, from its unstamped
/// cross-sections, that must stay tarmac - see [`plan_circuit`].
pub(crate) type KeepPaved<'a> = dyn FnMut(&[CrossSection]) -> Vec<(f32, f32)> + 'a;

/// Everything about the race circuit that is settled before anything is
/// stamped: where it runs and at what height, which tunnels, bridges and
/// jumps carry it and where, and its dirt sectors. [`stamp_planned`] stamps
/// it exactly as planned.
#[derive(Clone)]
pub(crate) struct CircuitPlan {
    /// The stations' positions, closed: the last repeats the first.
    pub(crate) stations: Vec<Vec2>,
    /// The cross-sections to stamp, already held over bridges and raised
    /// into ramps either side of a jump; the last repeats the first.
    pub(crate) sections: Vec<CrossSection>,
    /// Arc length at each section.
    pub(crate) along: Vec<f32>,
    /// Each structure's kind and its first and last section.
    pub(crate) structures: Vec<(StructureKind, usize, usize)>,
    /// What each section's stamp is held to, if a structure holds it.
    held: Vec<Option<u8>>,
    /// Where the lap passes over itself, if it does: the deck stamped last.
    levels: Option<Levels>,
    pub(crate) dirt: DirtSectors,
}

impl CircuitPlan {
    /// The lap's length, in metres.
    pub(crate) fn length(&self) -> f32 {
        self.along.last().copied().unwrap_or(0.0)
    }
}

/// Plans the race circuit round `loop_points`; see [`circuit_stations`] and
/// [`cross_sections_closed`]. The circuit is tarmac but for its seeded dirt
/// sectors, and carried through hills and over valleys and water on the
/// tunnels and bridges [`crate::world::structures::plan`] finds for it.
///
/// `keep_paved` sees the circuit's cross-sections and returns the arc-length
/// spans that must stay tarmac whatever the dirt sectors say - the main
/// streets of the towns sited along it. No structure is built in one either.
///
/// Reads only the ground as nature and the set pieces' sculpts left it: the
/// overlay is not stamped yet.
pub(crate) fn plan_circuit(
    terrain: &Terrain,
    loop_points: &[Vec2],
    zones: &[Zone],
    profile: &RoadProfile,
    keep_paved: &mut KeepPaved,
) -> CircuitPlan {
    let stations = circuit_stations(terrain, loop_points, profile, zones);
    let sections = cross_sections_closed(&stations);
    let mut positions: Vec<Vec2> = stations.iter().map(|s| s.pos).collect();
    if let Some(&first) = positions.first() {
        positions.push(first);
    }
    let along = crate::world::settlements::arc_lengths(&sections);
    let length = along.last().copied().unwrap_or(0.0);
    let mut towns = keep_paved(&sections);
    // The set pieces are paved and carry no tunnel or bridge either - but
    // for a cave, which is one.
    let caves: Vec<Zone> = terrain
        .circuit_features()
        .iter()
        .filter(|f| f.cave.is_some())
        .map(|f| f.zone)
        .collect();
    let plain: Vec<Zone> = zones
        .iter()
        .filter(|z| !caves.contains(z))
        .copied()
        .collect();
    towns.extend(zone_spans(&sections, &along, &plain));
    // Where it crosses itself, nothing else is built and the road is paved.
    let mut levels = plan_levels(terrain, &sections);
    towns.extend(levels.iter().flat_map(|l| l.spans(&along)));
    // The crossings the stations were held over as jumps, not bridges.
    let ring: Vec<Vec2> = stations.iter().map(|s| s.pos).collect();
    let jump_sites: Vec<Vec2> = river_crossings(terrain, &ring)
        .iter()
        .filter(|c| c.jumpable)
        .map(|c| ring[c.first])
        .collect();
    let mut planned = crate::world::structures::plan(terrain, &sections, &towns, &jump_sites);
    if let Some(levels) = &mut levels {
        levels.make_room(&mut planned, &along, length);
    }
    planned.extend(levels.iter().flat_map(Levels::structures));
    let jumps: Vec<(usize, usize)> = planned
        .iter()
        .filter(|(kind, _, _)| *kind == StructureKind::Jump)
        .map(|&(_, first, last)| (first, last))
        .collect();
    let river_bridges: Vec<(usize, usize)> = planned
        .iter()
        .filter(|(kind, _, _)| matches!(kind, StructureKind::Bridge { .. }))
        .map(|&(_, first, last)| (first, last))
        .collect();
    let mut sections = sections;
    hold_bridges_over_rivers(terrain, &mut sections, &river_bridges);
    build_ramps(&mut sections, &jumps);
    // A structure is paved, with a little approach either side.
    let mut paved = towns;
    let mut held: Vec<Option<u8>> = vec![None; sections.len()];
    for &(kind, first, last) in &planned {
        paved.push((along[first] - 30.0, along[last] + 30.0));
        let earthwork = match kind {
            StructureKind::Tunnel => ROAD_CUT,
            StructureKind::Bridge { .. } => ROAD_BRIDGE,
            // The deck is stamped last, over the lower road (`stamp_deck`).
            StructureKind::Jump | StructureKind::Overpass => ROAD_GAP,
            StructureKind::Underpass => continue,
        };
        for slot in &mut held[first..=last] {
            *slot = Some(earthwork);
        }
    }
    let dirt =
        DirtSectors::generate(terrain.seed, length, terrain.generation().dirt).clear_of(&paved);
    CircuitPlan {
        stations: positions,
        sections,
        along,
        structures: planned,
        held,
        levels,
        dirt,
    }
}

/// Stamps a [`CircuitPlan`] into `overlay`. The returned stations and
/// sections both end with a copy of their first entry, closing the loop; the
/// dirt sectors and the structures come back with them.
pub(crate) fn stamp_planned(
    terrain: &Terrain,
    plan: CircuitPlan,
    profile: &RoadProfile,
    overlay: &mut Overlay,
) -> (EdgeSurface, DirtSectors, Vec<Structure>) {
    let CircuitPlan {
        stations,
        sections,
        structures: planned,
        held,
        levels,
        dirt,
        ..
    } = plan;
    let mut sections = stamp_sections(terrain, sections, profile, overlay, true, &held, &|s| {
        dirt.pavement_at(s)
    });
    let mut lower = levels.map(|l| stamp_deck(terrain, &mut sections, l.deck, profile, overlay));
    let mut structures: Vec<Structure> = planned
        .into_iter()
        .map(|(kind, first, last)| {
            let structure = Structure::new(kind, &sections, first, last);
            match kind {
                StructureKind::Overpass => structure.over(lower.take()),
                _ => structure,
            }
        })
        .collect();
    // The rock bores and caves are laid out in their tunnels, and their
    // floors stamped, once the road through them is.
    crate::world::caves::bore_tunnels(terrain, &mut structures, overlay);
    (EdgeSurface { stations, sections }, dirt, structures)
}

/// The arc-length spans of `sections` that run through any of `zones`, a
/// little past either side.
fn zone_spans(sections: &[CrossSection], along: &[f32], zones: &[Zone]) -> Vec<(f32, f32)> {
    let mut spans = Vec::new();
    for zone in zones {
        let mut run: Option<(f32, f32)> = None;
        for (section, &s) in sections.iter().zip(along) {
            if zone.contains(section.pos, 10.0) {
                run = Some(run.map_or((s, s), |(a, _)| (a, s)));
            } else if let Some(r) = run.take() {
                spans.push(r);
            }
        }
        spans.extend(run);
    }
    spans
}
