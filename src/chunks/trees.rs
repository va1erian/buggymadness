//! Tree species per biome archetype and the recursive tree and branch builders.

use super::*;

/// One archetype's tree character: what a tree rolled in that biome looks
/// like and how often greenery becomes one at all.
///
/// Indexed in parallel with [`biomes::ARCHETYPES`] by [`TREE_SPECIES`] - see
/// that table for why two of the six entries are `None`.
pub(super) struct TreeSpecies {
    trunk_color: Vec3,
    canopy_color: Vec3,
    height: (f32, f32),
    /// How many recursive branch tiers past the trunk - see [`branch`]. Kept
    /// small (1-2) since every tier multiplies both the vertex cost and the
    /// child count; a chunk can carry several trees inside its shared
    /// `u16`-indexed mesh alongside its terrain grid and other scenery, so
    /// depth is the one knob most directly trading canopy complexity for
    /// that shared budget.
    branch_depth: u8,
    children: (usize, usize),
    lobes: usize,
}

/// Per-archetype tree character, in [`biomes::ARCHETYPES`] order (alpine,
/// mesa, savannah, boreal, dune, wetland).
///
/// Mesa and dune are `None`: both are already the driest niches on the
/// climate table (see `biomes::ARCHETYPES`'s `climate` field), and their
/// existing boulder/shrub scatter reads as the right kind of bare ground -
/// giving them trees would fight the aridity the archetype is there to
/// convey.
pub(super) const TREE_SPECIES: [Option<TreeSpecies>; 6] = [
    // Alpine: sparse, gnarled, wind-bent - a single low branch tier.
    Some(TreeSpecies {
        trunk_color: Vec3::new(0.30, 0.26, 0.22),
        canopy_color: Vec3::new(0.28, 0.34, 0.30),
        height: (3.0, 5.5),
        branch_depth: 1,
        children: (2, 3),
        lobes: 2,
    }),
    None, // mesa
    // Savannah: a wide, flat-topped canopy on a tall bare trunk.
    Some(TreeSpecies {
        trunk_color: Vec3::new(0.33, 0.24, 0.16),
        canopy_color: Vec3::new(0.42, 0.40, 0.20),
        height: (4.5, 7.0),
        branch_depth: 1,
        children: (3, 4),
        lobes: 2,
    }),
    // Boreal: tall, dense-reading conifers.
    Some(TreeSpecies {
        trunk_color: Vec3::new(0.24, 0.17, 0.13),
        canopy_color: Vec3::new(0.10, 0.22, 0.14),
        height: (7.0, 11.0),
        branch_depth: 1,
        children: (3, 4),
        lobes: 2,
    }),
    None, // dune
    // Wetland: shorter, mossy, broad low canopy.
    Some(TreeSpecies {
        trunk_color: Vec3::new(0.26, 0.22, 0.15),
        canopy_color: Vec3::new(0.20, 0.32, 0.18),
        height: (4.0, 6.5),
        branch_depth: 1,
        children: (2, 3),
        lobes: 2,
    }),
];

/// Fraction of non-rocky, tree-capable greenery rolls that become a tree
/// rather than a shrub.
///
/// Tuned down from an initial `0.4` after `--geom-stats` showed the densest
/// chunks running 5x heavier than anything the game drew before trees - see
/// [`MeshBuilder::limb`] and `TreeSpecies::branch_depth`'s doc comment above
/// for the other half of that fix.
#[allow(dead_code)]
pub(super) const TREE_CHANCE: f32 = 0.22;

/// The dominant archetype's index at a world position - see
/// `biomes::generate` for how [`crate::world::WorldField::biome`] is filled.
/// Past the biome grid's edge - the baked area is only the square round
/// the circuit, and the far trees reach well beyond it - it is read straight
/// from the province cells the grid was baked from.
pub(super) fn dominant_archetype(terrain: &Terrain, x: f32, z: f32) -> usize {
    let field = terrain.field();
    let biome = field.biome();
    let Some((ix, iz)) = biome.index_at(x, z) else {
        let provinces = biomes::Provinces::new(field.scale(), field.seed());
        return biomes::dominant_archetype(x, z, &provinces);
    };
    biome.get_at(ix, iz)[0] as usize
}

/// The canopy colour and the range of heights of archetype `archetype`'s
/// trees, if it has any.
pub(super) fn tree_look(archetype: usize) -> Option<(Vec3, (f32, f32))> {
    TREE_SPECIES[archetype]
        .as_ref()
        .map(|s| (s.canopy_color, s.height))
}

/// One tapered limb of a tree's recursive branch structure - see [`branch`].
pub(super) struct Limb {
    origin: Vec3,
    dir: Vec3,
    length: f32,
    radius: f32,
    depth: u8,
}

/// Adds one recursively-branched tree, trunk planted at `base`.
pub(super) fn tree(builder: &mut MeshBuilder, rng: &mut Rng, base: Vec3, species: &TreeSpecies) {
    let trunk_height = rng.range(species.height.0, species.height.1);
    let trunk_radius = trunk_height * 0.045;
    branch(
        builder,
        rng,
        Limb {
            origin: base,
            dir: Vec3::Y,
            length: trunk_height,
            radius: trunk_radius,
            depth: species.branch_depth,
        },
        species,
    );
}

/// One segment of a tree's recursive branch structure: a tapered limb, either
/// forking into further, thinner limbs or - once `limb.depth` runs out -
/// terminating in a cluster of offset foliage lobes, the same
/// overlapping-box trick [`scenery`]'s shrubs use so foliage reads as foliage
/// rather than as a block stuck on a stick.
pub(super) fn branch(builder: &mut MeshBuilder, rng: &mut Rng, limb: Limb, species: &TreeSpecies) {
    let Limb {
        origin,
        dir,
        length,
        radius,
        depth,
    } = limb;
    let dir = dir.normalize_or(Vec3::Y);
    let tip = origin + dir * length;
    // Tapered towards the tip even within one segment - what a child limb's
    // own radius will be, half again - so the trunk visibly narrows into its
    // branches rather than reading as a stack of equal-width tubes.
    builder.limb(origin, tip, radius, radius * 0.5, species.trunk_color);

    if depth == 0 {
        for lobe in 0..species.lobes {
            let spread = radius * 8.0 + length * 0.5;
            let offset = Vec3::new(
                rng.range(-0.5, 0.5) * spread,
                rng.range(0.0, 0.6) * spread,
                rng.range(-0.5, 0.5) * spread,
            );
            let lobe_size = spread * rng.range(0.7, 1.0);
            builder.foliage(
                tip + offset,
                lobe_size * 0.6,
                lobe_size * 0.8,
                0.25,
                rng.next_u64() as u32,
                species.canopy_color * (0.9 + lobe as f32 * 0.06) * rng.range(0.9, 1.1),
            );
        }
        return;
    }

    let count = rng.range(species.children.0 as f32, species.children.1 as f32 + 1.0) as usize;
    for i in 0..count {
        let azimuth = (i as f32 / count as f32) * std::f32::consts::TAU + rng.range(-0.4, 0.4);
        let lean = rng.range(0.45, 0.85);
        let child_dir =
            (dir + Vec3::new(azimuth.cos(), 0.0, azimuth.sin()) * lean).normalize_or(Vec3::Y);
        let child_length = length * rng.range(0.55, 0.75);
        branch(
            builder,
            rng,
            Limb {
                origin: tip,
                dir: child_dir,
                length: child_length,
                radius: radius * 0.6,
                depth: depth - 1,
            },
            species,
        );
    }
}
