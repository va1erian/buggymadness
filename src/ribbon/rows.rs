//! Building a ribbon from its rows, and per-row geometry queries.

use super::*;

impl Ribbon {
    /// Builds a ribbon `half_width` either side of `centreline` (already
    /// smooth and evenly spaced - one row per point), with columns no wider
    /// than `column_step` and no embankment. `None` if there aren't two
    /// usable points.
    #[cfg(test)]
    pub fn from_centreline(centreline: &[Vec2], half_width: f32, column_step: f32) -> Option<Self> {
        Self::from_centreline_with_bank(centreline, half_width, column_step, 0.0)
    }

    /// [`Self::from_centreline`] with an embankment `bank` metres wide
    /// (beyond the shoulder) either side.
    #[cfg(test)]
    pub fn from_centreline_with_bank(
        centreline: &[Vec2],
        half_width: f32,
        column_step: f32,
        bank: f32,
    ) -> Option<Self> {
        let mut points: Vec<Vec2> = Vec::with_capacity(centreline.len());
        for &p in centreline {
            if points.last().is_none_or(|&q| q.distance(p) > 1e-3) {
                points.push(p);
            }
        }
        let last = points.len().checked_sub(1)?;
        let rows: Vec<(Vec2, Vec2, f32)> = (0..points.len())
            .map(|i| {
                let tangent =
                    (points[(i + 1).min(last)] - points[i.saturating_sub(1)]).normalize_or_zero();
                (points[i], tangent.perp(), half_width + SHOULDER_BAND + bank)
            })
            .collect();
        Self::from_rows(&rows, half_width, column_step)
    }

    /// Builds a ribbon from cross-sections: each row is a centre point, the
    /// unit normal the section runs along, and the lateral distance at which
    /// the embankment ends (`>= half_width` - equal to it for no embankment
    /// and no shoulder). `None` if there are fewer than two rows.
    pub fn from_rows(
        rows: &[(Vec2, Vec2, f32)],
        half_width: f32,
        column_step: f32,
    ) -> Option<Self> {
        if rows.len() < 2 {
            return None;
        }
        let mut rows: Vec<Row> = rows
            .iter()
            .map(|&(centre, normal, extent)| Row {
                centre,
                normal,
                extent: extent.max(half_width),
            })
            .collect();

        // On the inside of a bend the cross-sections converge, and a verge
        // wider than the turn's radius would fold them over each other. Cap
        // each row's reach at a fraction of the radius the neighbouring
        // normals imply, never below a minimum verge.
        let n = rows.len();
        let caps: Vec<f32> = (0..n)
            .map(|i| {
                let (a, b) = (&rows[i.saturating_sub(1)], &rows[(i + 1).min(n - 1)]);
                let turn = a.normal.angle_between(b.normal).abs();
                let run = a.centre.distance(b.centre);
                if turn < 1e-4 || run < 1e-3 {
                    f32::INFINITY
                } else {
                    BANK_TURN_FRACTION * run / turn
                }
            })
            .collect();
        for (i, row) in rows.iter_mut().enumerate() {
            // The tightest cap among the row and its neighbours, so the
            // verge's outer edge does not jump from row to row either.
            let lo = i.saturating_sub(1);
            let hi = (i + 1).min(n - 1);
            let cap = caps[lo..=hi].iter().cloned().fold(f32::INFINITY, f32::min);
            let floor = (half_width + SHOULDER_BAND + MIN_BANK).min(row.extent);
            row.extent = row.extent.min(cap).max(floor);
        }

        let columns = ((2.0 * half_width / column_step).ceil() as usize).max(1);
        let mut min = Vec2::splat(f32::INFINITY);
        let mut max = Vec2::splat(f32::NEG_INFINITY);
        for row in &rows {
            for side in [-1.0, 1.0] {
                let p = row.centre + row.normal * (side * row.extent);
                min = min.min(p);
                max = max.max(p);
            }
        }
        let mut along = Vec::with_capacity(rows.len());
        let mut total = 0.0;
        for i in 0..rows.len() {
            if i > 0 {
                total += rows[i].centre.distance(rows[i - 1].centre);
            }
            along.push(total);
        }
        let covered = vec![false; rows.len()];
        let gaps = vec![false; rows.len()];
        let lower = vec![false; rows.len()];
        let over = vec![false; rows.len()];
        Some(Self {
            rows,
            half_width,
            columns,
            min,
            max,
            race: false,
            along,
            covered,
            gaps,
            lower,
            over,
        })
    }

    /// Marks the strips `first..last` of each span of `lower` as the lower
    /// stretch at a crossing, and of `over` as the upper stretch round it -
    /// see [`Ribbon`]'s `lower` and `over`.
    pub fn with_levels(mut self, lower: &[(usize, usize)], over: &[(usize, usize)]) -> Self {
        let strips = self.lower.len().saturating_sub(1);
        for (flags, spans) in [(&mut self.lower, lower), (&mut self.over, over)] {
            for &(first, last) in spans {
                let last = last.min(strips);
                if first < last {
                    flags[first..last].fill(true);
                }
            }
        }
        self
    }

    /// Whether the strip from row `row` to the next is the lower stretch at
    /// a crossing.
    pub fn is_lower(&self, row: usize) -> bool {
        self.lower.get(row).copied().unwrap_or(false)
    }

    /// Whether the strip from row `row` to the next is the upper stretch
    /// round a crossing.
    pub fn is_over(&self, row: usize) -> bool {
        self.over.get(row).copied().unwrap_or(false)
    }

