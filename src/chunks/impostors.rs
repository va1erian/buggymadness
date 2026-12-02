//! Trees seen from afar: the far ring's stand-ins for them, and the colour they lend its ground.

use super::*;

/// Every tree the near ring's scatter would stand on the far tile `id`, as a
/// stand-in of a few triangles each - see [`conifer_impostor`].
///
/// They are the same trees: the scatter is run again for each near tile the
/// far one covers, with the same rolls, so a stand-in is where its tree is,
/// as tall and the same green. The near ring's cut-out ends at a tree and the
/// far ring's begins at its stand-in, and a forest carries on past the line
/// instead of ending at it. Each is lit by the far ground's own baked light
/// at its foot, which costs nothing; marching it per vertex, as the near
/// ring's scenery is, would cost more than the tile.
pub(super) fn impostors(
    terrain: &Terrain,
    spec: ChunkSpec,
    (cx, cz): ChunkId,
    ground: &Ground,
) -> (MeshBuilder, Vec<PropSpan>) {
    let near = ChunkSpec::LOD0.tile_size;
    let across = (spec.tile_size / near).round() as i32;
    let mut builder = MeshBuilder::new();
    let mut props = Vec::new();
    'tiles: for dz in 0..across {
        for dx in 0..across {
            let id = (cx * across + dx, cz * across + dz);
            let first = builder.vertices.len();
            scatter(
                terrain,
                near,
                id,
                Detail::Impostors,
                &mut builder,
                &mut props,
            );
            // Left for the ground under it, rather than overflow the mesh.
            if builder.vertices.len() > MAX_VERTICES / 2 {
                builder.vertices.truncate(first);
                builder.indices.retain(|&index| (index as usize) < first);
                props.retain(|prop| prop.vertices.end <= first);
                break 'tiles;
            }
        }
    }
    for prop in &props {
        let baked = ground.baked_at(prop.foot.x, prop.foot.z);
        for vertex in &mut builder.vertices[prop.vertices.clone()] {
            vertex.uv = baked;
        }
    }
    (builder, props)
}

/// How far a stand-in's foot is sunk: the far ring's coarse ground lies a
/// little under the true one, and a tree must not hover over it.
const SUNK: f32 = 1.5;

/// A three-sided cone from a ring of `radius` round `foot` up to `tip`.
fn cone(builder: &mut MeshBuilder, foot: Vec3, tip: Vec3, radius: f32, colour: Vec3) {
    // Turned by where it stands, so a forest's faces do not all line up.
    let turn = foot.x * 0.37 + foot.z * 0.71;
    let corner = |i: usize| {
        let angle = turn + i as f32 * std::f32::consts::TAU / 3.0;
        foot + Vec3::new(angle.cos(), 0.0, angle.sin()) * radius
    };
    for i in 0..3 {
        builder.triangle(corner(i + 1), corner(i), tip, colour, 1.0);
    }
}

/// [`conifer`] from afar: one cone, as tall and as wide as the tree's three,
/// in its green. It draws what `conifer` draws from `rng`, in its order.
pub(super) fn conifer_impostor(builder: &mut MeshBuilder, rng: &mut Rng, base: Vec3, scale: f32) {
    let height = rng.range(6.0, 12.0) * scale;
    let radius = height * rng.range(0.20, 0.26);
    let _lean = (rng.range(-0.04, 0.04), rng.range(-0.04, 0.04));
    let shade = rng.range(0.85, 1.1);
    cone(
        builder,
        base - Vec3::Y * SUNK,
        base + Vec3::Y * height * 1.12,
        radius * 1.2,
        NEEDLES * shade * 1.05,
    );
}

/// A broadleaf [`tree`] from afar: a trunk and a canopy, a cone each.
pub(super) fn tree_impostor(
    builder: &mut MeshBuilder,
    rng: &mut Rng,
    base: Vec3,
    archetype: usize,
) {
    let Some((canopy, (low, high))) = tree_look(archetype) else {
        return;
    };
    let height = rng.range(low, high);
    cone(
        builder,
        base - Vec3::Y * SUNK,
        base + Vec3::Y * height * 0.8,
        height * 0.07,
        Vec3::new(0.27, 0.21, 0.15),
    );
    cone(
        builder,
        base + Vec3::Y * height * 0.6,
        base + Vec3::Y * height * 1.3,
        height * 0.55,
        canopy,
    );
}

/// What the trees [`scenery`] would scatter round `(x, z)` do to the look of
/// the ground from too far away to draw them: their colour, and how much of
/// the ground's own colour it replaces (`0..1`). `None` where no tree grows.
///
/// The far ring's stand-ins stop well short of its edge, and are thin things
/// besides: without this a forest's floor is bare, bright grass from above.
/// With it the far ground under a forest is forest-coloured, and the near
/// ground takes that colour on (it morphs into the far ring's, see
/// [`morph_targets`]).
///
/// It follows the same rules the scatter does - each biome's density and
/// share of trees, nothing in the water or on a steep slope - but from the
/// biomes' blended weights rather than the one that dominates, so it has no
/// edge where one province meets the next.
pub(super) fn canopy(
    terrain: &Terrain,
    x: f32,
    z: f32,
    height: f32,
    steepness: f32,
) -> Option<(Vec3, f32)> {
    /// How much of the ground a full roll of trees hides, seen at a
    /// distance and from the side: far more than their footprint.
    const HIDES: f32 = 0.7;
    if height < WATER_LEVEL + 0.6
        || steepness > TREE_STEEPNESS
        || terrain.near_river(Vec2::new(x, z), 1.5)
    {
        return None;
    }
    let biome = terrain.field().biome();
    let (mut colour, mut cover) = (Vec3::ZERO, 0.0);
    for (archetype, (density, table)) in BIOME_SCATTER.iter().enumerate() {
        let Some(weight) = biome.sample_archetype_weight(archetype as u8, x, z) else {
            continue;
        };
        let total: f32 = table.iter().map(|(_, w)| w).sum();
        for &(prop, share) in table.iter() {
            let tint = match prop {
                // Alpine pines are small: see the scatter.
                Prop::Conifer if archetype == biomes::ALPINE => Some((NEEDLES, 0.36)),
                Prop::Conifer => Some((NEEDLES, 1.0)),
                Prop::Tree => tree_look(archetype).map(|(c, _)| (c * 0.8, 0.7)),
                _ => None,
            };
            if let Some((tint, size)) = tint {
                let hidden = weight * density * share / total * size;
                colour += tint * hidden;
                cover += hidden;
            }
        }
    }
    if cover < 0.01 {
        return None;
    }
    // Thinning out towards the steepest ground a tree still stands on.
    let slope = 1.0 - smoothstep(TREE_STEEPNESS * 0.6, TREE_STEEPNESS, steepness);
    Some((colour / cover, (cover * HIDES * slope).min(0.6)))
}
