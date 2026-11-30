//! Laying out one parcel of each kind of outskirts: a house on its lawn, a
//! strip mall behind its car park, a yard of sheds and junk, a field or a
//! farmstead.

use super::*;

/// Width of one parking bay, in metres.
pub(crate) const BAY: f32 = 2.6;
/// How deep a strip mall's car park runs back from the road, in metres.
const PARKING_DEPTH: f32 = 29.0;

/// A car park's rows of bays, as how far back from its front edge each
/// starts and ends: one row along the road, an aisle, two rows back to back
/// and the aisle along the shops.
pub(crate) fn parking_rows() -> [(f32, f32); 3] {
    [(1.0, 6.0), (12.5, 17.5), (17.5, 22.5)]
}

/// How wide a parcel of `zone` is along the road, in metres.
pub(super) fn width(zone: Zone, farmstead: bool, rng: &mut Rng) -> f32 {
    match zone {
        Zone::Suburb => rng.range(22.0, 30.0),
        Zone::Commercial => rng.range(55.0, 100.0),
        Zone::Industrial => rng.range(60.0, 110.0),
        Zone::Farm if farmstead => rng.range(45.0, 60.0),
        Zone::Farm => rng.range(50.0, 130.0),
    }
}

/// The gap left after a parcel of `zone`, in metres.
pub(super) fn gap(zone: Zone, rng: &mut Rng) -> f32 {
    match zone {
        Zone::Suburb => rng.range(0.5, 3.0),
        Zone::Commercial | Zone::Industrial => rng.range(6.0, 20.0),
        Zone::Farm => rng.range(2.0, 6.0),
    }
}

/// Lays one parcel of `zone`, `width` wide, on `plot`, and claims its
/// ground - or `None` if the ground is not free.
pub(super) fn lay(
    zone: Zone,
    farmstead: bool,
    plot: Plot,
    width: f32,
    rng: &mut Rng,
    claims: &mut Claims,
) -> Option<Parcel> {
    let mut out = Parcel::default();
    let laid = match zone {
        Zone::Suburb => house(&mut out, plot, width, rng, claims),
        Zone::Commercial => mall(&mut out, plot, width, rng, claims),
        Zone::Industrial => works(&mut out, plot, width, rng, claims),
        Zone::Farm if farmstead => farmyard(&mut out, plot, width, rng, claims),
        Zone::Farm => fields(&mut out, plot, width, 0.0, rng, claims),
    };
    laid.then_some(out)
}

/// Most the ground may rise or fall under anything levelled - a
/// building's pad, a car park, a yard - as in the town itself, in metres.
const LEVEL: f32 = 7.0;

/// A rectangle of a plot, `x` along by `y` back.
type Area = ((f32, f32), (f32, f32));

/// Claims the rectangle `x` by `y` of `plot` if it is free, with no more
/// than `relief` metres of rise and fall across it and no more than
/// [`LEVEL`] across each of `level`, the parts of it to be levelled.
fn claim(plot: &Plot, (x, y): Area, relief: f32, level: &[Area], claims: &mut Claims) -> bool {
    let rect = plot.rect(x, y);
    let free = claims.free(&rect, relief)
        && level
            .iter()
            .all(|&(x, y)| claims.level(&plot.rect(x, y), LEVEL));
    if free {
        claims.taken.push(rect);
    }
    free
}

fn building(
    plot: &Plot,
    x: (f32, f32),
    y: (f32, f32),
    floors: u8,
    roof: Roof,
    kind: Use,
    tone: u32,
) -> Building {
    let r = plot.rect(x, y);
    Building {
        centre: r.centre,
        along: plot.along,
        front: -plot.back,
        half: r.half,
        floors,
        roof,
        kind,
        tone,
        base: 0.0,
        foot: 0.0,
    }
}

fn prop(kind: PropKind, centre: Vec2, along: Vec2, half: Vec2, height: f32, rng: &mut Rng) -> Prop {
    Prop {
        centre,
        along,
        half,
        height,
        kind,
        tone: rng.next_u64() as u32,
        base: 0.0,
    }
}

