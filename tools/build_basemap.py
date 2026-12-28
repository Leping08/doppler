# /// script
# dependencies = ["shapely>=2.1", "pyshp", "numpy", "mapbox-earcut>=1.0,<2"]
# ///
"""Builds assets/{basemap.bin,places.tsv,sites.tsv,counties.tsv,shields.tsv,zones.bin} from public-domain sources.

    uv run tools/build_basemap.py <download-dir>          everything
    uv run tools/build_basemap.py <download-dir> names    only counties.tsv and shields.tsv
    uv run tools/build_basemap.py <download-dir> zones    only zones.bin

Sources: US Census cartographic boundaries and TIGER primary roads, Natural Earth 10m, the NWS radar
station list, and the NWS's own zones (weather.gov/gis), which it redraws about twice a year: put the new
files' names in ZONES. Coordinates are Web Mercator, 0..1 over the world with y down, stored as
offsets from ORIGIN so f32 keeps about a metre of precision across North America.
"""
import csv, io, json, math, re, struct, sys, urllib.request, zipfile, zlib
from collections import defaultdict
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import mapbox_earcut, numpy as np, shapefile, shapely
from shapely.geometry import shape, box
from shapely.ops import unary_union, linemerge, polygonize

SRC = Path(sys.argv[1])
OUT = Path(__file__).resolve().parent.parent / "assets"
CENSUS, NE = "https://www2.census.gov/geo/tiger", "https://naciscdn.org/naturalearth/10m"
URLS = {
    "cb_2021_us_county_500k.zip": f"{CENSUS}/GENZ2021/shp/", "cb_2023_us_county_500k.zip": f"{CENSUS}/GENZ2023/shp/", "cb_2023_us_state_500k.zip": f"{CENSUS}/GENZ2023/shp/",
    "tl_2023_us_primaryroads.zip": f"{CENSUS}/TIGER2023/PRIMARYROADS/",
    "ne_10m_admin_0_countries_lakes.zip": f"{NE}/cultural/", "ne_10m_populated_places.zip": f"{NE}/cultural/",
    "ne_10m_lakes.zip": f"{NE}/physical/",
    "2023_Gaz_place_national.zip": "https://www2.census.gov/geo/docs/maps-data/data/gazetteer/2023_Gazetteer/",
    "sub-est2023.csv": "https://www2.census.gov/programs-surveys/popest/datasets/2020-2023/cities/totals/",
}
WSOM = "https://www.weather.gov/source/gis/Shapefiles"
# What warnings are for: counties, forecast zones on land, near the shore and far out, and fire weather zones,
# whose codes look like forecast zones' but are other ground.
ZONES = {
    "c_16ap26.zip": lambda r: r["STATE"] + "C" + r["FIPS"][2:],
    "z_16ap26.zip": lambda r: r["STATE_ZONE"][:2] + "Z" + r["STATE_ZONE"][2:],
    "mz16ap26.zip": lambda r: r["ID"],
    "oz16ap26.zip": lambda r: r["ID"],
    "fz16ap26.zip": lambda r: "fire/" + r["STATE_ZONE"][:2] + "Z" + r["STATE_ZONE"][2:],
}
URLS |= {name: f"{WSOM}/{'County' if name.startswith('c_') else 'WSOM'}/" for name in ZONES}
METRE = 1 / 40_075_017 / math.cos(math.radians(38))
WEST, SOUTH, EAST, NORTH = -180, 7, -50, 74
# The map's lines are kept in squares this wide, so that only those in view are drawn.
CELL = 1 / 96
# Steps across the world: about 60 metres each at 38°N.
ZONE_GRID = 1 << 19
GREAT_LAKES = ("Lake Superior", "Lake Michigan", "Lake Huron", "Lake Erie", "Lake Ontario")
# Where the radar list's own name is misspelled, abbreviated, or no longer says which city it's for.
AIRPORT_NAMES = {"TBWI": "Baltimore", "TCMH": "Columbus", "TDFW": "Dallas/Fort Worth", "TDJT": "West Palm Beach", "TICH": "Wichita",
                 "TLVE": "Cleveland", "TSDF": "Louisville"}


def merc(xy):
    lon, lat = np.asarray(xy, float)[:, 0], np.radians(np.asarray(xy, float)[:, 1])
    return np.column_stack([(lon + 180) / 360, 0.5 - np.arcsinh(np.tan(lat)) / (2 * math.pi)])


