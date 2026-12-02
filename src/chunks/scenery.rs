//! Scenery scatter: per-biome prop tables, conifers, cacti, grass and the scatter itself.

use super::*;

/// What one scatter roll turns into.
#[derive(Clone, Copy)]
pub(super) enum Prop {
    Boulder,
    Shrub,
    Tree,
    Conifer,
    Cactus,
    DryBush,
    GrassClump,
    Reeds,
}

/// Per-archetype scatter: the chance a roll places anything at all, and the
/// relative weight of each kind of prop, in [`biomes::ARCHETYPES`] order
/// (alpine, mesa, savannah, boreal, dune, wetland).
pub(super) const BIOME_SCATTER: [(f32, &[(Prop, f32)]); 6] = [
    // Alpine: rock-strewn, with small wind-bent pines.
    (
        0.55,
        &[
            (Prop::Boulder, 0.45),
            (Prop::Conifer, 0.35),
            (Prop::Shrub, 0.2),
        ],
    ),
    // Mesa: boulders, cacti, scrub.
    (
        0.4,
        &[
            (Prop::Boulder, 0.4),
            (Prop::Cactus, 0.25),
            (Prop::DryBush, 0.35),
        ],
    ),
    // Savannah: grass in clumps, the odd flat-topped tree.
    (
        0.6,
        &[
            (Prop::GrassClump, 0.5),
            (Prop::Tree, 0.18),
            (Prop::DryBush, 0.17),
            (Prop::Boulder, 0.15),
        ],
    ),
    // Boreal: forest.
    (
        0.9,
        &[
            (Prop::Conifer, 0.72),
            (Prop::Shrub, 0.18),
            (Prop::Boulder, 0.1),
        ],
    ),
    // Dune: nearly bare.
    (
        0.22,
        &[
            (Prop::DryBush, 0.5),
            (Prop::Cactus, 0.3),
            (Prop::Boulder, 0.2),
        ],
    ),
    // Wetland: reeds, broadleaf trees, bushes.
    (
        0.75,
        &[(Prop::Reeds, 0.45), (Prop::Tree, 0.25), (Prop::Shrub, 0.3)],
    ),
];

pub(super) fn pick_prop(rng: &mut Rng, table: &[(Prop, f32)]) -> Prop {
    let total: f32 = table.iter().map(|(_, w)| w).sum();
    let mut roll = rng.next_f32() * total;
    for &(prop, weight) in table {
        if roll < weight {
            return prop;
        }
        roll -= weight;
    }
    table[table.len() - 1].0
}

/// Past this steepness the scatter places a boulder, whatever the biome.
pub(super) const TREE_STEEPNESS: f32 = 0.25;

/// The colour of a conifer's needles, before its own per-tree shade.
pub(super) const NEEDLES: Vec3 = Vec3::new(0.07, 0.19, 0.11);

/// A conifer: a short trunk under three stacked cones, each narrower than
/// the one below, so it reads as a spruce from any side.
pub(super) fn conifer(builder: &mut MeshBuilder, rng: &mut Rng, base: Vec3, scale: f32) {
    let height = rng.range(6.0, 12.0) * scale;
    let radius = height * rng.range(0.20, 0.26);
    let lean = Vec3::new(rng.range(-0.04, 0.04), 0.0, rng.range(-0.04, 0.04));
    let up = (Vec3::Y + lean).normalize();
    builder.limb(
        base - Vec3::Y * 0.3,
        base + up * height * 0.3,
        radius * 0.16,
        radius * 0.1,
        Vec3::new(0.25, 0.18, 0.13),
    );
    let shade = rng.range(0.85, 1.1);
    let needles = NEEDLES * shade;
    for tier in 0..3 {
        let t = tier as f32;
        let bottom = base + up * height * (0.2 + t * 0.22);
        let top = base + up * height * (0.55 + t * 0.15 + if tier == 2 { 0.3 } else { 0.0 });
        let r = radius * (1.0 - t * 0.27);
        builder.limb(bottom, top, r, 0.05, needles * (1.0 + t * 0.07));
        // A floor under each cone, so it is not hollow from below.
        builder.limb(bottom, bottom + up * 0.01, 0.05, r, needles * 0.7);
    }
}

