"""Writes the generated half of assets/models/stratos.model: the body shell,
the glasshouse and the livery stripes that lie on them.

    python tools/stratos_model.py

The car is described by a few curves along its length, traced from a side
elevation of the Lancia Stratos HF Group 4 (3.71 m long, 2.18 m wheelbase,
1.75 m wide, 1.11 m tall): floor, shoulder, widths. This script turns them
into loft sections and replaces everything between the `# >>> generated`
and `# <<< generated` lines of the model. Units are real metres, ground at
y = 0, the middle of the wheelbase at z = 0, forward -z.
"""

import math
import pathlib

MODEL = pathlib.Path(__file__).resolve().parent.parent / "assets/models/stratos.model"

AXLE = 1.09  # half the wheelbase
HUB = 0.323  # wheel radius
ARCH = 0.355  # radius of the arch opening
WELL = 0.56  # inner wall of the wheel wells


def pl(table, z):
    """Piecewise-linear interpolation through `table`."""
    if z <= table[0][0]:
        return table[0][1]
    for (z0, v0), (z1, v1) in zip(table, table[1:]):
        if z <= z1:
            return v0 + (v1 - v0) * (z - z0) / (z1 - z0)
    return table[-1][1]


FLOOR = [(-1.90, 0.25), (-1.80, 0.225), (-1.60, 0.19), (-1.45, 0.17), (-0.73, 0.16),
         (-0.60, 0.15), (0.60, 0.15), (0.73, 0.16), (1.45, 0.19), (1.60, 0.21),
         (1.72, 0.25), (1.80, 0.27)]
# The fender crest, belt line and rear deck edge: the car's silhouette below
# the glass. A straight wedge from the nose to the screen, a kick up behind
# the door, then down to the tail.
SHOULDER = [(-1.90, 0.415), (-0.94, 0.81), (-0.39, 0.85), (0.36, 0.86), (0.74, 0.96),
            (1.72, 0.835), (1.80, 0.83)]
# Half-width low on the flank. The arches are flared boxes, so it steps.
WIDTH = [(-1.90, 0.60), (-1.83, 0.70), (-1.75, 0.77), (-1.62, 0.83), (-1.47, 0.87),
         (-1.45, 0.875), (-0.73, 0.875), (-0.66, 0.815), (0.0, 0.81), (0.64, 0.83),
         (0.73, 0.885), (1.45, 0.885), (1.52, 0.845), (1.72, 0.82), (1.80, 0.80)]
CREST = [(-1.90, 0.50), (-1.60, 0.66), (-1.30, 0.73), (-0.94, 0.74), (-0.39, 0.72),
         (0.62, 0.72), (0.90, 0.77), (1.45, 0.77), (1.80, 0.72)]
# Top of the flank's lower panel: the flares' shelves, the crease between.
KNEE = [(-1.90, 0.34), (-1.45, 0.50), (-0.73, 0.60), (-0.66, 0.62), (0.66, 0.62),
        (0.73, 0.76), (1.45, 0.76), (1.52, 0.64), (1.80, 0.60)]
SHELF = [(-1.90, 0.01), (-1.45, 0.03), (-0.73, 0.03), (-0.66, 0.01), (0.66, 0.012),
         (0.73, 0.07), (1.45, 0.07), (1.52, 0.012), (1.80, 0.01)]


def arch_roof(z):
    """Height of the wheel arch's roof at `z`, or None outside an arch."""
    for centre in (-AXLE, AXLE):
        dz = abs(z - centre)
        if dz < ARCH - 1e-6:
            return HUB + math.sqrt(ARCH * ARCH - dz * dz)
    return None


def deck(z):
    s = pl(SHOULDER, z)
    if z < -0.94:  # the bonnet dips between the fenders
        return s - 0.04 * math.sin(math.pi * (z + 1.90) / 0.96)
    if z > 0.74:
        return s + 0.012
    return s


