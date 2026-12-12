//! The routed lap as a dense polyline, and the geometry set pieces are cut from it with.

use macroquad::math::Vec2;

use super::STEP;

/// The routed lap as a dense polyline, with arc lengths.
pub(crate) struct Lap {
    pub(crate) points: Vec<Vec2>,
    pub(crate) s: Vec<f32>,
}

impl Lap {
    pub(crate) fn new(points: &[Vec2]) -> Self {
        let points = crate::world::road_geometry::fit_closed(points, STEP);
        let mut s = vec![0.0];
        for pair in points.windows(2) {
            s.push(s.last().unwrap() + pair[0].distance(pair[1]));
        }
        Self { points, s }
    }

    pub(crate) fn len(&self) -> usize {
        self.points.len()
    }

    /// The first point at least `distance` along the lap past `i`, without
    /// running past its last point.
    pub(crate) fn ahead(&self, i: usize, distance: f32) -> Option<usize> {
        (i..self.len()).find(|&j| self.s[j] - self.s[i] >= distance)
    }

    /// The last point at least `distance` back along the lap from `i`.
    pub(crate) fn behind(&self, i: usize, distance: f32) -> Option<usize> {
        (0..=i).rev().find(|&j| self.s[i] - self.s[j] >= distance)
    }

    /// The lap points within `distance` of point `i` along the lap, going
    /// `forward` or back and round the loop past its ends, each with its
    /// distance from `i`.
    pub(crate) fn walk(&self, i: usize, distance: f32, forward: bool) -> Vec<(usize, f32)> {
        let n = self.len();
        let mut out = Vec::new();
        let (mut k, mut d) = (i, 0.0);
        for _ in 1..n {
            let next = if forward {
                (k + 1) % n
            } else {
                (k + n - 1) % n
            };
            d += self.points[k].distance(self.points[next]);
            if d > distance {
                break;
            }
            out.push((next, d));
            k = next;
        }
        out
    }

    /// The first point at least `chord` metres in a straight line from `i`,
    /// if the lap gets there within `1.6 * chord` of arc.
    pub(crate) fn chord(&self, i: usize, chord: f32) -> Option<usize> {
        let a = self.points[i];
        (i + 1..self.len())
            .take_while(|&j| self.s[j] - self.s[i] <= chord * 1.6)
            .find(|&j| self.points[j].distance(a) >= chord)
    }
}

/// The arc-length spans the lap points `walked` (from [`Lap::walk`]) cover,
/// split where they run round past the loop's ends.
pub(crate) fn spans(lap: &Lap, walked: &[(usize, f32)]) -> Vec<(f32, f32)> {
    let mut out: Vec<(f32, f32)> = Vec::new();
    let mut prev: Option<usize> = None;
    for &(k, _) in walked {
        let s = lap.s[k];
        match (prev, out.last_mut()) {
            (Some(p), Some(span)) if p.abs_diff(k) == 1 => {
                span.0 = span.0.min(s);
                span.1 = span.1.max(s);
            }
            _ => out.push((s, s)),
        }
        prev = Some(k);
    }
    out
}

/// `nodes` as a polyline every `step` metres, each interior node's corner
/// rounded into an arc of the radius given for it (`0.0` leaves it sharp).
/// A radius too big for the legs either side is cut down to fit.
pub(crate) fn round_corners(nodes: &[Vec2], radii: &[f32], step: f32) -> Vec<Vec2> {
    let n = nodes.len();
    let mut out = vec![nodes[0]];
    let push_line = |out: &mut Vec<Vec2>, to: Vec2| {
        let from = *out.last().unwrap();
        let count = (from.distance(to) / step).ceil().max(1.0) as usize;
        for k in 1..=count {
            out.push(from.lerp(to, k as f32 / count as f32));
        }
    };
    for i in 1..n - 1 {
        let (a, b, c) = (nodes[i - 1], nodes[i], nodes[i + 1]);
        let (din, dout) = ((b - a).normalize_or_zero(), (c - b).normalize_or_zero());
        let turn = din.perp_dot(dout).atan2(din.dot(dout));
        if radii[i] <= 0.0 || turn.abs() < 1e-3 {
            push_line(&mut out, b);
            continue;
        }
        let room = (b.distance(a) * 0.5).min(b.distance(c) * 0.5);
        let tangent = (radii[i] * (turn.abs() * 0.5).tan()).min(room);
        let radius = tangent / (turn.abs() * 0.5).tan();
        push_line(&mut out, b - din * tangent);
        let centre = b - din * tangent + din.perp() * radius * turn.signum();
        let count = ((radius * turn.abs()) / step).ceil().max(1.0) as usize;
        let from = out.last().copied().unwrap() - centre;
        for k in 1..=count {
            out.push(centre + Vec2::from_angle(turn * k as f32 / count as f32).rotate(from));
        }
    }
    push_line(&mut out, nodes[n - 1]);
    out
}
