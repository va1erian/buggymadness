//! Road geometry: turning a [`super::roads::RoadNetwork`]'s routed edges
//! into an actual shape stamped into the terrain.
//!
//! #31 only ever answers "where does the network go and roughly what does
//! it cost" - its raw path is a staircase of 16 m routing-grid steps,
//! Douglas-Peucker-simplified but still a polyline with hard corners, not a
//! road anything could actually be driven along at speed. This module is
//! what makes it one:
//!
//! 1. [`fit_and_resample`] fits a Catmull-Rom spline through the simplified
//!    path and resamples it at a fixed arc-length step, trading the raw
//!    polyline's corners for a smooth curve.
//! 2. [`relax_curvature`] iteratively pulls any point whose turn is tighter
//!    than the profile's `max_curvature` towards the chord between its
//!    neighbours, the same kind of local relaxation
//!    [`crate::world::erosion`]'s thermal pass uses to cap slope at the
//!    repose angle, applied to curvature along a 1D curve instead of slope
//!    over a 2D height field.
//! 3. [`relax_grade`] does the equivalent along the longitudinal height
//!    profile once the final `(x, z)` positions are settled, capping grade
//!    at the profile's `max_grade` - the same bound the A* solver already
//!    used to rule out an infeasible step outright, now enforced on the
//!    smoothed, continuous profile rather than only at the coarse routing
//!    grid's own 16 m stations.
//! 4. [`cross_sections`] fits a second, smooth curve (height included)
//!    through the relaxed stations and cuts it into cross-sections every
//!    [`CROSS_SECTION_STEP`] metres; [`stamp_edge`] then stamps the strips
//!    between consecutive ones - flat across the carriageway, continuous
//!    along it - at the overlay's own 0.5 m resolution: full
//!    override (`weight = 1`) within the profile's `half_width`, smoothstep
//!    down to `0` over an embankment margin beyond it - a fixed floor
//!    ([`EMBANKMENT_MARGIN`]) widened per station to whatever
//!    [`embankment_margin_for`] says that station's own cut or fill
//!    actually needs to stay a real, drivable-looking batter rather than
//!    a cliff - so a drive off the shoulder feels a graceful verge, not a
//!    shelf.
//!
//! Curvature is tied to `crate::vehicle`'s own tyre grip limit (see
//! [`super::roads::max_curvature_for_design_speed`]) rather than picked by
//! eye: the tightest turn a profile's road allows is exactly the tightest
//! turn the tyre model can actually hold at that profile's assumed cruising
//! speed, which is what
//! makes a finished road "drivable at speed by construction" the way the
//! issue asks for, not merely curvy-looking.
//!
//! # What this module does not do
//!
//! The race circuit's own bridges and tunnels are built by
//! [`super::structures`]. The network's roads get none: their bridges and
//! culverts (the issue's own "where fill exceeds a threshold or the line
//! crosses water" case) are left to #37, further down the milestone. A station that lands on ground the *original* terrain
//! considers underwater is still stamped - flat, at the relaxed profile's
//! own height, tagged [`ROAD_BRIDGE`] - so a crossing reads as a raised
//! causeway instead of a road that dips underwater, but nothing here builds
//! a deck mesh or gives it collision of its own; a wheel still resolves
//! against the stamped terrain height the way it does everywhere else.
//!
//! # Determinism
//!
//! Edges are stamped in [`super::roads::RoadNetwork::edges`]'s own fixed
//! order (already deterministic - see that module). [`super::overlay::Overlay::set`]
//! is a last-writer-wins overwrite with no blending, so where two edges'
//! corridors physically overlap, whichever was stamped later wins outright
//! at the shared cells - acceptable for now (the network's own topology
//! rarely doubles back on itself at this site density) but worth knowing if
//! a future seed's road ever visibly "cuts off" another one crossing it.

use std::collections::BTreeMap;

use macroquad::math::{Vec2, Vec3};

use super::roads::{RoadEdge, RoadNetwork, RoadProfile};
use super::{Overlay, OverlayCell};
use crate::terrain::Terrain;

mod circuit_plan;
mod closed;
mod crossings;
mod levels;
mod section;
mod spline;
mod spur;
mod stamp;
mod stations;
mod surface;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod unit_tests;

pub(crate) use circuit_plan::*;
pub(crate) use closed::*;
pub(crate) use crossings::*;
pub(crate) use levels::*;
pub(crate) use section::*;
pub(crate) use spline::*;
pub(crate) use spur::*;
pub(crate) use stamp::*;
pub(crate) use stations::*;
pub(crate) use surface::*;
