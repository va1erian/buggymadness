//! Walking out along the lap from a town, laying each side of the road
//! band by band, and scattering fields round the town's grid.

use super::*;

/// The kinds of country, outwards from a town.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Zone {
    Suburb,
    Commercial,
    Industrial,
    Farm,
}

/// How far out each kind of settlement's suburbs and trade reach, past the
/// end of its grid, and how far its country reaches in all, in metres.
pub(super) fn bands(kind: Kind) -> (f32, f32, f32) {
    match kind {
        Kind::Village => (90.0, 100.0, 520.0),
        Kind::Town => (200.0, 220.0, 720.0),
        Kind::City => (300.0, 320.0, 900.0),
    }
}

/// How likely the trade stretch is to start as strip malls rather than
/// industry, and to be there at all.
fn trade(kind: Kind) -> (f32, f32) {
    match kind {
        Kind::Village => (0.3, 0.55),
        Kind::Town => (0.55, 1.0),
        Kind::City => (0.6, 1.0),
    }
}

/// Gap between the end of a town's main street and its first parcel.
pub(super) const START_GAP: f32 = 18.0;

/// Fields scattered in a ring round a town's grid, off any road, so the
/// town stands in farmland on every side - not only along the lap. Laid
/// roughly square to the grid, each turned a little its own way.
pub(super) fn countryside(
    plan: &TownPlan,
    kind: Kind,
    rng: &mut Rng,
    claims: &mut Claims,
) -> Parcel {
    let mut out = Parcel::default();
    let (suburb, _, reach) = bands(kind);
    let frame = &plan.frame;
    let edge = Vec2::new(frame.u.1 - frame.u.0, frame.w.1 - frame.w.0).length() * 0.5;
    let tries = match kind {
        Kind::Village => 24,
        Kind::Town => 36,
        Kind::City => 48,
    };
    for _ in 0..tries {
        let out_by = rng.range(suburb * 0.5, reach * 0.75);
        let p = frame.origin
            + Vec2::from_angle(rng.range(0.0, std::f32::consts::TAU)) * (edge + out_by);
        let turn = rng.range(-0.3, 0.3)
            + if rng.next_f32() < 0.5 {
                0.0
            } else {
                std::f32::consts::FRAC_PI_2
            };
        let along = Vec2::from_angle(frame.axis.to_angle() + turn);
        let plot = Plot {
            origin: p,
            along,
            back: perp(along),
            front: 0.0,
        };
        let width = rng.range(50.0, 120.0);
        parcels::fields(&mut out, plot, width, 0.0, rng, claims);
    }
    out
}

/// One side of the road, walked outwards from a town.
pub(super) struct Walk<'a> {
    pub(super) sections: &'a [CrossSection],
    pub(super) s: &'a [f32],
    pub(super) total: f32,
    /// Arc length along the lap where the walk starts.
    pub(super) start: f32,
    /// Which way along the lap it walks, `1.0` or `-1.0`.
    pub(super) dir: f32,
    /// Which side of the road, along the sections' normals or against.
    pub(super) side: f32,
    pub(super) limit: f32,
    /// Where the suburbs and then the trade stretch end, out from `start`.
    pub(super) bands: (f32, f32),
}

impl Walk<'_> {
    /// The cross-section `d` metres out along the walk.
    fn section(&self, d: f32) -> (usize, &CrossSection) {
        let at = (self.start + self.dir * d).rem_euclid(self.total);
        let i = index_at(self.s, at);
        (i, &self.sections[i])
    }

    /// The plot whose frontage runs from `d` to `d + width` along the walk,
    /// or `None` where the road there is a bridge, a tunnel or a fork.
    fn plot(&self, terrain: &Terrain, d: f32, width: f32) -> Option<Plot> {
        let (i, mid) = self.section(d + width * 0.5);
        let mut embankment = 0.0f32;
        for k in 0..=4 {
            let (_, section) = self.section(d + width * k as f32 / 4.0);
            if terrain.structures().spans(section.pos, 25.0) {
                return None;
            }
            embankment = embankment.max(section.extent);
        }
        let n = self.sections.len();
        let tangent =
            self.sections[(i + 1).min(n - 1)].pos - self.sections[i.saturating_sub(1)].pos;
        let along = (tangent * self.dir).normalize_or(perp(mid.normal));
        Some(Plot {
            origin: mid.pos,
            along,
            back: mid.normal * self.side,
            front: embankment.max(PAVEMENT) + 1.5,
        })
    }

    /// Lays this side's parcels, band by band.
    pub(super) fn lay(&self, rng: &mut Rng, kind: Kind, claims: &mut Claims) -> Parcel {
        let mut out = Parcel::default();
        let (malls, trades) = trade(kind);
        let has_trade = rng.next_f32() < trades;
        let mut trade_zone = if rng.next_f32() < malls {
            Zone::Commercial
        } else {
            Zone::Industrial
        };
        // A village's houses come in ones and twos; a town's line the road.
        let has_suburb = kind != Kind::Village || rng.next_f32() < 0.7;
        let mut last_farm = f32::MIN;
        let mut d = rng.range(0.0, 12.0);
        while d < self.limit {
            let zone = if d < self.bands.0 && has_suburb {
                Zone::Suburb
            } else if d < self.bands.1 && has_trade {
                if rng.next_f32() < 0.3 {
                    trade_zone = match trade_zone {
                        Zone::Commercial => Zone::Industrial,
                        _ => Zone::Commercial,
                    };
                }
                trade_zone
            } else {
                Zone::Farm
            };
            // Now and then a stretch of open ground, more of it further out.
            let open = 0.06 + 0.12 * (d / self.limit.max(1.0));
            if rng.next_f32() < open {
                d += rng.range(20.0, 60.0);
                continue;
            }
            let farmstead = zone == Zone::Farm && d - last_farm > 260.0 && rng.next_f32() < 0.25;
            let full = parcels::width(zone, farmstead, rng);
            if d + full > self.limit {
                break;
            }
            // Trade and fields want a big patch of open ground; where there
            // is none, a smaller mall, a single shed or a smaller field will do.
            let tries: &[f32] = match zone {
                Zone::Suburb => &[1.0],
                _ if farmstead => &[1.0],
                _ => &[1.0, 0.6],
            };
            let mut laid = None;
            let mut width = full;
            for &share in tries {
                width = (full * share).max(40.0).min(full);
                laid = self
                    .plot(claims.terrain, d, width)
                    .and_then(|plot| parcels::lay(zone, farmstead, plot, width, rng, claims));
                if laid.is_some() {
                    break;
                }
            }
            match laid {
                Some(parcel) => {
                    if farmstead {
                        last_farm = d;
                    }
                    out.buildings.extend(parcel.buildings);
                    out.props.extend(parcel.props);
                    out.lots.extend(parcel.lots);
                    d += width + parcels::gap(zone, rng);
                }
                None => d += 10.0,
            }
        }
        out
    }
}
