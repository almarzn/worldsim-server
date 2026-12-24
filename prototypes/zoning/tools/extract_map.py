"""Turn an OpenStreetMap extract into the road graph the simulator reads.

usage: extract_map.py montpellier.osm.pbf out_dir
"""
import json
import math
import sys
from pathlib import Path

import numpy as np
import osmium

LAT0, LON0 = 43.6085, 3.8797
WEST, SOUTH, EAST, NORTH = -14_000, -14_000, 18_000, 10_000
MX = 111_320 * math.cos(math.radians(LAT0))
MY = 110_574
CLASSES = {
    "motorway": 0, "motorway_link": 0, "trunk": 1, "trunk_link": 1,
    "primary": 2, "primary_link": 2, "secondary": 3, "secondary_link": 3,
    "tertiary": 4, "tertiary_link": 4, "unclassified": 5, "residential": 5,
    "living_street": 5, "pedestrian": 6, "footway": 6, "path": 6, "track": 6,
}
SPEEDS = [130, 110, 50, 50, 50, 30, 0]


def project(lon, lat):
    return (lon - LON0) * MX, (lat - LAT0) * MY


class Reader(osmium.SimpleHandler):
    def __init__(self):
        super().__init__()
        self.ids, self.xy, self.edges = {}, [], []
        self.water, self.buildings, self.coast = [], [], []
        self.comedie = self.airport = None

    def vertex(self, node):
        if node.ref not in self.ids:
            self.ids[node.ref] = len(self.xy)
            self.xy.append(project(node.lon, node.lat))
        return self.ids[node.ref]

    def way(self, way):
        tags = way.tags
        nodes = [n for n in way.nodes if n.location.valid()]
        if len(nodes) < 2:
            return
        kind = CLASSES.get(tags.get("highway"))
        if kind is not None and tags.get("area") != "yes":
            speed = tags.get("maxspeed", "")
            speed = int(speed) if speed.isdigit() else SPEEDS[kind]
            oneway = tags.get("oneway") == "yes" or tags.get("highway") == "motorway"
            oneway = oneway or tags.get("junction") == "roundabout"
            line = [self.vertex(n) for n in nodes]
            for a, b in zip(line, line[1:]):
                if a != b:
                    self.edges.append((a, b, kind, speed, int(oneway)))
        if tags.get("natural") == "coastline":
            self.coast += [project(n.lon, n.lat) for n in nodes]
        center = np.mean([project(n.lon, n.lat) for n in nodes], axis=0)
        if "building" in tags:
            self.buildings.append(center)
        if tags.get("aeroway") == "runway":
            ends = project(nodes[0].lon, nodes[0].lat), project(nodes[-1].lon, nodes[-1].lat)
            if self.airport is None or math.dist(*ends) > math.dist(*self.airport):
                self.airport = ends
        if tags.get("name") == "Place de la Comédie":
            self.comedie = tuple(center)

    def area(self, area):
        if area.tags.get("natural") in ("water", "bay") or area.tags.get("landuse") == "salt_pond":
            for ring in area.outer_rings():
                self.water.append([project(n.lon, n.lat) for n in ring if n.location.valid()])


def biggest_component(count, edges):
    parent = np.arange(count)

    def find(a):
        while parent[a] != a:
            parent[a] = parent[parent[a]]
            a = parent[a]
        return a

    for a, b in edges[:, :2]:
        parent[find(a)] = find(b)
    roots = np.array([find(a) for a in range(count)])
    return roots == np.bincount(roots).argmax()


def main():
    source, out = sys.argv[1], Path(sys.argv[2])
    out.mkdir(parents=True, exist_ok=True)
    reader = Reader()
    reader.apply_file(source, locations=True)
    xy, edges = np.array(reader.xy), np.array(reader.edges)
    inside = (xy[:, 0] > WEST) & (xy[:, 0] < EAST) & (xy[:, 1] > SOUTH) & (xy[:, 1] < NORTH)
    edges = edges[inside[edges[:, 0]] & inside[edges[:, 1]]]
    keep = biggest_component(len(xy), edges)
    index = np.cumsum(keep) - 1
    edges = edges[keep[edges[:, 0]] & keep[edges[:, 1]]]
    edges[:, :2] = index[edges[:, :2]]
    xy = xy[keep]
    with open(out / "graph.bin", "wb") as f:
        f.write(np.array([len(xy), len(edges)], "<u4").tobytes())
        f.write(xy.astype("<f4").tobytes())
        f.write(edges.astype("<u4").tobytes())
    homes = np.array(reader.buildings, "<f4")
    homes = homes[(homes[:, 0] > WEST) & (homes[:, 0] < EAST) & (homes[:, 1] > SOUTH) & (homes[:, 1] < NORTH)]
    homes.tofile(out / "buildings.bin")
    np.array([reader.comedie, *reader.airport], "<f4").tofile(out / "places.bin")
    sea = [*sorted(reader.coast), (EAST * 2, SOUTH * 3), (WEST * 2, SOUTH * 3)]
    reader.water.append(sea)
    (out / "water.json").write_text(json.dumps([[[round(x), round(y)] for x, y in r] for r in reader.water]))
    print(f"{len(xy)} nodes, {len(edges)} segments, {len(homes)} buildings, {len(reader.water)} water areas")
    print("bounds", xy.min(0).round(), xy.max(0).round(), "percentiles", np.percentile(xy, [1, 99], axis=0).round())
    for kind in range(7):
        s = edges[edges[:, 2] == kind]
        print("class", kind, "km", round(np.hypot(*(xy[s[:, 0]] - xy[s[:, 1]]).T).sum() / 1000))
    print("comedie", reader.comedie, "runway", reader.airport)


main()