ORIGIN = merc([(-98.0, 39.0)])[0]


def fetch(name):
    path = SRC / name
    if not path.exists():
        urllib.request.urlretrieve(URLS[name] + name, path)
    return path


def load(name, keep=lambda r: True):
    for item in shapefile.Reader(str(fetch(name)), encoding="utf-8").iterShapeRecords():
        record = item.record.as_dict()
        if keep(record):
            yield record, item.shape


def area(items):
    window = box(WEST, SOUTH, EAST, NORTH)
    for record, geometry in items:
        clipped = shapely.make_valid(shape(geometry)).intersection(window)
        if not clipped.is_empty:
            yield record, shapely.transform(clipped, merc)


def polygons(geometry):
    return [g for g in shapely.get_parts(geometry) if g.geom_type == "Polygon"]


def lines(geometry):
    if geometry.geom_type == "MultiLineString":
        geometry = linemerge(geometry)
    return [g for g in shapely.get_parts(geometry) if g.geom_type == "LineString"]


def shared_edges(coverage):
    """Edges two members of a coverage have in common, each once."""
    seen = defaultdict(int)
    for geometry in coverage:
        for polygon in polygons(geometry):
            for ring in [polygon.exterior, *polygon.interiors]:
                c = np.asarray(ring.coords)
                for a, b in zip(map(tuple, c), map(tuple, c[1:])):
                    seen[min(a, b), max(a, b)] += 1
    return np.array([a + b for (a, b), n in seen.items() if n > 1])


def segments(geoms):
    return np.vstack([np.hstack([c[:-1], c[1:]]) for c in (np.asarray(g.coords) for g in geoms)])


def ground(points):
    """Latitudes, longitudes and Mercator units per kilometre at Mercator points."""
    lat = np.degrees(np.arctan(np.sinh((0.5 - points[:, 1]) * 2 * math.pi)))
    return lat, points[:, 0] * 360 - 180, 1000 / (2 * math.pi * 6_371_000 * np.cos(np.radians(lat)))


def county_name(record):
    """As the Weather Service writes it: "City of Norfolk" in Virginia, but "Baltimore City"."""
    name = record["NAMELSAD"]
    if name.endswith(" city"):
        name = name.removesuffix(" city")
        return f"City of {name}" if record["STUSPS"] == "VA" else name.removesuffix(" City") + " City"
    return name


def name_spots(geometry, aspect):
    """Up to three places for a name in a county, best first, each with the widest box of the name's
    shape that stays inside. The spares are for when a town has the first."""
    shapely.prepare(geometry)
    west, north, east, south = geometry.bounds
    xs, ys = np.meshgrid(np.linspace(west, east, 23)[1:-1], np.linspace(north, south, 23)[1:-1])
    points = np.column_stack([xs.ravel(), ys.ravel()])
    fits, over = np.zeros(len(points)), np.full(len(points), (east - west) / 2)
    for _ in range(9):
        half = (fits + over) / 2
        x, y = points.T
        inside = shapely.contains_properly(geometry, shapely.box(x - half, y - half / aspect, x + half, y + half / aspect))
        fits, over = np.where(inside, half, fits), np.where(inside, over, half)
    centre = np.asarray(geometry.centroid.coords)[0]
    away = np.hypot(*(points - centre).T)
    spots = []
    # Near the middle beats a little more room.
    free = fits > 0
    while free.any() and len(spots) < 3:
        good = free & (fits >= 0.88 * fits[free].max())
        best = np.flatnonzero(good)[away[good].argmin()]
        if spots and fits[best] < 0.6 * fits[spots[0]]:
            break
        spots.append(best)
        free &= np.abs(points[:, 1] - points[best, 1]) > 0.2 * (south - north)
    return points[spots], 2 * fits[spots]


def write_counties(counties, shapes):
    rows = []
    for (record, _), geometry in zip(counties, shapes):
        name = county_name(record)
        points, widths = name_spots(geometry, len(name) * 7 / 16)
        if not len(points):
            # Honolulu County's far islands stretch the grid until it misses Oahu.
            points, widths = name_spots(max(polygons(geometry), key=lambda g: g.area), len(name) * 7 / 16)
        if len(points):
            lat, lon, km = ground(points)
            rows.append("\t".join([name, *(f"{a:.3f} {o:.3f} {w:.1f}" for a, o, w in zip(lat, lon, widths / km))]))
    (OUT / "counties.tsv").write_text("".join(r + "\n" for r in sorted(rows)), encoding="utf-8")
    print("counties", len(rows))