def section(z, arch=True):
    """One half cross-section, floor centre round to deck centre."""
    f, s, w, ws = pl(FLOOR, z), pl(SHOULDER, z), pl(WIDTH, z), pl(CREST, z)
    a = arch_roof(z) if arch else None
    knee = pl(KNEE, z)
    if a is not None:
        knee = max(knee, a + 0.03)
    knee = min(knee, s - 0.035)
    shelf = pl(SHELF, z)
    if a is None:
        low = [(WELL, f), (w - 0.025, f), (w, f + 0.025)]
    else:
        low = [(WELL, a), (w - 0.02, a), (w, a + 0.012)]
    d = deck(z)
    return [(0, f), (WELL, f)] + low + [
        (w, knee), (w, knee),
        (w - shelf, min(knee + shelf * 0.35 + 0.005, s - 0.02)),
        (ws + 0.03, s - 0.015), (ws - 0.02, s), (ws - 0.02, s),
        (0.42 * ws, d + 0.004), (0, d)]


def flank_x(z, y):
    """Half-width of the body's side at height `y`."""
    pts = section(z)[4:10]
    for (x0, y0), (x1, y1) in zip(pts, pts[1:]):
        if y <= y1 and y1 > y0:
            return x0 + (x1 - x0) * (y - y0) / (y1 - y0)
    return pts[-1][0]


def deck_y(z, x):
    """Height of the bonnet or deck at `x` from the centreline."""
    (x2, y2), _, (x1, y1), (x0, y0) = section(z)[9:13]
    if x < x1:
        return y0 + (y1 - y0) * x / x1
    return y1 + (y2 - y1) * min((x - x1) / (x2 - x1), 1.0)


def n(v):
    text = f"{v:.3f}".rstrip("0").rstrip(".")
    return "0" if text == "-0" else text


def row2(z, pts):
    return f"  | z={n(z)} " + " ".join(f"{n(x)},{n(y)}" for x, y in pts)


def row3(pts):
    return "  | " + " ".join(f"{n(x)},{n(y)},{n(z)}" for x, y, z in pts)


def body():
    out = ["loft closed caps smooth half"]
    # The nose's face leans back to the chin, the tail's forward to its foot.
    out.append(row3([(x, y, -1.90 + (0.415 - y) * 0.2) for x, y in section(-1.90)]))
    zs = [-1.83, -1.75, -1.62, -1.47]
    for centre in (-AXLE, AXLE):
        zs.append(("edge", centre - ARCH))
        for deg in (1.5, 12, 30, 50, 70, 90, 110, 130, 150, 168, 178.5):
            zs.append(centre - ARCH * math.cos(math.radians(deg)))
        zs.append(("edge", centre + ARCH))
        if centre < 0:
            zs += [-0.66, -0.5, -0.3, -0.1, 0.1, 0.3, 0.5, 0.64]
    zs += [1.52, 1.60, 1.68]
    for z in zs:
        if isinstance(z, tuple):
            out.append(row2(z[1], section(z[1], arch=False)))
        else:
            out.append(row2(z, section(z)))
    out.append(row3([(x, y, 1.80 - (0.83 - y) * 0.12) for x, y in section(1.80)]))
    return out


# ------------------------------------------------------------ glasshouse
# The belt (where glass meets body) and the roof's edge, as plan curves: a
# near-semicircular screen base, a shallow arc along the screen's top, then
# the sides back to the rear of the cab.
BELT_C, BELT_R, BELT_SWEEP = -0.2195, 0.7205, math.radians(76.3)
ROOF_C, ROOF_R, ROOF_SWEEP = 0.673, 0.963, math.radians(31.3)
SCREEN_U = [0, 0.14, 0.28, 0.42, 0.56, 0.70, 0.82, 0.92, 1.0]
SIDE_V = [0.0, 0.1, 0.3, 0.5, 0.7, 0.85, 1.0]
CAB_REAR = 0.62
ROOF_SIDE = [(-0.15, 0.50), (0.20, 0.53), (0.46, 0.52), (CAB_REAR, 0.50)]
ROOF_CROWN = [(-0.29, 1.09), (-0.15, 1.115), (0.10, 1.135), (CAB_REAR, 1.13)]


def belt_height(z):
    return pl(SHOULDER, z) - 0.025


