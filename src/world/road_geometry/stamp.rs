//! Stamping road corridors into the overlay.

use super::*;

/// What an edge's stamp decided for one overlay cell, before it meets the
/// other edges' claims.
struct Claim {
    /// Distance across the road (or, past an end, from its end point).
    reach: f32,
    height: f32,
    surface: u8,
    margin: f32,
}

/// One stamped edge: the relaxed stations it was built from, and the smooth
/// cross-sections drawn and driven on.
pub(crate) struct EdgeSurface {
    pub(crate) stations: Vec<Vec2>,
    pub(crate) sections: Vec<CrossSection>,
}

/// Everything [`stamp_network_full`] produces.
pub(crate) struct StampedNetwork {
    pub(crate) overlay: Overlay,
    /// Each edge's relaxed stations, positions only.
    pub(crate) stations: Vec<Vec<Vec2>>,
    /// Each edge's smooth cross-sections.
    pub(crate) sections: Vec<Vec<CrossSection>>,
}

/// Stamps one edge's road surface into `overlay`, and returns the stations
/// and cross-sections it was built from. Network roads are dirt throughout:
/// tarmac is kept for the race circuit (see [`stamp_circuit`]).
///
/// Every overlay cell in the corridor is claimed by the strip between two
/// consecutive [`cross_sections`] it falls in (see [`strip_coordinates`]) and
/// takes the height interpolated along that strip - so the carriageway is
/// flat across its whole width, exactly as a graded road is built, and
/// there is no seam where one segment hands over to the next. The
/// embankment fades out over `margin` beyond the drivable half-width; past
/// either end of the edge a rounded apron falls off from the end point.
///
/// An earlier version stamped each straight segment as its own ramp along
/// its own direction, deferring to neighbours at joints. At a bend, the
/// iso-height lines of two adjacent segments' ramps diverge, so the road
/// surface tilted sideways near every joint - by up to half a metre across
/// the width on a steep grade, measured - which physics feels directly (it
/// reads this field) and no amount of clever meshing could hide.
///
/// Takes `terrain` and `overlay` as two separate objects rather than
/// reading `terrain.field().overlay()` - deliberately, so [`stamp_network`]
/// can read every "what does the original ground here look like" query
/// against one pristine `Terrain` while writing into a fresh `Overlay` on
/// the side: a later edge's "is this cell cut, fill or flat" classification
/// must not pick up an earlier edge's stamp (a road crossing near an
/// already-stamped bridge would misclassify itself against the bridge).
pub(super) fn stamp_edge(
    terrain: &Terrain,
    edge: &RoadEdge,
    profile: &RoadProfile,
    overlay: &mut Overlay,
) -> EdgeSurface {
    let stations = relaxed_centreline(terrain, edge, profile);
    let station_positions: Vec<Vec2> = stations.iter().map(|s| s.pos).collect();
    let sections = cross_sections(&stations);
    EdgeSurface {
        stations: station_positions,
        sections: stamp_sections(terrain, sections, profile, overlay, false, &[], &|_| {
            Pavement::Dirt
        }),
    }
}

/// Writes one road's cross-sections into `overlay` and returns them with
/// their embankment extents filled in. `closed` means the last section
/// repeats the first (a loop): the embankment margin is then smoothed round
/// the join and no rounded apron is added past the ends, since there are none.
/// `pavement` says what the carriageway is made of at each arc length along
/// the sections, measured from the first. `held` (empty, or one entry per
/// section) names the sections a structure carries - a tunnel's bore, a
/// bridge's deck - with the earthwork class each is recorded as: those are
/// stamped across the carriageway alone, with only
/// [`crate::world::structures::NARROW_MARGIN`] of embankment.
/// The earthwork a `held` section is given in [`stamp_sections`] where it
/// spans a jump's gap: nothing is stamped there at all, so the ground stays
/// as it was and the river runs on through it.
pub(crate) const ROAD_GAP: u8 = u8::MAX;