def write_names(counties, shapes):
    write_counties(counties, shapes)
    places = [line.split("\t") for line in (OUT / "places.tsv").read_text(encoding="utf-8").splitlines()]
    write_shields(merc([(float(lon), float(lat)) for _, lat, lon, people in places if int(people) >= 200_000]))


def interstate(name):
    """The number on an interstate's shield, from a TIGER name such as "I- 35 E" or "I- H-1"."""
    # Business routes have shields of their own. I-181 became I-26 years ago.
    if re.search(r"\b(Bus|Spr)\b", name):
        return None
    found = re.search(r"I- ?-?(?:H-?(\d+)|(\d+)(?: ?([EWC])\b)?)", name)
    if not found or found[2] == "181":
        return None
    hawaii, number, branch = found.groups()
    if hawaii:
        return "H" + hawaii
    # Only these really split into lettered branches. Elsewhere the letter is the way a carriageway runs.
    return number + (branch or "" if number in ("35", "69") else "")


def write_shields(big_cities):
    """Points along each interstate, each with how many kilometres it is from those listed before it.
    Showing those farther apart than some distance on screen spaces them evenly at any zoom."""
    STEP, JOIN, CLOSEST = 1.0, 8.0, 8.0
    routes = defaultdict(list)
    for record, geometry in load("tl_2023_us_primaryroads.zip", lambda r: r["RTTYP"] == "I"):
        number = interstate(record["FULLNAME"])
        if number:
            routes[number] += lines(shapely.transform(shape(geometry), merc))
    samples = {}
    for number, parts in routes.items():
        km = ground(np.array([p.coords[0] for p in parts]))[2] * STEP
        counts = [max(1, int(p.length / k)) for p, k in zip(parts, km)]
        samples[number] = np.vstack([shapely.get_coordinates(shapely.line_interpolate_point(p, (np.arange(n) + 0.5) / n, normalized=True))
                                     for p, n in zip(parts, counts)])
    everything = np.vstack(list(samples.values()))
    owner = np.repeat(np.arange(len(samples)), [len(s) for s in samples.values()])
    tree, cities = shapely.STRtree(shapely.points(everything)), shapely.STRtree(shapely.points(big_cities))
    rows = []
    for i, (number, points) in enumerate(samples.items()):
        km = ground(points)[2]
        dots = shapely.points(points)
        # Near a junction a shield could be on either road, and a big city's name needs the room.
        near, other = tree.query(dots, predicate="dwithin", distance=4 * km)
        worth = np.ones(len(points))
        worth[np.unique(near[owner[other] != i])] /= 3
        worth[np.unique(cities.query(dots, predicate="dwithin", distance=25 * km)[0])] /= 3
        # A number can be on several roads far apart, and a road can be in pieces.
        joined = shapely.get_parts(shapely.union_all(shapely.buffer(dots, JOIN / 2 * km, quad_segs=2)))
        piece_of, room = np.zeros(len(points), int), np.zeros(len(points))
        for j, piece in enumerate(joined):
            members = np.flatnonzero(shapely.contains(piece, dots))
            piece_of[members] = j
            p = points[members]
            far = lambda a: np.hypot(*(p - a).T)
            one = p[far(p[0]).argmax()]
            two = p[far(one).argmax()]
            # No nearer an end than half the way to another shield.
            room[members] = 2 * np.minimum(far(one), far(two)) / km[members]
        # A road's first shield shows while the whole road is still short on screen.
        first, apart = np.full(len(joined), 3), np.full(len(points), np.inf)
        while True:
            free = np.minimum(room * first[piece_of], apart)
            best = np.where(free < CLOSEST, 0, free * worth).argmax()
            if free[best] < CLOSEST:
                break
            lat, lon, _ = ground(points[best:best + 1])
            rows.append((number, lat[0], lon[0], free[best]))
            first[piece_of[best]] = 1
            apart = np.minimum(apart, np.hypot(*(points - points[best]).T) / km)
    rows.sort(key=lambda r: -r[3])
    (OUT / "shields.tsv").write_text("".join(f"{n}\t{a:.4f}\t{o:.4f}\t{k:.0f}\n" for n, a, o, k in rows))
    print("shields", len(rows), "on", len(samples), "interstates")