/// A detached house well back on a lawn, its drive down one side - with a
/// garage at the end of it where there is room, and the car out front.
fn house(out: &mut Parcel, plot: Plot, width: f32, rng: &mut Rng, claims: &mut Claims) -> bool {
    let depth = rng.range(36.0, 46.0);
    let hw = width * 0.5;
    // Laid out with the drive on the left, then mirrored half the time.
    let m = if rng.next_f32() < 0.5 { 1.0 } else { -1.0 };
    let x = |a: f32, b: f32| {
        let (a, b) = (a * m, b * m);
        (a.min(b), a.max(b))
    };
    let house_w = rng.range(11.0, 15.0).min(width - 9.0);
    let house_d = rng.range(9.0, 12.0);
    let setback = rng.range(8.0, 12.0);
    let house_x = (hw - 2.0 - house_w, hw - 2.0);
    let footprint = (x(house_x.0 - 7.0, house_x.1), (setback, setback + house_d));
    if !claim(&plot, ((-hw, hw), (0.0, depth)), 18.0, &[footprint], claims) {
        return false;
    }
    let floors = if rng.next_f32() < 0.55 { 1 } else { 2 };
    let roof = if rng.next_f32() < 0.85 {
        Roof::Gable
    } else {
        Roof::Flat
    };
    out.lots
        .push(plot.lot((-hw + 0.5, hw - 0.5), (0.5, depth - 0.5), Cover::Lawn));
    out.buildings.push(building(
        &plot,
        x(house_x.0, house_x.1),
        (setback, setback + house_d),
        floors,
        roof,
        Use::House,
        rng.next_u64() as u32,
    ));
    let room = house_x.0 - 1.5 - (-hw + 1.5);
    let garage = room >= 7.5 && rng.next_f32() < 0.6;
    let drive_end = if garage {
        out.buildings.push(building(
            &plot,
            x(-hw + 1.5, -hw + 7.0),
            (setback + 1.0, setback + 7.0),
            1,
            Roof::Flat,
            Use::House,
            rng.next_u64() as u32,
        ));
        setback + 1.0
    } else {
        setback + house_d * 0.5
    };
    out.lots
        .push(plot.lot(x(-hw + 1.5, -hw + 5.0), (0.0, drive_end), Cover::Concrete));
    if rng.next_f32() < 0.5 {
        let centre = plot.at((-hw + 3.25) * m, rng.range(3.0, (drive_end - 3.0).max(3.0)));
        out.props.push(prop(
            PropKind::Car,
            centre,
            perp(plot.along),
            Vec2::new(2.2, 0.9),
            1.5,
            rng,
        ));
    }
    true
}

/// A strip mall: a long row of shop units well back from the road behind
/// its car park, its sign out by the road.
fn mall(out: &mut Parcel, plot: Plot, width: f32, rng: &mut Rng, claims: &mut Claims) -> bool {
    let hw = width * 0.5;
    let shops = rng.range(14.0, 18.0);
    let depth = PARKING_DEPTH + 2.0 + shops + 4.0;
    // The car park terraces where the ground falls away under it.
    if !claim(&plot, ((-hw, hw), (0.0, depth)), LEVEL + 2.0, &[], claims) {
        return false;
    }
    let park = plot.lot((-hw + 5.0, hw - 1.0), (0.0, PARKING_DEPTH), Cover::Parking);
    let bays = ((park.half.x * 2.0 - 2.0) / BAY).floor() as usize;
    let busy = rng.range(0.2, 0.6);
    for (y0, y1) in parking_rows() {
        for k in 0..bays {
            if rng.next_f32() > busy {
                continue;
            }
            let centre = park.point(-park.half.x + 1.0 + (k as f32 + 0.5) * BAY, (y0 + y1) * 0.5);
            out.props.push(prop(
                PropKind::Car,
                centre,
                perp(plot.along),
                Vec2::new(2.2, 0.9),
                1.5,
                rng,
            ));
        }
    }
    out.lots.push(park);
    out.props.push(prop(
        PropKind::Sign,
        plot.at(-hw + 2.5, 3.0),
        plot.along,
        Vec2::new(1.3, 0.25),
        rng.range(6.5, 9.0),
        rng,
    ));
    out.buildings.push(building(
        &plot,
        (-hw + 3.0, hw - 3.0),
        (PARKING_DEPTH + 2.0, PARKING_DEPTH + 2.0 + shops),
        1,
        Roof::Flat,
        Use::Mall,
        rng.next_u64() as u32,
    ));
    true
}

