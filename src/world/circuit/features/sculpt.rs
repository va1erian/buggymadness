//! Landforms raised under the set pieces: a spur for a hairpin to climb, a
//! blind crest for a corkscrew to drop off, and a terraced cliff for
//! switchbacks to scale - added into the world's height residual.

use macroquad::math::Vec2;

use super::zone::{smoothstep, Zone};
use crate::world::WorldField;

/// One landform, as a height added to the ground.
#[derive(Clone, Debug)]
pub(crate) enum Sculpt {
    Ridge(Ridge),
    /// A cliff, with the ridge the lap runs on away from its top.
    Cliff {
        cliff: Cliff,
        ridge: Ridge,
    },
}

impl Sculpt {
    /// Height added at `p`, in metres.
    pub(crate) fn delta(&self, p: Vec2) -> f32 {
        match self {
            Sculpt::Ridge(ridge) => ridge.delta(p),
            Sculpt::Cliff { cliff, ridge } => {
                // The ridge only rises once the cliff is climbed: below its
                // top the terraces are the cliff's own.
                let u = cliff.frame.local(p).x;
                let gate =
                    smoothstep((u - cliff.top() - 0.3 * cliff.spacing) / (0.5 * cliff.spacing));
                cliff.delta(p).max(ridge.delta(p) * gate)
            }
        }
    }

    /// World-space rectangle outside which [`Self::delta`] is zero.
    pub(crate) fn bounds(&self) -> (Vec2, Vec2) {
        match self {
            Sculpt::Ridge(ridge) => ridge.bounds(),
            Sculpt::Cliff { cliff, ridge } => {
                let (a, b) = (cliff.bounds(), ridge.bounds());
                (a.0.min(b.0), a.1.max(b.1))
            }
        }
    }
}

/// High ground following a line of samples: each raises the ground by its
/// height out to `inner` metres, easing to nothing by `outer`, and the
/// highest of them wins.
#[derive(Clone, Debug)]
pub(crate) struct Ridge {
    samples: Vec<(Vec2, f32)>,
    inner: f32,
    outer: f32,
    lo: Vec2,
    hi: Vec2,
}

impl Ridge {
    pub(crate) fn new(samples: Vec<(Vec2, f32)>, inner: f32, outer: f32) -> Self {
        let lo = samples
            .iter()
            .fold(Vec2::splat(f32::MAX), |a, s| a.min(s.0))
            - outer;
        let hi = samples
            .iter()
            .fold(Vec2::splat(f32::MIN), |a, s| a.max(s.0))
            + outer;
        Self {
            samples,
            inner,
            outer,
            lo,
            hi,
        }
    }

    pub(crate) fn delta(&self, p: Vec2) -> f32 {
        if p.cmplt(self.lo).any() || p.cmpgt(self.hi).any() {
            return 0.0;
        }
        let reach = self.outer * self.outer;
        let mut best = 0.0f32;
        for &(q, h) in &self.samples {
            if h <= best {
                continue;
            }
            let d2 = p.distance_squared(q);
            if d2 >= reach {
                continue;
            }
            let k = 1.0 - smoothstep((d2.sqrt() - self.inner) / (self.outer - self.inner));
            best = best.max(h * k);
        }
        best
    }

    fn bounds(&self) -> (Vec2, Vec2) {
        (self.lo, self.hi)
    }
}

/// Width of the level bench each switchback's tier is cut along, either side
/// of its centreline, in metres.
const BENCH: f32 = 14.0;
/// How deep, across the cliff, the bare face either side of the switchbacks
/// is, in metres.
const SHEER: f32 = 22.0;
/// How far either side of the switchbacks the cliff runs at full height
/// before falling away, and over how far it falls, in metres.
const WING: f32 = 60.0;
const WING_FADE: f32 = 150.0;
/// Over how far the high ground behind the cliff falls away, in metres.
const BACK_FADE: f32 = 160.0;

/// A cliff climbed by switchbacks: `tiers` legs, `spacing` apart up the
/// face and `width` long, stacked from the frame's origin (the corner at the
/// foot of the climb) along its axis, the first leg leaving to the `side`.
/// Each tier sits on a bench at the height the road will be when it gets
/// there, and between benches the ground stands up in a near-sheer band.
#[derive(Clone, Debug)]
pub(crate) struct Cliff {
    pub(crate) frame: Zone,
    pub(crate) side: f32,
    pub(crate) tiers: usize,
    pub(crate) spacing: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
}

impl Cliff {
    /// `u` of the top tier.
    pub(crate) fn top(&self) -> f32 {
        (self.tiers - 1) as f32 * self.spacing
    }

    /// The climb's length along its unrounded centreline, in metres.
    fn climb(&self) -> f32 {
        (self.tiers - 1) as f32 * (self.width + self.spacing)
    }