def screen_pair(u):
    """Belt and roof-edge points of the screen, `u` from centre to pillar."""
    tb, tr = u * BELT_SWEEP, u * ROOF_SWEEP
    zb = BELT_C - BELT_R * math.cos(tb)
    zr = ROOF_C - ROOF_R * math.cos(tr)
    belt = (BELT_R * math.sin(tb), belt_height(zb), zb)
    roof = (ROOF_R * math.sin(tr), 1.09 + 0.01 * u, zr)
    return belt, roof


def side_pair(v):
    """Belt and roof-edge points of the side glass, front to rear."""
    zb = -0.39 + v * 0.75
    zr = -0.15 + v * 0.61
    belt = (0.70 + 0.02 * v, belt_height(zb), zb)
    roof = (pl(ROOF_SIDE, zr), 1.10, zr)
    return belt, roof


def wall_pairs():
    """Every belt/roof pair down the right-hand side, centre to rear."""
    pairs = [screen_pair(u) for u in SCREEN_U] + [side_pair(v) for v in SIDE_V[1:]]
    pairs.append(((0.72, belt_height(CAB_REAR), CAB_REAR), (0.50, 1.10, CAB_REAR)))
    return pairs


def lerp3(a, b, t):
    return tuple(p + (q - p) * t for p, q in zip(a, b))


def pushed(p, by):
    """`p` moved `by` out from the cab's middle."""
    x, y, z = p
    dx, dy, dz = x, (y - 0.6) * 0.5, z - 0.05
    length = math.sqrt(dx * dx + dy * dy + dz * dz) or 1.0
    return (x + dx / length * by, y + dy / length * by, z + dz / length * by)


def wall_section(pair, lo=0.0, hi=1.0, out=0.0):
    belt, roof = pair
    pts = [lerp3(belt, roof, t) for t in (lo, (lo + hi) / 2, hi)]
    pts[1] = pushed(pts[1], 0.012)
    return [pushed(p, out) for p in pts]


def quad(pts, towards):
    """One flat stripe panel through `pts`, facing `towards`."""
    (ax, ay, az), (bx, by, bz), _, (dx, dy, dz) = pts
    u, v = (bx - ax, by - ay, bz - az), (dx - ax, dy - ay, dz - az)
    normal = (u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0])
    if sum(p * q for p, q in zip(normal, towards)) < 0:
        normal = tuple(-c for c in normal)
    length = math.sqrt(sum(c * c for c in normal))
    points = " ".join(f"{n(x)},{n(y)},{n(z)}" for x, y, z in pts)
    return f"poly {points} normal={','.join(n(c / length) for c in normal)} mirror"


LIFT = 0.008  # how far a stripe stands off the panel under it


def mirror3(pts):
    return [(-x, y, z) for x, y, z in pts]


def rings(pairs, lo=0.0, hi=1.0, out=0.0):
    """A loft of the cab's wall through `pairs` and their mirror images:
    three rings round the cab, low to high, so its middle is inside them."""
    right = [wall_section(pair, lo, hi, out) for pair in pairs]
    rows = []
    for k in range(3):
        ring = [s[k] for s in right]
        rows.append(row3(mirror3(ring[:0:-1]) + ring))
    return ["loft smooth"] + rows


def glasshouse():
    pairs = wall_pairs()
    out = ["# Pillars and roof in the car's colour, the glass laid over them."]
    out += rings(pairs)
    out.append("loft closed smooth half")
    for _, roof in pairs:
        x, y, z = roof
        x = max(x, 0.003)
        crown = pl(ROOF_CROWN, z)
        out.append(row2(z, [(0, crown), (x * 0.55, crown - (crown - y) * 0.25), (x, y)]))
    out.append("poly -0.72,0.86,0.62 0.72,0.86,0.62 0.50,1.10,0.62 -0.50,1.10,0.62 normal=0,0,1")
    return out