def with_old_connecticut(counties):
    """The counties, but Connecticut's own eight in place of the planning regions the Census has drawn
    since 2022: the Weather Service still warns by county. They fill the state's outline as it is, so
    that its border stays shared with the states around it."""
    ours = lambda r: r["STUSPS"] == "CT"
    old = list(area(load("cb_2021_us_county_500k.zip", ours)))
    outline = shapely.coverage_union_all([g for r, g in counties if ours(r)])
    corners = shapely.points(shapely.get_coordinates(outline))
    tree, coast = shapely.STRtree(corners), shapely.union_all([g for _, g in old]).boundary
    between = []
    for line in lines(linemerge([shapely.LineString([e[:2], e[2:]]) for e in shared_edges([g for _, g in old])])):
        c = shapely.get_coordinates(line)
        for end in (0, -1):
            # Where a border meets the outline, it has to meet it at a corner the neighbour has too.
            if coast.distance(shapely.Point(c[end])) < METRE:
                c[end] = shapely.get_coordinates(corners[tree.nearest(shapely.Point(c[end]))])[0]
        between.append(shapely.LineString(c))
    pieces = defaultdict(list)
    for piece in polygonize(unary_union([outline.boundary, *between])):
        if outline.contains(piece.representative_point()):
            pieces[max(range(len(old)), key=lambda i: old[i][1].intersection(piece).area)].append(piece)
    drawn = [(record, shapely.coverage_union_all(pieces[i])) for i, (record, _) in enumerate(old)]
    at = next(i for i, (r, _) in enumerate(counties) if ours(r))
    return counties[:at] + drawn + [c for c in counties[at:] if not ours(c[0])]


def varints(numbers):
    """Whole numbers of either sign, small ones in one byte."""
    out = bytearray()
    for n in numbers:
        n = 2 * n if n >= 0 else -2 * n - 1
        while n > 127:
            out.append(n & 127 | 128)
            n >>= 7
        out.append(n)
    return bytes(out)


def zone_rings(name, code):
    """The outline of each zone in a file, simplified so that neighbours still share their borders, on a grid
    fine enough that no corner moves far and coarse enough that shared corners are the same whole numbers."""
    # Outlines at sea are followed from farther off.
    tolerance = 800 if name[:2] in ("mz", "oz") else 400
    parts = defaultdict(list)
    for record, geometry in area(load(name)):
        parts[code(record)].append(geometry)
    # Some zones come in pieces, one for each office.
    whole = [shapely.union_all(g) for g in parts.values()]
    rings = {}
    for zone, geometry in zip(parts, shapely.coverage_simplify(whole, tolerance * METRE)):
        found = sorted(polygons(geometry), key=lambda p: -p.area)
        # An islet too small to see would only cost room.
        found = [p for i, p in enumerate(found) if i == 0 or p.area > (900 * METRE) ** 2]
        grids = []
        for ring in (r for p in found for r in [p.exterior, *p.interiors]):
            corners = np.round(np.asarray(ring.coords) * ZONE_GRID).astype(int)
            corners = corners[np.r_[True, (np.diff(corners, axis=0) != 0).any(1)]][:-1]
            if len(corners) > 2:
                grids.append(corners)
        if grids:
            rings[zone] = grids
    return rings


def write_zones():
    """Each zone's code, how many rings it has, and each ring's corners: the first where it is, the others as steps
    from the one before. A fire weather zone that is the same ground as the forecast zone of its code has no rings."""
    with ThreadPoolExecutor() as pool:
        files = list(pool.map(lambda z: zone_rings(*z), ZONES.items()))
    zones = {code: rings for file in files for code, rings in file.items()}
    same = lambda a, b: len(a) == len(b) and all(np.array_equal(p, q) for p, q in zip(a, b))
    out, shared = [struct.pack("<I", len(zones))], 0
    for code, rings in sorted(zones.items()):
        if code.startswith("fire/") and same(rings, zones.get(code.removeprefix("fire/"), [])):
            rings, shared = [], shared + 1
        numbers = [len(rings)]
        for ring in rings:
            numbers += [len(ring), *ring[0], *np.diff(ring, axis=0).ravel()]
        out.append(struct.pack("<B", len(code)) + code.encode() + varints(map(int, numbers)))
    raw = b"".join(out)
    (OUT / "zones.bin").write_bytes(zlib.compress(raw, 9))
    print("zones", len(zones), "of them shared", shared, "corners", sum(len(r) for z in zones.values() for r in z), "bytes", (OUT / "zones.bin").stat().st_size, "from", len(raw))