    /// The centreline's corners, in the frame (`w` already mirrored by
    /// `side`), from the foot of the climb to the top.
    pub(crate) fn nodes(&self) -> Vec<Vec2> {
        let (half, s) = (self.width * 0.5, self.spacing);
        let mut nodes = vec![Vec2::ZERO, Vec2::new(0.0, half)];
        for k in 1..self.tiers {
            let start = if k % 2 == 1 { half } else { -half };
            let end = if k == self.tiers - 1 { 0.0 } else { -start };
            nodes.push(Vec2::new(k as f32 * s, start));
            nodes.push(Vec2::new(k as f32 * s, end));
        }
        for n in &mut nodes {
            n.y *= self.side;
        }
        nodes
    }

    /// The height the road is at on tier `k` where it passes `w` (unmirrored).
    fn tier_height(&self, k: usize, w: f32) -> f32 {
        let half = self.width * 0.5;
        let w = w.clamp(-half, half);
        let along = if k == 0 {
            w.clamp(0.0, half)
        } else {
            let start = if k % 2 == 1 { half } else { -half };
            let from = half + (k - 1) as f32 * self.width + k as f32 * self.spacing;
            let run = (w - start).abs();
            from + if k == self.tiers - 1 {
                run.min(half)
            } else {
                run
            }
        };
        self.height * along / self.climb()
    }

    /// The terraced face at `(u, w)`, before it is faded out to the sides.
    fn terraces(&self, u: f32, w: f32) -> f32 {
        let s = self.spacing;
        let (foot, crown) = (-0.6 * s, self.top() + 0.6 * s);
        if u <= foot {
            return 0.0;
        }
        if u >= crown {
            return self.height;
        }
        let mut lower = (foot, 0.0);
        for k in 0..=self.tiers {
            let upper = if k == self.tiers {
                (crown, self.height)
            } else {
                (k as f32 * s, self.tier_height(k, w))
            };
            if u <= upper.0 {
                let gap = upper.0 - lower.0;
                let bench = (BENCH / gap).min(0.45);
                let t = smoothstep(((u - lower.0) / gap - bench) / (1.0 - 2.0 * bench));
                return lower.1 + (upper.1 - lower.1) * t;
            }
            lower = upper;
        }
        self.height
    }

    pub(crate) fn delta(&self, p: Vec2) -> f32 {
        let l = self.frame.local(p);
        let (u, w) = (l.x, l.y * self.side);
        let half = self.width * 0.5;
        let middle = self.top() * 0.5;
        let sheer = self.height * smoothstep((u - middle + SHEER * 0.5) / SHEER);
        let climb = 1.0 - smoothstep((w.abs() - half - 25.0) / 60.0);
        let body = sheer + (self.terraces(u, w) - sheer) * climb;
        let wings = 1.0 - smoothstep((w.abs() - half - WING) / WING_FADE);
        let crown = self.top() + 0.6 * self.spacing;
        let back = 1.0 - smoothstep((u - crown) / BACK_FADE);
        body * wings * back
    }

    /// The box holding the cliff and its wings.
    pub(crate) fn footprint(&self) -> Zone {
        let reach = self.width * 0.5 + WING + WING_FADE;
        Zone::boxed(
            self.frame.origin,
            self.frame.axis,
            (
                -0.6 * self.spacing,
                self.top() + 0.6 * self.spacing + BACK_FADE,
            ),
            (-reach, reach),
        )
    }

    /// The climb itself and its bare face either side: the ground nothing
    /// else may be built on. The wings beyond are kept clear by what they
    /// would lift.
    pub(crate) fn face(&self) -> Zone {
        let reach = self.width * 0.5 + 90.0;
        Zone::boxed(
            self.frame.origin,
            self.frame.axis,
            (
                -0.6 * self.spacing - 30.0,
                self.top() + 0.6 * self.spacing + 40.0,
            ),
            (-reach, reach),
        )
    }

    fn bounds(&self) -> (Vec2, Vec2) {
        self.footprint().bounds()
    }
}

/// Adds every sculpt's height into `field`'s height residual.
pub(crate) fn apply(field: &mut WorldField, sculpts: &[Sculpt]) {
    let grid = field.height_residual_mut();
    let n = grid.resolution();
    for sculpt in sculpts {
        let (lo, hi) = sculpt.bounds();
        let (min, max) = (
            grid.centre() - Vec2::splat(grid.half_extent()),
            grid.centre() + Vec2::splat(grid.half_extent()),
        );
        let (lo, hi) = (lo.max(min), hi.min(max));
        let (Some(a), Some(b)) = (grid.index_at(lo.x, lo.y), grid.index_at(hi.x, hi.y)) else {
            continue;
        };
        for iz in a.1..=b.1.min(n - 1) {
            for ix in a.0..=b.0.min(n - 1) {
                let (x, z) = grid.world_pos(ix, iz);
                let delta = sculpt.delta(Vec2::new(x, z));
                if delta.abs() < 1e-3 {
                    continue;
                }
                let raised = grid.get_at(ix, iz) as f32 + delta * 100.0;
                grid.set_at(
                    ix,
                    iz,
                    raised.clamp(i16::MIN as f32, i16::MAX as f32) as i16,
                );
            }
        }
    }
}