/// A saguaro-like cactus: a trunk and one or two arms that turn upwards.
pub(super) fn cactus(builder: &mut MeshBuilder, rng: &mut Rng, base: Vec3) {
    let height = rng.range(2.2, 4.8);
    let r = rng.range(0.2, 0.3);
    let green = Vec3::new(0.22, 0.38, 0.20) * rng.range(0.85, 1.1);
    builder.limb(
        base - Vec3::Y * 0.2,
        base + Vec3::Y * height,
        r,
        r * 0.85,
        green,
    );
    builder.limb(
        base + Vec3::Y * height,
        base + Vec3::Y * (height + r * 0.6),
        r * 0.85,
        0.05,
        green,
    );
    let arms = 1 + (rng.next_f32() < 0.55) as usize;
    let first = rng.range(0.0, std::f32::consts::TAU);
    for arm in 0..arms {
        let angle = first + arm as f32 * std::f32::consts::PI * rng.range(0.8, 1.2);
        let out = Vec3::new(angle.cos(), 0.0, angle.sin());
        let at = base + Vec3::Y * height * rng.range(0.35, 0.6);
        let elbow = at + out * rng.range(0.6, 0.9);
        let tip = elbow + Vec3::Y * rng.range(0.8, 1.6);
        let ar = r * 0.65;
        builder.limb(at, elbow, ar, ar, green);
        builder.limb(elbow - Vec3::Y * ar, tip, ar, ar * 0.8, green);
        builder.limb(tip, tip + Vec3::Y * ar * 0.5, ar * 0.8, 0.04, green);
    }
}

/// A tuft of thin blades fanned out from one point, for dry grass and reeds.
pub(super) fn blades(
    builder: &mut MeshBuilder,
    rng: &mut Rng,
    base: Vec3,
    count: usize,
    height: (f32, f32),
    spread: f32,
    colour: Vec3,
) {
    for _ in 0..count {
        let angle = rng.range(0.0, std::f32::consts::TAU);
        let out = Vec3::new(angle.cos(), 0.0, angle.sin());
        let h = rng.range(height.0, height.1);
        let foot = base + out * rng.range(0.0, spread * 0.4) - Vec3::Y * 0.05;
        let tip = foot + out * spread * rng.range(0.3, 1.0) + Vec3::Y * h;
        let width = Vec3::new(-out.z, 0.0, out.x) * h * 0.045;
        let tint = colour * rng.range(0.8, 1.15);
        builder.triangle(foot - width, foot + width, tip, tint, 1.0);
    }
}

/// Scatters props over one chunk, by biome: see [`BIOME_SCATTER`].
///
/// Scenery has no collision - it is kept small or out of the way enough to
/// drive through without noticing - and exists to give each kind of country
/// its own look and the eye something to measure speed against.
#[cfg(test)]
pub(super) fn scenery(terrain: &Terrain, spec: ChunkSpec, id: ChunkId) -> MeshBuilder {
    scenery_props(terrain, spec, id, Detail::Full).0
}

/// One prop's vertices in the mesh that holds it, and the point of the
/// ground it stands on.
pub(super) struct PropSpan {
    pub vertices: std::ops::Range<usize>,
    pub foot: Vec3,
    /// A tree, which the far ring carries on with a stand-in for.
    pub tree: bool,
}

/// How much of the scatter to build.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Detail {
    /// Every prop.
    Full,
    /// The trees alone, in full.
    Trees,
    /// The trees alone, as the far ring's stand-ins - see [`impostors`].
    Impostors,
}

/// [`scenery`], also returning where each prop's vertices lie in the
/// builder: what shrinks them away with distance needs each one's foot.
pub(super) fn scenery_props(
    terrain: &Terrain,
    spec: ChunkSpec,
    id: ChunkId,
    detail: Detail,
) -> (MeshBuilder, Vec<PropSpan>) {
    let mut builder = MeshBuilder::new();
    let mut props = Vec::new();
    scatter(
        terrain,
        spec.tile_size,
        id,
        detail,
        &mut builder,
        &mut props,
    );
    (builder, props)
}