def state_and_county_lines(counties, simple):
    """The states, the borders between them, and those between counties that aren't also a state's."""
    by_state = defaultdict(list)
    for (record, _), geometry in zip(counties, simple):
        by_state[record["STUSPS"]].append(geometry)
    states = [shapely.coverage_union_all(g) for g in by_state.values()]
    state_lines = shared_edges(states)
    state_set = {tuple(e) for e in state_lines}
    county_lines = np.array([e for e in shared_edges(simple) if tuple(e) not in state_set])
    return states, state_lines, county_lines


def land_and_border(states):
    """All the land, without its larger lakes, and where the states meet Canada and Mexico."""
    us = unary_union(states)
    countries = list(area(load("ne_10m_admin_0_countries_lakes.zip")))
    ne_us = unary_union([g for r, g in countries if r["ADM0_A3"] == "USA"])
    abroad = unary_union([g for r, g in countries if r["ADM0_A3"] not in ("USA", "PRI", "VIR")])
    border = ne_us.boundary.intersection(abroad.buffer(20 * METRE))
    seam = border.buffer(5000 * METRE)
    lakes = unary_union([g for r, g in area(load("ne_10m_lakes.zip", lambda r: r["scalerank"] <= 4))
                         if r["name"] not in GREAT_LAKES])
    land = unary_union([us, abroad.simplify(200 * METRE), seam]).difference(lakes)
    land = unary_union([p for p in polygons(land) if p.area > (900 * METRE) ** 2]).simplify(60 * METRE)
    return land, us.boundary.intersection(seam)


def triangles(land):
    """The corners of the land, from ORIGIN, and which three make each triangle that fills it."""
    vertices, indices = [], []
    for polygon in polygons(land):
        rings = [np.asarray(r.coords)[:-1] for r in [polygon.exterior, *polygon.interiors]]
        points = np.vstack(rings)
        tris = mapbox_earcut.triangulate_float64(points, np.cumsum([len(r) for r in rings]).astype(np.uint32))
        indices.append(tris + sum(map(len, vertices)))
        vertices.append(points)
    return np.vstack(vertices) - ORIGIN, np.concatenate(indices).astype("<u4")


def interstates():
    roads = []
    for _, geometry in load("tl_2023_us_primaryroads.zip", lambda r: r["RTTYP"] == "I"):
        line = shapely.transform(shape(geometry), merc).simplify(90 * METRE)
        roads.append(line)
    return linemerge([part for r in roads for part in lines(r)])