/// An industrial unit: a hangar or two on concrete aprons, and a yard of
/// containers, crates, drums, pipes, scrap and tanks beside them.
fn works(out: &mut Parcel, plot: Plot, width: f32, rng: &mut Rng, claims: &mut Claims) -> bool {
    let hw = width * 0.5;
    let depth = rng.range(40.0, 60.0);
    let sheds = (-hw, (-hw + width * 0.6).min(hw));
    let yard = ((-hw + width * 0.4).max(-hw), hw);
    let level = [(sheds, (8.0, depth)), (yard, (0.0, depth))];
    if !claim(&plot, ((-hw, hw), (0.0, depth)), 20.0, &level, claims) {
        return false;
    }
    let mut x = -hw + 2.0;
    for n in 0..2 {
        let length = if n == 0 {
            rng.range(22.0, 36.0).min(width * 0.55)
        } else {
            rng.range(20.0, 30.0)
        };
        if n > 0 && (hw - 1.0 - (x + length) < 16.0 || rng.next_f32() < 0.5) {
            break;
        }
        let deep = rng.range(22.0, 34.0).min(depth - 12.0);
        out.lots
            .push(plot.lot((x, x + length), (0.0, 8.0), Cover::Concrete));
        let roof = if rng.next_f32() < 0.6 {
            Roof::Barrel
        } else {
            Roof::Flat
        };
        out.buildings.push(building(
            &plot,
            (x, x + length),
            (8.0, 8.0 + deep),
            2,
            roof,
            Use::Hangar,
            rng.next_u64() as u32,
        ));
        x += length + 4.0;
    }
    let yard = (x - 1.0, hw - 1.0);
    if yard.1 - yard.0 >= 12.0 {
        let lot = plot.lot(yard, (2.0, depth - 1.0), Cover::Hardstand);
        junk(
            out,
            &plot,
            (yard.0 + 1.5, yard.1 - 1.5),
            (3.5, depth - 2.5),
            rng,
        );
        out.lots.push(lot);
    }
    true
}

/// Scatters junk over the yard `x` by `y` of `plot`, one thing per cell of
/// a loose grid.
fn junk(out: &mut Parcel, plot: &Plot, x: (f32, f32), y: (f32, f32), rng: &mut Rng) {
    const CELL: Vec2 = Vec2::new(8.5, 7.5);
    let (nx, ny) = (
        ((x.1 - x.0) / CELL.x).floor() as usize,
        ((y.1 - y.0) / CELL.y).floor() as usize,
    );
    let across = perp(plot.along);
    for i in 0..nx {
        for j in 0..ny {
            let roll = rng.next_f32();
            let (kind, half, height, turned) = match roll {
                r if r < 0.3 => {
                    let stack = if rng.next_f32() < 0.35 { 2.0 } else { 1.0 };
                    (
                        PropKind::Container,
                        Vec2::new(3.05, 1.22),
                        2.6 * stack,
                        rng.next_f32() < 0.3,
                    )
                }
                r if r < 0.42 => (
                    PropKind::Crates,
                    Vec2::new(1.8, 1.4),
                    rng.range(1.0, 2.2),
                    false,
                ),
                r if r < 0.54 => (PropKind::Barrels, Vec2::new(1.2, 0.7), 0.95, false),
                r if r < 0.64 => (PropKind::Pipes, Vec2::new(3.5, 1.1), 1.2, false),
                r if r < 0.78 => (
                    PropKind::Scrap,
                    Vec2::new(2.8, 2.4),
                    rng.range(1.6, 2.6),
                    false,
                ),
                r if r < 0.84 => (PropKind::Tank, Vec2::splat(2.4), rng.range(4.0, 7.0), false),
                _ => continue,
            };
            let reach = if turned {
                Vec2::new(half.y, half.x)
            } else {
                half
            };
            let slack = (CELL * 0.5 - reach - Vec2::splat(0.4)).max(Vec2::ZERO);
            let cx = x.0 + (i as f32 + 0.5) * CELL.x + rng.range(-slack.x, slack.x);
            let cy = y.0 + (j as f32 + 0.5) * CELL.y + rng.range(-slack.y, slack.y);
            let along = if turned { across } else { plot.along };
            out.props
                .push(prop(kind, plot.at(cx, cy), along, half, height, rng));
        }
    }
}