    /// Marks the strips `first..last` of each span as covered by a
    /// structure - see [`Ribbon`]'s `covered`.
    pub fn with_covered(mut self, spans: &[(usize, usize)]) -> Self {
        let strips = self.covered.len().saturating_sub(1);
        for &(first, last) in spans {
            let last = last.min(strips);
            if first < last {
                self.covered[first..last].fill(true);
            }
        }
        self
    }

    /// Marks the strips `first..last` of each span as a jump's gap - see
    /// [`Ribbon`]'s `gaps`. A gap is covered too.
    pub fn with_gaps(mut self, spans: &[(usize, usize)]) -> Self {
        let strips = self.gaps.len().saturating_sub(1);
        for &(first, last) in spans {
            let last = last.min(strips);
            if first < last {
                self.gaps[first..last].fill(true);
            }
        }
        self.with_covered(spans)
    }

    /// Whether the strip from row `row` to the next is a jump's gap.
    pub fn is_gap(&self, row: usize) -> bool {
        self.gaps.get(row).copied().unwrap_or(false)
    }

    /// Whether the strip from row `row` to the next is covered.
    pub fn is_covered(&self, row: usize) -> bool {
        self.covered.get(row).copied().unwrap_or(false)
    }

    /// Marks this ribbon as the race circuit.
    pub fn into_race(mut self) -> Self {
        self.race = true;
        self
    }

    pub fn is_race(&self) -> bool {
        self.race
    }

    /// Total length along the row centres, in metres.
    pub fn length(&self) -> f32 {
        *self.along.last().unwrap_or(&0.0)
    }

    /// Rows whose centre lies within `margin` of the rectangle `min..max`.
    pub fn rows_near(&self, min: Vec2, max: Vec2, margin: f32) -> Vec<usize> {
        (0..self.rows.len())
            .filter(|&i| {
                let c = self.rows[i].centre;
                c.x >= min.x - margin
                    && c.x <= max.x + margin
                    && c.y >= min.y - margin
                    && c.y <= max.y + margin
            })
            .collect()
    }

    /// The signed turn per metre at row `i`, from its neighbours' normals.
    fn curvature_at(&self, i: usize) -> f32 {
        let n = self.rows.len();
        let (a, b) = (i.saturating_sub(3), (i + 3).min(n - 1));
        let run = self.along[b] - self.along[a];
        if run < 1e-3 {
            return 0.0;
        }
        self.rows[a].normal.angle_between(self.rows[b].normal) / run
    }

    /// Projects world point `p` onto the strip between two consecutive rows,
    /// searching only `candidates` (see [`Ribbon::rows_near`]).
    pub fn locate(&self, p: Vec2, candidates: &[usize]) -> Option<TrackPoint> {
        let mut best: Option<(f32, TrackPoint)> = None;
        for &i in candidates {
            if i + 1 >= self.rows.len() {
                continue;
            }
            let (a, b) = (&self.rows[i], &self.rows[i + 1]);
            let d = b.centre - a.centre;
            let len2 = d.length_squared();
            if len2 < 1e-9 {
                continue;
            }
            let t = ((p - a.centre).dot(d) / len2).clamp(0.0, 1.0);
            let centre = a.centre + d * t;
            let normal = a.normal.lerp(b.normal, t).normalize_or_zero();
            let offset = p - centre;
            let lateral = offset.dot(normal);
            // Distance along the road from the strip: zero inside it.
            let off_strip = (offset - normal * lateral).length();
            let score = off_strip * 4.0 + lateral.abs() * 0.01;
            if best.as_ref().is_none_or(|(s, _)| score < *s) {
                let curvature = self.curvature_at(i) * (1.0 - t) + self.curvature_at(i + 1) * t;
                best = Some((
                    score,
                    TrackPoint {
                        s: self.along[i] + (self.along[i + 1] - self.along[i]) * t,
                        lateral,
                        curvature,
                    },
                ));
            }
        }
        best.map(|(_, point)| point)
    }

    /// World-space bounding box.
    pub fn bounds(&self) -> (Vec2, Vec2) {
        (self.min, self.max)
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// The point `offset` metres across row `row` (positive towards the
    /// "left" outline), in `origin`-relative coordinates.
    pub(super) fn across(&self, row: usize, offset: f32, origin: Vec2) -> Vec2 {
        let r = &self.rows[row];
        r.centre + r.normal * offset - origin
    }

    /// The point `column / columns` of the way from the left outline to the
    /// right at row `row`, in `origin`-relative coordinates.
    pub(super) fn point(&self, row: usize, column: usize, origin: Vec2) -> Vec2 {
        // Outline endpoints are computed directly (not lerped) so the
        // outline is bit-identical wherever it is referenced from.
        let hw = self.half_width;
        let offset = if column == 0 {
            hw
        } else if column == self.columns {
            -hw
        } else {
            hw - 2.0 * hw * column as f32 / self.columns as f32
        };
        self.across(row, offset, origin)
    }

    /// The lateral distances, on one side, of the shoulder and embankment
    /// band boundaries at `row`: the road edge, the shoulder's edge, then out
    /// to the row's extent.
    pub(super) fn bank_offsets(&self, row: usize) -> [f32; 2 + BANK_FRACTIONS.len()] {
        let start = self.half_width + SHOULDER_BAND;
        let span = (self.rows[row].extent - start).max(0.0);
        let mut out = [0.0; 2 + BANK_FRACTIONS.len()];
        out[0] = self.half_width;
        out[1] = start;
        for (k, f) in BANK_FRACTIONS.iter().enumerate() {
            out[2 + k] = start + span * f;
        }
        out
    }

    /// The full width across row `row`, embankment included: left outer
    /// point and right outer point.
    pub(super) fn outer(&self, row: usize, origin: Vec2) -> [Vec2; 2] {
        let e = self.rows[row].extent;
        [self.across(row, e, origin), self.across(row, -e, origin)]
    }
}
