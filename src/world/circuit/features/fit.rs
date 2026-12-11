//! Choosing where a claim goes: the best-scoring start that fits with the rest.

use super::*;

/// The best-scoring claim `build` makes from any lap point that fits with
/// `claims`.
pub(super) fn best(
    terrain: &Terrain,
    lap: &Lap,
    claims: &[Claim],
    build: &(dyn Fn(usize) -> Option<Claim> + Sync),
) -> Option<Claim> {
    // Candidates are tried on a few threads: each only reads, and the best
    // is chosen by score and then by lap position, so the pick does not
    // depend on scheduling.
    let starts: Vec<usize> = (1..lap.len() - 1).step_by(TRY_EVERY).collect();
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
    let chunk = starts.len().div_ceil(threads).max(1);
    let found: Vec<Option<(usize, Claim)>> = std::thread::scope(|scope| {
        let handles: Vec<_> = starts
            .chunks(chunk)
            .map(|part| {
                scope.spawn(move || {
                    let mut best: Option<(usize, Claim)> = None;
                    for &i in part {
                        let Some(claim) = build(i) else { continue };
                        if fits(terrain, lap, claims, &claim).is_err() {
                            continue;
                        }
                        if best
                            .as_ref()
                            .is_none_or(|(_, b)| claim.score.total_cmp(&b.score).is_gt())
                        {
                            best = Some((i, claim));
                        }
                    }
                    best
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("set piece planning thread panicked"))
            .collect()
    });
    found
        .into_iter()
        .flatten()
        .reduce(|a, b| {
            if b.1.score.total_cmp(&a.1.score).is_gt() {
                b
            } else {
                a
            }
        })
        .map(|(_, claim)| claim)
}

/// Whether `claim` can be built: on dry ground inside the arena, clear of
/// every other claim, and with no other stretch of the lap running through
/// its ground, too close to its path or over its landform - or why not.
fn fits(terrain: &Terrain, lap: &Lap, claims: &[Claim], claim: &Claim) -> Result<(), &'static str> {
    let n = lap.len();
    if claim.lo == 0 || claim.hi + 1 >= n || claim.lo >= claim.hi || claim.path.len() < 2 {
        return Err("ends");
    }
    let length = lap.s[n - 1];
    let (g0, g1) = claim.guard;
    if g0 < 0.0 || g1 > length {
        return Err("ends");
    }
    for other in claims {
        let apart = g1 + GAP <= other.guard.0 || g0 >= other.guard.1 + GAP;
        if !apart || claim.footprint.overlaps(&other.footprint, 40.0) {
            return Err("other claim");
        }
        // Neither may build its landform under the other's path or ground.
        let lifts = |sculpt: &Option<Sculpt>, points: &[Vec2]| {
            sculpt
                .as_ref()
                .is_some_and(|s| points.iter().any(|&p| s.delta(p) > MAX_LIFT))
        };
        let under = |a: &Claim, b: &Claim| {
            let path: Vec<Vec2> = b.path.iter().step_by(4).copied().collect();
            lifts(&a.sculpt, &path) || lifts(&a.sculpt, &area(&b.footprint))
        };
        // Nor may either's path run through the other's ground or beside
        // its path: a town has no landform to catch that by.
        let crosses = claim.path.iter().step_by(2).any(|&p| {
            other.footprint.contains(p, 20.0)
                || other
                    .path
                    .iter()
                    .step_by(2)
                    .any(|q| q.distance_squared(p) < CLEARANCE * CLEARANCE)
        });
        if crosses {
            return Err("path crosses another claim");
        }
        if under(claim, other) || under(other, claim) {
            return Err("landform under another");
        }
    }
    let lift = |p: Vec2| {
        claim.sculpt.as_ref().map_or(0.0, |s| s.delta(p))
            + claims
                .iter()
                .filter_map(|c| c.sculpt.as_ref())
                .map(|s| s.delta(p))
                .sum::<f32>()
    };
    let limit = terrain.field().height_residual().half_extent() - 150.0;
    for &p in claim.path.iter().step_by(2) {
        if p.x.abs() > limit || p.y.abs() > limit {
            return Err("arena");
        }
        if terrain.height(p.x, p.y) + lift(p) < WATER_LEVEL + 1.5 {
            return Err("water");
        }
    }
    let (lo, hi) = claim.footprint.bounds();
    let (lo, hi) = (lo - CLEARANCE, hi + CLEARANCE);
    let path: Vec<Vec2> = claim.path.iter().step_by(2).copied().collect();
    for (j, &p) in lap.points.iter().enumerate().step_by(2) {
        let s = lap.s[j];
        if s >= g0 && s <= g1 {
            continue;
        }
        let raised = claim.raises.iter().any(|&(a, b)| s >= a && s <= b);
        if let Some(sculpt) = claim.sculpt.as_ref().filter(|_| !raised) {
            if sculpt.delta(p) > MAX_LIFT {
                return Err("lifts the lap");
            }
        }
        if s > g0 - JOINING && s < g1 + JOINING {
            continue;
        }
        if p.cmplt(lo).any() || p.cmpgt(hi).any() {
            continue;
        }
        if claim.footprint.contains(p, 25.0)
            || path
                .iter()
                .any(|q| q.distance_squared(p) < CLEARANCE * CLEARANCE)
        {
            return Err("lap too close");
        }
    }
    Ok(())
}

/// Points spread over `zone`'s box, for checking what lies under it.
fn area(zone: &Zone) -> Vec<Vec2> {
    const SAMPLES: usize = 6;
    (0..(SAMPLES + 1) * (SAMPLES + 1))
        .map(|k| {
            let t =
                Vec2::new((k % (SAMPLES + 1)) as f32, (k / (SAMPLES + 1)) as f32) / SAMPLES as f32;
            zone.world(Vec2::new(
                zone.u.0 + (zone.u.1 - zone.u.0) * t.x,
                zone.w.0 + (zone.w.1 - zone.w.0) * t.y,
            ))
        })
        .collect()
}
