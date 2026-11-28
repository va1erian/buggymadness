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

    let near_spec = ChunkSpec::lod0_tuned(
        tuning.near_view_radius.round() as i32,
        tuning.scenery_view_radius,
    );
    let mut near = ChunkCache::with_spec(terrain.seed, sun, near_spec);
    near.prime(&terrain, Vec3::ZERO, sun);

    let far_spec = ChunkSpec::lod1_tuned(
        tuning.far_view_radius.round() as i32,
        tuning.far_height_bias,
        tuning.far_height_bias_steep,
        near_spec.radius as f32 * near_spec.tile_size,
    );
    let mut far = ChunkCache::with_spec(terrain.seed, sun, far_spec);
    far.prime(&terrain, Vec3::ZERO, sun);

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
                 --seed {seed} {}",
                site.kind,
                site.pos.x,
                site.pos.y,
                site.pos.length(),
                spawn_at_command(&terrain, site.pos),
            );
        }
    }
}

/// Prints every settlement grown from the road network - the routing-only
/// counterpart to `--road-stats` for a pass with no mesh or terrain
/// footprint of its own yet: how many settlements, and each one's block
/// and parcel counts - along with a `--spawn-at` command for the one
/// nearest the origin, since settlements inherit the same "could be
/// anywhere in ~4 km" problem `--road-stats` already has.
pub(crate) fn settlement_stats(seed: u64) {
    let terrain = Terrain::new(seed);
    let network = roads::generate(&terrain, &roads::GRADED);
    let settlements = world::settlements::generate(&terrain, &network, &roads::GRADED);

    println!(
        "settlement stats for seed {seed}: {} settlements",
        settlements.len()
    );
    for (i, settlement) in settlements.iter().enumerate() {
        let parcels: usize = settlement.blocks.iter().map(|b| b.parcels.len()).sum();
        let block_area: f32 = settlement
            .blocks
            .iter()
            .map(|b| b.polygon[0].distance(b.polygon[1]) * b.polygon[1].distance(b.polygon[2]))
            .sum();
        // Longest street segment, as a cheap sanity check that the grid
        // wasn't built with some wildly stretched-out spacing - every
        // segment should be close to BLOCK_PITCH or its diagonal.
        let longest_street = settlement
            .street_edges
            .iter()
            .map(|e| {
                settlement.streets[e.a]
                    .pos
                    .distance(settlement.streets[e.b].pos)
            })
            .fold(0.0f32, f32::max);
        let smallest_footprint = settlement
            .blocks
            .iter()
            .flat_map(|b| &b.parcels)
            .map(|p| {
                p.footprint[0].distance(p.footprint[1]) * p.footprint[1].distance(p.footprint[2])
            })
            .fold(f32::INFINITY, f32::min);
        // How much of each parcel's own lot the setback actually eats,
        // averaged - a sanity check that SETBACK isn't so large relative to
        // TARGET_FRONTAGE that most lots lose the majority of their area.
        let (lot_area, footprint_area): (f32, f32) = settlement
            .blocks
            .iter()
            .flat_map(|b| &b.parcels)
            .map(|p| {
                let lot = p.polygon[0].distance(p.polygon[1]) * p.polygon[1].distance(p.polygon[2]);
                let footprint = p.footprint[0].distance(p.footprint[1])
                    * p.footprint[1].distance(p.footprint[2]);
                (lot, footprint)
            })
            .fold((0.0, 0.0), |(la, fa), (l, f)| (la + l, fa + f));
        let setback_coverage_pct = if lot_area > 0.0 {
            footprint_area / lot_area * 100.0
        } else {
            0.0
        };
        let anchor_x = settlement.anchor.x;
        let anchor_y = settlement.anchor.y;
        let street_nodes = settlement.streets.len();
        let street_segments = settlement.street_edges.len();
        let block_count = settlement.blocks.len();
        let distance_from_origin = settlement.anchor.length();
        println!(
            "  {i}: anchor ({anchor_x:.0}, {anchor_y:.0}), {street_nodes} street nodes, \
             {street_segments} street segments (longest {longest_street:.0} m), \
             {block_count} blocks ({block_area:.0} m^2 total), {parcels} parcels \
             (smallest footprint {smallest_footprint:.0} m^2, setback leaves \
             {setback_coverage_pct:.0}% of lot area), {distance_from_origin:.0} m from origin",
        );
    }

    let adapt_start = std::time::Instant::now();
    let pad_overlay = world::terrain_adapt::adapt(&terrain, &settlements);
    let adapt_seconds = adapt_start.elapsed().as_secs_f64();
    println!(
        "  {} pad overlay cells stamped in {:.3} ms across every settlement's parcels",
        pad_overlay.len(),
        adapt_seconds * 1000.0
    );

    if let Some(nearest) = settlements
        .iter()
        .min_by(|a, b| a.anchor.length().partial_cmp(&b.anchor.length()).unwrap())
    {
        println!(
            "  nearest to origin: see it now: --seed {seed} {}",
            spawn_at_command(&terrain, nearest.anchor)
        );
    }
}