/// Scatters the props of the `tile_size` tile `(cx, cz)` into `builder`,
/// listing them in `props`. What a roll places depends on the tile and the
/// roll alone, never on `detail`, which only says what is built of it.
pub(super) fn scatter(
    terrain: &Terrain,
    tile_size: f32,
    (cx, cz): ChunkId,
    detail: Detail,
    builder: &mut MeshBuilder,
    props: &mut Vec<PropSpan>,
) {
    /// Rolls per chunk. Many are rejected for the biome's density, for being
    /// wet or on a cliff, so the number that survive varies with the ground,
    /// which is the point.
    const ATTEMPTS: usize = 46;
    const MAX_STEEPNESS: f32 = 0.45;

    // Seeding from the chunk coordinates keeps scenery in place as chunks are
    // dropped and rebuilt while driving around.
    let mut rng = Rng::new(
        terrain.seed
            ^ (cx as i64 as u64).wrapping_mul(0x9E37_79B9)
            ^ (cz as i64 as u64).wrapping_mul(0x85EB_CA6B),
    );
    for _ in 0..ATTEMPTS {
        let x = cx as f32 * tile_size + rng.range(0.0, tile_size);
        let z = cz as f32 * tile_size + rng.range(0.0, tile_size);
        // Every roll draws the same numbers whatever happens to it, so one
        // prop's rejection never reshuffles the ones after it. The cheap
        // rejections come first: a far tile runs this for every near tile
        // it covers.
        let mut own = Rng::new(rng.next_u64());
        let archetype = dominant_archetype(terrain, x, z);
        let (density, table) = BIOME_SCATTER[archetype];
        if own.next_f32() > density {
            continue;
        }
        let height = terrain.height(x, z);
        if height < WATER_LEVEL + 0.6 || terrain.near_river(Vec2::new(x, z), 1.5) {
            continue;
        }
        let steepness = terrain.steepness(x, z);
        if steepness > MAX_STEEPNESS {
            continue;
        }
        let base = Vec3::new(x, height, z);
        let spin = Quat::from_rotation_y(own.range(0.0, std::f32::consts::TAU));
        let roll = Quat::from_rotation_x(own.range(-0.25, 0.25));

        // Rock on steep ground whatever the biome; reeds only by water.
        let mut prop = pick_prop(&mut own, table);
        if steepness > TREE_STEEPNESS {
            prop = Prop::Boulder;
        }
        if matches!(prop, Prop::Reeds)
            && height > WATER_LEVEL + 4.0
            && !terrain.near_river(Vec2::new(x, z), 5.0)
        {
            prop = Prop::GrassClump;
        }
        let is_tree = matches!(prop, Prop::Tree | Prop::Conifer);
        if detail != Detail::Full && !is_tree {
            continue;
        }

        // Nothing grows or lies on a road or its embankment. Checked at the
        // point and a couple of metres either way, since a boulder (the
        // largest low thing placed here) reaches that far from its centre.
        let overlay = terrain.field().overlay();
        const CLEARANCE: f32 = 2.5;
        let on_road = [
            (0.0, 0.0),
            (CLEARANCE, 0.0),
            (-CLEARANCE, 0.0),
            (0.0, CLEARANCE),
            (0.0, -CLEARANCE),
        ]
        .iter()
        .any(|&(dx, dz)| overlay.sample(x + dx, z + dz).weight > 0.0);
        if on_road {
            continue;
        }
        // Nor in a town's streets and yards, its outskirts' fields, yards
        // and car parks, nor right beside a bridge's deck, a tunnel's portal
        // or a side road's barrier.
        let at = Vec2::new(x, z);
        if terrain.in_built_up(at, 3.0)
            || terrain.on_farmland(at)
            || terrain.structures().near(at, 7.0)
        {
            continue;
        }

        let first_vertex = builder.vertices.len();
        let far = detail == Detail::Impostors;
        match prop {
            Prop::Boulder => {
                // Three overlapping tilted blocks, so it does not read as a
                // crate the way a single box does. Tinted by the biome's own
                // ground: red in mesa country, pale in the desert.
                let size = own.range(0.7, 2.3);
                let grey = own.range(0.34, 0.48);
                let tint = biomes::ARCHETYPES[archetype].color;
                let stone = Vec3::new(grey, grey * 0.98, grey * 0.93).lerp(tint * 0.8, 0.35);
                // A main stone, half sunk, and a smaller one leaning on it.
                builder.blob(
                    base + Vec3::Y * size * 0.2,
                    size * 0.65,
                    size * 0.9,
                    0.35,
                    own.next_u64() as u32,
                    stone,
                );
                let beside = spin * Vec3::new(size * 0.6, 0.0, 0.0);
                if own.next_f32() < 0.45 {
                    builder.blob(
                        base + beside + Vec3::Y * size * 0.05,
                        size * 0.35,
                        size * 0.5,
                        0.4,
                        own.next_u64() as u32,
                        stone * 0.92,
                    );
                }
                let _ = roll;
            }
            Prop::Tree if far => tree_impostor(builder, &mut own, base, archetype),
            Prop::Tree => {
                if let Some(species) = TREE_SPECIES[archetype].as_ref() {
                    tree(builder, &mut own, base, species);
                }
            }
            Prop::Conifer => {
                let scale = if archetype == biomes::ALPINE {
                    0.6
                } else {
                    1.0
                };
                if far {
                    conifer_impostor(builder, &mut own, base, scale);
                } else {
                    conifer(builder, &mut own, base, scale);
                }
            }
            Prop::Cactus => cactus(builder, &mut own, base),
            Prop::GrassClump => {
                let straw = Vec3::new(0.62, 0.55, 0.30);
                blades(builder, &mut own, base, 9, (0.5, 1.0), 0.7, straw);
            }
            Prop::Reeds => {
                let reed = Vec3::new(0.30, 0.40, 0.18);
                blades(builder, &mut own, base, 12, (1.2, 2.2), 0.5, reed);
            }
            Prop::DryBush => {
                // A tangle of bare twigs with a few dusty leaves.
                let twig = Vec3::new(0.36, 0.30, 0.22);
                for _ in 0..5 {
                    let dir = Vec3::new(
                        own.range(-1.0, 1.0),
                        own.range(0.5, 1.2),
                        own.range(-1.0, 1.0),
                    );
                    builder.limb(base, base + dir * own.range(0.5, 1.0), 0.05, 0.015, twig);
                }
                let leaf = Vec3::new(0.42, 0.42, 0.26);
                builder.box_at(
                    base + Vec3::Y * 0.45,
                    spin * roll,
                    Vec3::ZERO,
                    Vec3::new(0.45, 0.25, 0.4),
                    leaf * own.range(0.8, 1.1),
                    1.0,
                );
            }
            Prop::Shrub => {
                // Three offset lobes, which reads as foliage where a single
                // block reads as a crate.
                let size = own.range(0.6, 1.5);
                let green = own.range(0.20, 0.32);
                let leaf = Vec3::new(green * 0.55, green, green * 0.38);
                for lobe in 0..3 {
                    let offset = Vec3::new(
                        own.range(-0.5, 0.5) * size,
                        size * (0.3 + lobe as f32 * 0.2),
                        own.range(-0.5, 0.5) * size,
                    );
                    let lobe_size = size * (0.8 - lobe as f32 * 0.16);
                    builder.foliage(
                        base + offset,
                        lobe_size * 0.6,
                        lobe_size * 0.8,
                        0.3,
                        own.next_u64() as u32,
                        leaf * (1.0 + lobe as f32 * 0.18),
                    );
                }
            }
        }
        if builder.vertices.len() > first_vertex {
            props.push(PropSpan {
                vertices: first_vertex..builder.vertices.len(),
                foot: base,
                tree: is_tree,
            });
        }
    }
}

/// Merges a builder's triangles into an existing vertex and index buffer.
pub(super) fn append(vertices: &mut Vec<Vertex>, indices: &mut Vec<u16>, extra: MeshBuilder) {
    let offset = vertices.len() as u16;
    vertices.extend(extra.vertices);
    indices.extend(extra.indices.into_iter().map(|index| index + offset));
}