pub(crate) fn stamp_sections(
    terrain: &Terrain,
    mut sections: Vec<CrossSection>,
    profile: &RoadProfile,
    overlay: &mut Overlay,
    closed: bool,
    held: &[Option<u8>],
    pavement: &dyn Fn(f32) -> Pavement,
) -> Vec<CrossSection> {
    let held_at = |i: usize| held.get(i).copied().flatten();
    if sections.len() < 2 {
        return sections;
    }

    // Classification against the *original* ground, and the embankment
    // margin that ground's own cut or fill demands (see
    // `embankment_margin_for`), vary along the road but not across it - so
    // both are sampled once per cross-section, not per overlay cell (each
    // `Terrain::height`/`is_underwater` is a real multi-octave noise
    // evaluation; per-cell was measured at over 20x slower for no visible
    // difference).
    let mut surfaces: Vec<u8> = Vec::with_capacity(sections.len());
    let mut margins: Vec<f32> = Vec::with_capacity(sections.len());
    let mut along = 0.0;
    for (i, section) in sections.iter().enumerate() {
        if i > 0 {
            along += section.pos.distance(sections[i - 1].pos);
        }
        let original = terrain.height(section.pos.x, section.pos.y);
        let cutfill = section.height - original;
        margins.push(embankment_margin_for(cutfill));
        let earthwork = if let Some(earthwork) = held_at(i).filter(|&e| e != ROAD_GAP) {
            earthwork
        } else if held_at(i) == Some(ROAD_GAP) {
            ROAD_FLAT
        } else if terrain.is_under_lake(section.pos.x, section.pos.y) {
            ROAD_BRIDGE
        } else if cutfill > CUT_FILL_THRESHOLD {
            ROAD_FILL
        } else if -cutfill > CUT_FILL_THRESHOLD {
            ROAD_CUT
        } else {
            ROAD_FLAT
        };
        surfaces.push(road_class(earthwork, pavement(along)));
    }
    // The cut or fill depth is measured against noisy natural ground, so the
    // margin it implies jumps from one 2 m cross-section to the next. Left
    // as is, adjacent strips fade the embankment out over different widths
    // and the difference reads as a comb of tall thin shards down the face.
    // Blur it along the road, and (below) interpolate it across each strip
    // rather than switching at the strip's midpoint.
    let margins = if closed {
        // The last section is the first again: smooth the loop without the
        // duplicate, then copy the first value back over it so both ends of
        // the join get the same extent.
        let n = margins.len() - 1;
        let mut m = smooth_cyclic(&margins[..n], MARGIN_BLUR_RADIUS, 3);
        m.push(m[0]);
        m
    } else {
        smooth_along(&margins, MARGIN_BLUR_RADIUS, 3)
    };
    let margins: Vec<f32> = margins
        .into_iter()
        .enumerate()
        .map(|(i, margin)| {
            if held_at(i).is_some_and(|e| e != ROAD_GAP) {
                crate::world::structures::NARROW_MARGIN
            } else {
                margin
            }
        })
        .collect();
    for (i, (section, margin)) in sections.iter_mut().zip(&margins).enumerate() {
        section.extent = profile.half_width + SHOULDER + margin;
        // A structure's ground is drawn at its natural height out to the
        // extent (see `crate::ribbon::Kind::Cover`): reach past the last
        // overlay cell the fade touches, so the terrain beyond meets it on
        // ground the stamp has left exactly as it was.
        if held_at(i).is_some() {
            section.extent += 2.0 * OVERLAY_SPACING;
        }
    }
    // The stamp's full-weight plateau reaches a little past the drivable
    // half-width - the ribbon mesh draws the carriageway to exactly
    // `profile.half_width`, and the overlay it is laid over is sampled on a
    // 0.5 m grid. Along a diagonal edge, the plateau's own edge is a
    // staircase of half-metre cells; an outline sitting right on it reads a
    // sawtooth of heights and weights, a fine zigzag along the road's edge
    // (measured by screenshot). A shoulder wider than a cell puts the
    // outline on a clean, flat plateau and the staircase out on the verge.
    let half_width = profile.half_width + SHOULDER;
    let widest = margins.iter().cloned().fold(EMBANKMENT_MARGIN, f32::max);
    let full_reach = half_width + widest;

    let mut claims: BTreeMap<(i32, i32), Claim> = BTreeMap::new();
    let mut claim = |pos: Vec2, reach: f32, height: f32, surface: u8, margin: f32| {
        if reach > half_width + margin {
            return;
        }
        let key = (
            (pos.x / OVERLAY_SPACING).round() as i32,
            (pos.y / OVERLAY_SPACING).round() as i32,
        );
        let better = claims.get(&key).is_none_or(|c| reach < c.reach);
        if better {
            claims.insert(
                key,
                Claim {
                    reach,
                    height,
                    surface,
                    margin,
                },
            );
        }
    };

    let cells_around = |lo: Vec2, hi: Vec2| {
        let ix0 = ((lo.x - full_reach) / OVERLAY_SPACING).floor() as i32;
        let ix1 = ((hi.x + full_reach) / OVERLAY_SPACING).ceil() as i32;
        let iz0 = ((lo.y - full_reach) / OVERLAY_SPACING).floor() as i32;
        let iz1 = ((hi.y + full_reach) / OVERLAY_SPACING).ceil() as i32;
        (iz0..=iz1).flat_map(move |iz| {
            (ix0..=ix1)
                .map(move |ix| Vec2::new(ix as f32 * OVERLAY_SPACING, iz as f32 * OVERLAY_SPACING))
        })
    };

    for (i, pair) in sections.windows(2).enumerate() {
        let (a, b) = (&pair[0], &pair[1]);
        if held_at(i) == Some(ROAD_GAP) && held_at(i + 1) == Some(ROAD_GAP) {
            continue;
        }
        for pos in cells_around(a.pos.min(b.pos), a.pos.max(b.pos)) {
            let Some((t, lateral)) = strip_coordinates(pos, a, b) else {
                continue;
            };
            // The nearer cross-section decides the class; the margin blends.
            let near = if t < 0.5 { i } else { i + 1 };
            claim(
                pos,
                lateral.abs(),
                a.height + (b.height - a.height) * t,
                surfaces[near],
                margins[i] + (margins[i + 1] - margins[i]) * t,
            );
        }
    }

    // Rounded aprons past either end: the strip has no cross-section beyond
    // them, so a cell "behind" the first or "ahead" of the last falls off
    // with its plain distance from the end point.
    let last = sections.len() - 1;
    let ends: &[(usize, Vec2)] = if closed {
        &[]
    } else {
        &[
            (0, -(sections[1].pos - sections[0].pos).normalize_or_zero()),
            (
                last,
                (sections[last].pos - sections[last - 1].pos).normalize_or_zero(),
            ),
        ]
    };
    for &(end, outward) in ends {
        let s = &sections[end];
        for pos in cells_around(s.pos, s.pos) {
            let offset = pos - s.pos;
            if offset.dot(outward) >= 0.0 {
                claim(pos, offset.length(), s.height, surfaces[end], margins[end]);
            }
        }
    }

    for ((ix, iz), c) in claims {
        let weight = corridor_weight(c.reach, half_width, c.margin);
        if weight <= 0.0 {
            continue;
        }
        let (x, z) = (ix as f32 * OVERLAY_SPACING, iz as f32 * OVERLAY_SPACING);
        // A cell squarely inside one edge's drivable width can sit in
        // another edge's embankment: keep whichever claim is stronger (ties
        // keep the newer write, an arbitrary but deterministic tie-break).
        // `Overlay::set` itself stays an unconditional overwrite since
        // other callers rely on a plain write being able to lower a cell's
        // weight - this discipline is specific to the road network.
        let already_stronger = overlay
            .get(x, z)
            .is_some_and(|existing| existing.weight > weight);
        if already_stronger {
            continue;
        }
        overlay.set(
            x,
            z,
            OverlayCell {
                height: c.height,
                weight,
                surface: c.surface,
            },
        );
    }

    sections
}