def glass():
    out = rings([screen_pair(u * 0.965) for u in SCREEN_U], 0.05, 0.94, 0.007)
    edge = []
    for v in [0.07] + SIDE_V[1:]:
        lo = 0.30 - 0.18 * min(v / 0.3, 1.0)  # the glass comes to a point
        edge.append(wall_section(side_pair(v), lo, 0.90, 0.007))
    for k in (0, 1):  # two rows of panes, to follow the glass's curve
        out += [quad([a[k], b[k], b[k + 1], a[k + 1]], (1, 0.4, 0))
                for a, b in zip(edge, edge[1:])]
    return out


# ---------------------------------------------------------------- livery
def flank_strip(zs, low, high):
    """A stripe low on the flank: `low(z)` to `high(z)` at each of `zs`."""
    edge = [[(flank_x(z, y) + LIFT, y, z) for y in (low(z), high(z))] for z in zs]
    return [quad([a[0], b[0], b[1], a[1]], (1, 0, 0)) for a, b in zip(edge, edge[1:])]


def slant_strip(z_at, width, y0, y1, rows=9):
    """A band rising up the flank, its leading edge at `z_at(y)`."""
    edge = []
    for i in range(rows):
        y = y0 + (y1 - y0) * i / (rows - 1)
        edge.append([(flank_x(z, min(y, pl(SHOULDER, z) - 0.002)) + LIFT, y, z)
                     for z in (z_at(y), z_at(y) + width)])
    return [quad([a[0], a[1], b[1], b[0]], (1, 0, 0)) for a, b in zip(edge, edge[1:])]


def bonnet_strip(x_at, width, z0, z1, rows=9):
    """A band along the bonnet, its inner edge at `x_at(z)`."""
    edge = []
    for i in range(rows):
        z = z0 + (z1 - z0) * i / (rows - 1)
        edge.append([(x, deck_y(z, x) + LIFT, z) for x in (x_at(z), x_at(z) + width)])
    return [quad([a[0], a[1], b[1], b[0]], (0, 1, 0)) for a, b in zip(edge, edge[1:])]


def livery():
    out = ["colour green"]
    sill = lambda z: pl(FLOOR, z) + 0.03
    out += flank_strip([-0.66, -0.4, 0.0, 0.4, 0.66], sill, lambda z: 0.34)
    out += flank_strip([-1.83, -1.75, -1.62, -1.47], sill,
                       lambda z: min(pl(KNEE, z), pl(SHOULDER, z) - 0.035) - 0.004)
    # The tail of the big A behind the door, and the V on the bonnet.
    rise = lambda y: 0.02 + (y - 0.34) * 0.85
    out += slant_strip(rise, 0.22, 0.34, 0.93)
    vee = lambda z: 0.16 + (z + 1.62) * 0.70
    out += bonnet_strip(vee, 0.10, -1.60, -0.99)
    out.append("colour red")
    out += slant_strip(lambda y: rise(y) - 0.15, 0.09, 0.34, 0.62, rows=5)
    out += bonnet_strip(lambda z: vee(z) - 0.09, 0.045, -1.60, -0.99)
    return out


def vent():
    """The radiator's outlet in the bonnet."""
    edge = [[(x, deck_y(z, abs(x)) + LIFT * 0.7, z) for x in (-0.3, 0.3)]
            for z in (-1.52, -1.38, -1.24)]
    return [quad([a[0], a[1], b[1], b[0]], (0, 1, 0)).removesuffix(" mirror")
            for a, b in zip(edge, edge[1:])]


def main():
    house = glasshouse()
    lines = ["part paint", "gloss 1", "colour white"] + body() + house
    lines += ["part body", "gloss 1", "colour glass"] + glass()
    lines += ["gloss 0.3", "colour trim"] + vent()
    lines += ["gloss 0.9"] + livery()
    text = MODEL.read_text()
    head, rest = text.split("# >>> generated\n", 1)
    _, tail = rest.split("# <<< generated\n", 1)
    MODEL.write_text(head + "# >>> generated\n" + "\n".join(lines) + "\n# <<< generated\n" + tail,
                     newline="\n")
    print(f"{MODEL.name}: {len(lines)} generated lines, {text.count(chr(10))} before")


if __name__ == "__main__":
    main()
