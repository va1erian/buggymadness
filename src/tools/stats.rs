//! Geometry, road network and settlement statistics printed for a seed.

use super::*;
use crate::chunks::{ChunkCache, ChunkSpec};
use crate::terrain::Terrain;
use crate::tuning::Tuning;
use crate::world::roads;
use crate::MAX_BATCH_VERTICES;
use crate::{gfx, world};

/// Prints chunk mesh geometry stats over the primed streaming radius, for
/// weighing scenery changes (trees, in particular) against the batch buffer
/// (`MAX_BATCH_VERTICES`/`MAX_BATCH_INDICES` above) and the per-mesh `u16`
/// index ceiling `mesh.rs` documents - both quiet failure modes a triangle
/// count alone would not surface, since a mesh past either just renders
/// wrong or drops geometry rather than panicking.
pub(crate) fn geom_stats(seed: u64) {
    let terrain = Terrain::new(seed);
    let sun = gfx::sun_direction(34.0, 63.0);
    let tuning = Tuning::load();
    // Centred on the baked area, which holds the lap.
    let (lo, hi) = terrain.field().bounds();
    let centre = (lo + hi) * 0.5;
    let centre = Vec3::new(centre.x, 0.0, centre.y);

    let near_spec = ChunkSpec::lod0_tuned(
        tuning.near_view_radius.round() as i32,
        tuning.scenery_view_radius,
    )
    .with_trees(tuning.tree_radius());
    let mut near = ChunkCache::with_spec(terrain.seed, sun, near_spec);
    near.prime(&terrain, centre, sun);

    let far_spec = ChunkSpec::lod1_tuned(
        tuning.far_view_radius.round() as i32,
        tuning.far_height_bias,
        tuning.far_height_bias_steep,
        near_spec.radius as f32 * near_spec.tile_size,
    )
    .with_trees(tuning.tree_radius());
    let mut far = ChunkCache::with_spec(terrain.seed, sun, far_spec);
    far.prime(&terrain, centre, sun);

    println!("geometry stats for seed {seed}");
    // Per-LOD level, not just a combined total: the near and far rings carry
    // very different per-tile costs (full tessellation + scenery vs. coarse
    // terrain-only), so a regression confined to one ring would wash out
    // against the other's much larger tile count in a single blended number.
    print_mesh_stats("LOD0 (near ring)", near.meshes());
    print_mesh_stats("LOD1 (far ring)", far.meshes());
    print_mesh_stats("combined", near.meshes().chain(far.meshes()));
}

/// Prints the same total/average/largest breakdown [`geom_stats`] has always
/// reported, against whatever mesh set the caller hands it - one LOD level,
/// or several chained together for a combined total.
fn print_mesh_stats<'a>(label: &str, meshes: impl Iterator<Item = &'a Mesh>) {
    let mut chunk_count = 0usize;
    let mut total_vertices = 0usize;
    let mut total_indices = 0usize;
    let mut max_vertices = 0usize;
    let mut max_indices = 0usize;

    for mesh in meshes {
        chunk_count += 1;
        total_vertices += mesh.vertices.len();
        total_indices += mesh.indices.len();
        max_vertices = max_vertices.max(mesh.vertices.len());
        max_indices = max_indices.max(mesh.indices.len());
    }

    println!("  {label}: {chunk_count} chunks");
    println!(
        "    total   {total_vertices:>8} vertices  {total_indices:>8} indices  {:>10} triangles",
        total_indices / 3
    );
    println!(
        "    average {:>8} vertices  {:>8} indices per chunk",
        total_vertices / chunk_count.max(1),
        total_indices / chunk_count.max(1)
    );
    println!(
        "    largest {max_vertices:>8} vertices  {max_indices:>8} indices  \
         ({:.0}% of the {MAX_BATCH_VERTICES}-vertex batch buffer, \
         {:.0}% of the 65536-vertex u16 index ceiling)",
        max_vertices as f32 / MAX_BATCH_VERTICES as f32 * 100.0,
        max_vertices as f32 / 65536.0 * 100.0
    );
}

/// Prints [`world::roads`]'s routed network for `seed` under both cost
/// profiles and exits - the routing-only counterpart to `--geom-stats`, for
/// a pass with no mesh of its own yet to measure (#32 is what gives it
/// one). Reports what [`world::roads::generate`] actually produced: how
/// many sites of each kind, how many edges the minimum-spanning-tree-plus-
/// loops topology kept, and the network's total simplified length and
/// average edge cost - enough to sanity-check a change to the site
/// scoring, the cost weights, or the topology step without needing #32's
/// tessellation to exist first.
pub(crate) fn road_stats(seed: u64) {
    let args = super::world_args(seed);
    let terrain = Terrain::new(seed);
    println!("road network stats for seed {seed}");

    for profile in [&roads::GRADED, &roads::TRACK] {
        let network = roads::generate(&terrain, profile);

        let mut passes = 0usize;
        let mut fords = 0usize;
        let mut valley_floors = 0usize;
        for site in &network.sites {
            match site.kind {
                roads::SiteKind::Pass => passes += 1,
                roads::SiteKind::Ford => fords += 1,
                roads::SiteKind::ValleyFloor => valley_floors += 1,
            }
        }

        let total_length: f32 = network
            .edges
            .iter()
            .map(|e| {
                e.polyline
                    .windows(2)
                    .map(|w| w[0].distance(w[1]))
                    .sum::<f32>()
            })
            .sum();
        let total_cost: f32 = network.edges.iter().map(|e| e.cost).sum();
        let average_cost = if network.edges.is_empty() {
            0.0
        } else {
            total_cost / network.edges.len() as f32
        };

        let stamp_start = std::time::Instant::now();
        let overlay = world::road_geometry::stamp_network(&terrain, &network, profile);
        let stamp_seconds = stamp_start.elapsed().as_secs_f64();

        let nearest_site = network
            .sites
            .iter()
            .min_by(|a, b| a.pos.length().partial_cmp(&b.pos.length()).unwrap());

        println!(
            "  {}: {} sites (pass {passes}, ford {fords}, valley floor {valley_floors}), \
             {} edges, {total_length:.0} m total length, avg cost/edge {average_cost:.1}, \
             {} overlay cells stamped in {:.3} ms",
            profile.name,
            network.sites.len(),
            network.edges.len(),
            overlay.len(),
            stamp_seconds * 1000.0,
        );
        if let Some(site) = nearest_site {
            println!(
                "    nearest site to origin: {:?} at ({:.0}, {:.0}), {:.0} m away - see it now: \
                 {args} {}",
                site.kind,
                site.pos.x,
                site.pos.y,
                site.pos.length(),
                spawn_at_command(&terrain, site.pos),
            );
        }
    }
}

