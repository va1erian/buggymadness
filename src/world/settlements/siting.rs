//! Finding where each planned town's streets lie along the stamped circuit.

use super::*;

/// The index of the cross-section at arc length `target`, clamped to the
/// ends - `s` is increasing.
pub(super) fn index_at(s: &[f32], target: f32) -> usize {
    match s.binary_search_by(|v| v.total_cmp(&target)) {
        Ok(i) => i,
        Err(i) => i.min(s.len().saturating_sub(1)),
    }
}

/// The stretch of the circuit `sections` (a closed loop, before stamping)
/// each of `plans` runs along, in lap order. The lap runs through a town's
/// grid once, so that stretch is every section inside the grid.
pub(crate) fn site(plans: &[TownPlan], sections: &[CrossSection]) -> Vec<Site> {
    let s = arc_lengths(sections);
    let mut sites: Vec<Site> = plans
        .iter()
        .filter_map(|plan| {
            let mut inside = sections
                .iter()
                .zip(&s)
                .filter(|(c, _)| plan.frame.contains(c.pos, 0.0))
                .map(|(_, &s)| s);
            let first = inside.next()?;
            let last = inside.next_back().unwrap_or(first);
            Some(Site {
                kind: plan.kind,
                name: plan.name.clone(),
                span: (first, last),
                plan: plan.clone(),
            })
        })
        .collect();
    sites.sort_by(|a, b| a.span.0.total_cmp(&b.span.0));
    sites
}