/// What a field grows, the commoner crops likelier.
fn crop(rng: &mut Rng) -> Crop {
    match rng.next_f32() {
        r if r < 0.28 => Crop::Wheat,
        r if r < 0.42 => Crop::Barley,
        r if r < 0.6 => Crop::Green,
        r if r < 0.75 => Crop::Ploughed,
        r if r < 0.92 => Crop::Pasture,
        _ => Crop::Rapeseed,
    }
}

/// A field `back` metres back from the road and, often, another behind it,
/// with bales lying about a harvested one.
pub(super) fn fields(
    out: &mut Parcel,
    plot: Plot,
    width: f32,
    back: f32,
    rng: &mut Rng,
    claims: &mut Claims,
) -> bool {
    let hw = width * 0.5;
    let depth = rng.range(45.0, 120.0);
    let (x, y) = ((-hw + 2.0, hw - 2.0), (back, back + depth));
    if !claim(&plot, (x, y), 0.35 * width.max(depth), &[], claims) {
        return false;
    }
    let grows = crop(rng);
    out.lots.push(plot.lot(x, y, Cover::Field(grows)));
    if matches!(grows, Crop::Wheat | Crop::Barley) && rng.next_f32() < 0.4 {
        for _ in 0..(rng.range(3.0, 10.0) as usize) {
            let at = plot.at(
                rng.range(x.0 + 4.0, x.1 - 4.0),
                rng.range(y.0 + 4.0, y.1 - 4.0),
            );
            let along = Vec2::from_angle(rng.range(0.0, std::f32::consts::TAU));
            out.props.push(prop(
                PropKind::HayBale,
                at,
                along,
                Vec2::new(0.6, 0.75),
                1.5,
                rng,
            ));
        }
    }
    // The field behind, a little offset and a different size.
    if back == 0.0 && rng.next_f32() < 0.65 {
        let shift = rng.range(-12.0, 12.0);
        let behind = Plot {
            origin: plot.origin + plot.along * shift,
            ..plot
        };
        fields(
            out,
            behind,
            width * rng.range(0.7, 1.2),
            back + depth + 4.0,
            rng,
            claims,
        );
    }
    true
}

/// A farmstead: the farmhouse and a barn round a gravel yard, a silo, some
/// bales, and a field behind.
fn farmyard(out: &mut Parcel, plot: Plot, width: f32, rng: &mut Rng, claims: &mut Claims) -> bool {
    let hw = width * 0.5;
    let depth = rng.range(40.0, 52.0);
    let level = [
        ((-hw, -hw + 16.0), (4.0, 15.0)),
        ((hw - 26.0, hw), (7.0, 22.0)),
    ];
    if !claim(&plot, ((-hw, hw), (0.0, depth)), 18.0, &level, claims) {
        return false;
    }
    out.lots
        .push(plot.lot((-hw + 1.0, hw - 1.0), (3.0, depth - 2.0), Cover::Gravel));
    let house_w = rng.range(10.0, 12.0);
    out.buildings.push(building(
        &plot,
        (-hw + 3.0, -hw + 3.0 + house_w),
        (5.0, 5.0 + rng.range(8.0, 9.5)),
        2,
        Roof::Gable,
        Use::House,
        rng.next_u64() as u32,
    ));
    let (barn_w, barn_d) = (rng.range(16.0, 22.0), rng.range(10.0, 13.0));
    out.buildings.push(building(
        &plot,
        (hw - 3.0 - barn_w, hw - 3.0),
        (8.0, 8.0 + barn_d),
        2,
        Roof::Gable,
        Use::Barn,
        rng.next_u64() as u32,
    ));
    let silo = plot.at(hw - 6.0, 8.0 + barn_d + 5.0);
    let height = rng.range(9.0, 12.0);
    out.props.push(prop(
        PropKind::Tank,
        silo,
        plot.along,
        Vec2::splat(2.4),
        height,
        rng,
    ));
    for k in 0..(rng.range(2.0, 6.0) as usize) {
        let at = plot.at(hw - 5.0 - barn_w + k as f32 * 2.2, 8.0 + barn_d + 3.0);
        out.props.push(prop(
            PropKind::HayBale,
            at,
            perp(plot.along),
            Vec2::new(0.6, 0.75),
            1.5,
            rng,
        ));
    }
    fields(
        out,
        plot,
        width * rng.range(1.0, 1.8),
        depth + 4.0,
        rng,
        claims,
    );
    true
}