/// Prints every town the race circuit runs through - its kind, where it
/// lies along the lap, how many buildings of each use it has and how tall
/// they get - along with a `--spawn-at` command looking down each main
/// street, and how long building and padding them all took.
pub(crate) fn settlement_stats(seed: u64) {
    let args = super::world_args(seed);
    use world::settlements::Use;
    let start = std::time::Instant::now();
    let terrain = Terrain::new(seed);
    let total_seconds = start.elapsed().as_secs_f64();
    let towns = terrain.towns();

    println!("settlement stats for seed {seed}: {} towns", towns.len());
    for town in towns {
        let own = &town.buildings[..town.core];
        let count = |kind: Use| own.iter().filter(|b| b.kind == kind).count();
        let around = |kind: Use| {
            town.buildings[town.core..]
                .iter()
                .filter(|b| b.kind == kind)
                .count()
        };
        let tallest = own.iter().map(|b| b.floors).max().unwrap_or(0);
        let footprint: f32 = own.iter().map(|b| b.half.x * b.half.y * 4.0).sum();
        println!(
            "  {} ({}): {:.0}-{:.0} m along the lap, {} buildings ({} houses, {} shops, {} blocks, {} churches), up to {} floors, {:.0} m^2 built, reaching {:.0} m from the road",
            town.name,
            town.kind.label(),
            town.span.0,
            town.span.1,
            own.len(),
            count(Use::House),
            count(Use::Shop),
            count(Use::Block),
            count(Use::Church),
            tallest,
            footprint,
            town.reach,
        );
        let lots = |pick: fn(world::settlements::Cover) -> bool| {
            town.lots.iter().filter(|l| pick(l.cover)).count()
        };
        println!(
            "    outskirts: {} homes on their lawns, {} strip malls, {} hangars round {} yards, {} farmsteads, {} fields, {} props",
            lots(|c| c == world::settlements::Cover::Lawn),
            around(Use::Mall),
            around(Use::Hangar),
            lots(|c| c == world::settlements::Cover::Hardstand),
            around(Use::Barn),
            lots(|c| matches!(c, world::settlements::Cover::Field(_))),
            town.props.len(),
        );
        for (kind, what) in [
            (Use::Mall, "strip mall"),
            (Use::Hangar, "industrial unit"),
            (Use::Barn, "farmstead"),
        ] {
            if let Some(b) = town.buildings[town.core..].iter().find(|b| b.kind == kind) {
                // From its street side, off to one corner and a little up.
                let eye = b.centre + b.front * (b.half.y + 40.0) + b.along * 20.0;
                let eye = Vec3::new(eye.x, terrain.height(eye.x, eye.y) + 12.0, eye.y);
                let look = Vec3::new(b.centre.x, b.base + 4.0, b.centre.y) - eye;
                println!(
                    "    see its {what}: {args} --spawn-at {:.0},{:.1},{:.0},{:.0},{:.0}",
                    eye.x,
                    eye.y,
                    eye.z,
                    look.z.atan2(look.x).to_degrees(),
                    (look.y / look.length()).asin().to_degrees()
                );
            }
        }
        let street = &town.spine[town.spine.len() / 2];
        println!(
            "    see it now: {args} {}",
            spawn_at_command(&terrain, street.pos)
        );
        // From a driver's eye at the edge of town, looking down the street.
        let (from, to) = (&town.spine[2], &town.spine[town.spine.len() / 3]);
        let eye = Vec3::new(from.pos.x, from.height + 2.2, from.pos.y);
        let look = Vec3::new(to.pos.x, to.height + 1.5, to.pos.y) - eye;
        println!(
            "    drive in: {args} --spawn-at {:.0},{:.1},{:.0},{:.0},{:.0}",
            eye.x,
            eye.y,
            eye.z,
            look.z.atan2(look.x).to_degrees(),
            (look.y / look.length()).asin().to_degrees()
        );
    }

    let adapt_start = std::time::Instant::now();
    let pad_overlay = world::terrain_adapt::adapt(&terrain, &world::settlements::footprints(towns));
    let adapt_seconds = adapt_start.elapsed().as_secs_f64();
    println!(
        "  {} pad overlay cells re-stamped in {:.3} ms across every building; whole world in {:.0} ms",
        pad_overlay.len(),
        adapt_seconds * 1000.0,
        total_seconds * 1000.0
    );
}