def in_cells(layers):
    """The segments of every layer, sorted into cells, and a table of where each cell's are and what they span."""
    chunks, table, start = [], [], 0
    for layer, segs in enumerate(layers):
        cells = defaultdict(list)
        for s in segs - np.tile(ORIGIN, 2):
            cells[int(s[0] // CELL), int(s[1] // CELL)].append(s)
        for members in cells.values():
            m = np.array(members)
            lo, hi = np.minimum(m[:, :2], m[:, 2:]).min(0), np.maximum(m[:, :2], m[:, 2:]).max(0)
            table.append(struct.pack("<4f3I", *lo, *hi, layer, start, len(m)))
            chunks.append(m.astype("<f4"))
            start += len(m)
    return table, chunks, start


def write_basemap(counties, simple):
    states, state_lines, county_lines = state_and_county_lines(counties, simple)
    land, border = land_and_border(states)
    vertices, indices = triangles(land)
    coast = segments([shapely.LineString(r.coords) for p in polygons(land) for r in [p.exterior, *p.interiors]])
    layers = [coast, county_lines, np.vstack([state_lines, segments(lines(border))]), segments(lines(interstates()))]
    table, chunks, total = in_cells(layers)
    with open(OUT / "basemap.bin", "wb") as f:
        f.write(struct.pack("<4I", len(vertices), len(indices), len(table), total))
        f.write(vertices.astype("<f4").tobytes() + indices.tobytes() + b"".join(table) + np.vstack(chunks).tobytes())
    print("land", len(vertices), len(indices) // 3, "segments", [len(x) for x in layers], "cells", len(table))


def metro_areas():
    metros = []
    for r, _ in load("ne_10m_populated_places.zip", lambda r: r["ADM0_A3"] in ("USA", "PRI", "CAN", "MEX", "CUB", "BHS")):
        lon, lat = r["LONGITUDE"], r["LATITUDE"]
        if WEST < lon < EAST and SOUTH < lat < NORTH:
            metros.append((r["NAME"], lat, lon, int(r["POP_MAX"])))
    return metros


def town_name(full):
    """A town as people call it: "Nashville", from "Nashville-Davidson metropolitan government (balance)"."""
    name = full.removesuffix(" (balance)")
    for suffix in (" city", " town", " village", " borough", " municipality", " metropolitan government", " metro government",
                   " consolidated government", " unified government", " urban county"):
        name = name.removesuffix(suffix)
    if "(balance)" in full or "government" in full or "urban county" in full:
        name = name.split("-")[0].split("/")[0]
    return name


def census_towns():
    """How many people live in every incorporated US town of some size, by its name and where it is."""
    populations = {r["STATE"] + r["PLACE"]: int(r["POPESTIMATE2023"])
                   for r in csv.DictReader(open(fetch("sub-est2023.csv"), encoding="latin-1")) if r["SUMLEV"] == "162"}
    with zipfile.ZipFile(fetch("2023_Gaz_place_national.zip")) as z:
        gazetteer = z.read(z.namelist()[0]).decode("utf-8-sig")
    places = {}
    for r in csv.DictReader(io.StringIO(gazetteer), delimiter="\t"):
        r = {k.strip(): v.strip() for k, v in r.items() if k}
        population = populations.get(r["GEOID"], 0)
        if population < 1500:
            continue
        lat, lon = float(r["INTPTLAT"]), float(r["INTPTLONG"])
        if WEST < lon < EAST:
            places[town_name(r["NAME"]), round(lat, 4), round(lon, 4)] = population
    return places


def write_places():
    """Natural Earth ranks cities by metro population; Census adds every incorporated US town."""
    metros, places = metro_areas(), census_towns()
    for name, lat, lon, population in metros:
        twin = next((k for k in places if k[0] == name and abs(k[1] - lat) < 0.4 and abs(k[2] - lon) < 0.4), None)
        key = twin or (name, round(lat, 4), round(lon, 4))
        places[key] = max(places.get(key, 0), population)
    ranked = sorted(places.items(), key=lambda p: -p[1])
    (OUT / "places.tsv").write_text("".join(f"{n}\t{a}\t{o}\t{p}\n" for (n, a, o), p in ranked))
    print("places", len(places))


def write_sites():
    request = urllib.request.Request("https://api.weather.gov/radar/stations", headers={"User-Agent": "doppler-basemap"})
    sites, airports = [], []
    for f in json.load(urllib.request.urlopen(request))["features"]:
        p, (lon, lat) = f["properties"], f["geometry"]["coordinates"]
        row = (p["id"], AIRPORT_NAMES.get(p["id"], re.sub(r",(?=\S)", ", ", p["name"])), round(lat, 5), round(lon, 5), round(p["elevation"]["value"] or 0))
        if p["stationType"] == "WSR-88D" and -180 < lon < -60:
            sites.append(row)
        elif p["stationType"] == "TDWR":
            airports.append((*row, "airport"))
    # The airports' radars go last, which the map counts on to draw them apart.
    (OUT / "sites.tsv").write_text("".join("\t".join(map(str, s)) + "\n" for s in sorted(sites) + sorted(airports)))
    print("sites", len(sites))


def main(only):
    if only == ["zones"]:
        return write_zones()
    counties = with_old_connecticut(list(area(load("cb_2023_us_county_500k.zip"))))
    simple = shapely.coverage_simplify([g for _, g in counties], 160 * METRE)
    if only == ["names"]:
        return write_names(counties, simple)
    write_basemap(counties, simple)
    write_places()
    write_sites()
    write_names(counties, simple)
    write_zones()


if __name__ == "__main__":
    main(sys.argv[2:])