/// Builds the overlay for every edge of `network` under `profile`, reading
/// `terrain` as pristine ground throughout - see [`stamp_edge`]'s doc
/// comment for why this returns a fresh [`Overlay`] rather than mutating
/// `terrain`'s own. [`crate::terrain::Terrain::new`] installs the result
/// via `*field.overlay_mut() = ...` right after constructing that pristine
/// `Terrain`.
pub(crate) fn stamp_network(
    terrain: &Terrain,
    network: &RoadNetwork,
    profile: &RoadProfile,
) -> Overlay {
    stamp_network_full(terrain, network, profile).overlay
}

/// [`stamp_network`], but also returns each edge's stations and smooth
/// cross-sections. The chunk mesher needs both: the stations for "which way
/// does the road run here" (`chunks::nearest_road_tangent`), and the
/// cross-sections to draw the ribbon (`crate::ribbon`) - taken from this
/// same pass rather than re-derived, so what is drawn can never disagree
/// with what was stamped.
pub(crate) fn stamp_network_full(
    terrain: &Terrain,
    network: &RoadNetwork,
    profile: &RoadProfile,
) -> StampedNetwork {
    let mut overlay = Overlay::new();
    let mut stations = Vec::with_capacity(network.edges.len());
    let mut sections = Vec::with_capacity(network.edges.len());
    for edge in &network.edges {
        let surface = stamp_edge(terrain, edge, profile, &mut overlay);
        stations.push(surface.stations);
        sections.push(surface.sections);
    }
    StampedNetwork {
        overlay,
        stations,
        sections,
    }
}
