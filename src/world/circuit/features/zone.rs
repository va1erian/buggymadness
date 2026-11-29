//! Oriented boxes on the ground: where a set piece or a town stands, and the
//! curvature, grade and blur its stretch of the lap is built to.

use macroquad::math::Vec2;

/// `t` eased from 0 to 1 with zero slope at both ends, clamped.
pub(crate) fn smoothstep(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// `(a, b)` mirrored by `side` (`1.0` or `-1.0`), kept in increasing order.
pub(crate) fn sided((a, b): (f32, f32), side: f32) -> (f32, f32) {
    let (a, b) = (a * side, b * side);
    (a.min(b), a.max(b))
}

/// A box on the ground in its own frame - `u` along `axis`, `w` to its left -
/// and what the lap through it may do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Zone {
    pub(crate) origin: Vec2,
    /// Unit vector along the box.
    pub(crate) axis: Vec2,
    pub(crate) u: (f32, f32),
    pub(crate) w: (f32, f32),
    /// Tightest turn the lap may take inside, 1 / radius.
    pub(crate) max_curvature: f32,
    /// Steepest it may climb inside, rise over run.
    pub(crate) max_grade: f32,
    /// Blur radius, in stations, of the lap's height profile inside: smaller
    /// keeps more of the ground's own shape.
    pub(crate) blur: usize,
}

impl Zone {
    /// A box that asks nothing special of the lap.
    pub(crate) fn boxed(origin: Vec2, axis: Vec2, u: (f32, f32), w: (f32, f32)) -> Self {
        Self {
            origin,
            axis,
            u,
            w,
            max_curvature: 0.0,
            max_grade: 0.0,
            blur: 8,
        }
    }

    /// The same box, letting the lap turn as tight as `radius` metres and
    /// climb `grade`, with its height profile blurred over `blur` stations.
    pub(crate) fn allowing(self, radius: f32, grade: f32, blur: usize) -> Self {
        Self {
            max_curvature: 1.0 / radius,
            max_grade: grade,
            blur,
            ..self
        }
    }

    /// `p` in the box's own `(u, w)` frame.
    pub(crate) fn local(&self, p: Vec2) -> Vec2 {
        let d = p - self.origin;
        Vec2::new(d.dot(self.axis), d.dot(self.axis.perp()))
    }

    /// A point given in the box's own frame, in the world.
    pub(crate) fn world(&self, l: Vec2) -> Vec2 {
        self.origin + self.axis * l.x + self.axis.perp() * l.y
    }

    /// How far `p` lies outside the box, `0.0` inside it.
    pub(crate) fn outside(&self, p: Vec2) -> f32 {
        let l = self.local(p);
        let du = (self.u.0 - l.x).max(l.x - self.u.1).max(0.0);
        let dw = (self.w.0 - l.y).max(l.y - self.w.1).max(0.0);
        Vec2::new(du, dw).length()
    }

    /// Whether `p` is in the box or within `margin` of it.
    pub(crate) fn contains(&self, p: Vec2, margin: f32) -> bool {
        self.outside(p) <= margin
    }

    /// `1.0` in the box, easing to `0.0` over `fade` metres outside it.
    pub(crate) fn weight(&self, p: Vec2, fade: f32) -> f32 {
        1.0 - smoothstep(self.outside(p) / fade.max(1e-3))
    }

    pub(crate) fn corners(&self) -> [Vec2; 4] {
        [
            self.world(Vec2::new(self.u.0, self.w.0)),
            self.world(Vec2::new(self.u.1, self.w.0)),
            self.world(Vec2::new(self.u.1, self.w.1)),
            self.world(Vec2::new(self.u.0, self.w.1)),
        ]
    }

    /// The box's world-space bounding rectangle, `(min, max)`.
    pub(crate) fn bounds(&self) -> (Vec2, Vec2) {
        let c = self.corners();
        let lo = c.iter().fold(Vec2::splat(f32::MAX), |a, &b| a.min(b));
        let hi = c.iter().fold(Vec2::splat(f32::MIN), |a, &b| a.max(b));
        (lo, hi)
    }

    /// Whether the two boxes come within `margin` of each other: a
    /// separating-axis test over both boxes' own axes.
    pub(crate) fn overlaps(&self, other: &Zone, margin: f32) -> bool {
        let (a, b) = (self.corners(), other.corners());
        [self.axis, self.axis.perp(), other.axis, other.axis.perp()]
            .iter()
            .all(|&axis| {
                let span = |c: &[Vec2; 4]| {
                    c.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| {
                        let d = p.dot(axis);
                        (lo.min(d), hi.max(d))
                    })
                };
                let ((a0, a1), (b0, b1)) = (span(&a), span(&b));
                a0 - margin < b1 && b0 - margin < a1
            })
    }
}
