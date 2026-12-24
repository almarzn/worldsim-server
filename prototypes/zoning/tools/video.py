"""Draw the comparison video from recordings and results.

usage: video.py MAP_DIR RECORDINGS_DIR RESULTS.json OUT.mp4 [--still PREFIX SECOND...]

RECORDINGS_DIR holds one recording per mood: Calm, Wild.
"""
import json
import math
import subprocess
import sys
from concurrent.futures import ProcessPoolExecutor
from functools import lru_cache
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFont

W, H, FPS = 1920, 1080, 30
WEST, SOUTH, EAST, NORTH = -14_000, -14_000, 18_000, 10_000
PLAYERS = 10_000
LAYOUTS = ["Grid", "Quadtree", "Cells", "Voronoi", "Kd"]
TITLES = {
    "Grid": "Grille fixe", "Quadtree": "Quadtree", "Cells": "Cellules de 100 m",
    "Voronoi": "Voronoï pondéré", "Kd": "Arbre k-d",
}
ROLES = [("immobile", (150, 158, 170)), ("à pied", (236, 240, 245)), ("en voiture", (255, 200, 70)),
         ("à moto", (255, 140, 80)), ("en avion", (90, 210, 255)), ("en fuite", (255, 70, 70)),
         ("poursuivant", (90, 140, 255)), ("gang A", (240, 100, 230)), ("gang B", (100, 230, 120))]
COLORS = np.array([c for _, c in ROLES], np.uint8)
FLY, SHOT, CHASE, ALONE = 4, 2, 1, 2**32 - 1
ZONES = np.array([
    (196, 84, 92), (74, 128, 196), (108, 168, 82), (160, 104, 190), (208, 140, 62), (64, 160, 160), (190, 92, 148),
    (128, 138, 70), (92, 104, 200), (76, 158, 116), (200, 112, 74), (120, 90, 160), (62, 138, 170), (176, 156, 64),
    (150, 80, 110), (96, 150, 140)], np.float32)
INK, SOFT, DARK, PANEL = (240, 243, 248), (160, 170, 185), (13, 17, 24), (24, 30, 41)
GOOD, GHOST, SPLIT = (110, 220, 140), (255, 240, 60), (255, 60, 60)
FONTS = "/usr/share/fonts/opentype/inter/Inter-{}.otf"

map_dir, record_dir = Path(sys.argv[1]), Path(sys.argv[2])
results = json.loads(Path(sys.argv[3]).read_text())


@lru_cache(None)
def font(size, weight="Regular"):
    return ImageFont.truetype(FONTS.format(weight), size)


def text(draw, at, words, size, color=INK, weight="Regular", anchor="la"):
    draw.text(at, words, color, font(size, weight), anchor=anchor)


def number(value, digits=0):
    return f"{value:,.{digits}f}".replace(",", " ").replace(".", ",")


class Recording:
    def __init__(self, name):
        d = record_dir / name
        self.places = np.memmap(d / "places.bin", "<i2").reshape(-1, PLAYERS, 3)
        self.states = np.memmap(d / "states.bin", "u1").reshape(-1, 10, PLAYERS)
        self.maps = np.memmap(d / "maps.bin", "u1").reshape(-1, 8 + 960 * 1280)
        self.heads = np.array(self.maps[:, :8]).view("<u4")
        self.series = np.loadtxt(d / "series.tsv").reshape(-1, 10, 5)
        self.roles = np.fromfile(d / "roles.bin", "u1")
        self.links = np.fromfile(d / "links.bin", "<u4").reshape(-1, 4)
        self.groups = np.memmap(d / "groups.bin", "<u4").reshape(-1, PLAYERS)
        self.grounds = np.loadtxt(d / "grounds.tsv", ndmin=2)
        self.first = int(self.series[0, 0, 0])
        self.last = len(self.places) - 1

    def at(self, second):
        return min(max((second * 2) - self.first, 0), self.last - 1)

    def version(self, layout, second):
        frame = self.at(second) + self.first
        return np.where((self.heads[:, 1] == layout) & (self.heads[:, 0] <= frame))[0][-1]

    def linked(self, second):
        """Pairs who interact during this second."""
        frame = int(second) * 2
        return self.links[slice(*np.searchsorted(self.links[:, 0], (frame, frame + 1)))][:, 1:]

    def split(self, layout, second, pairs):
        owners = self.states[int(self.at(int(second))), layout] & 15
        return owners[pairs[:, 0]] != owners[pairs[:, 1]]

    def positions(self, second):
        t = self.at(second)
        i, part = int(t), t - int(t)
        a, b = self.places[i, :, :2].astype(np.float32), self.places[i + 1, :, :2].astype(np.float32)
        return a + (b - a) * part


@lru_cache(None)
def recording(name):
    return Recording(name)


@lru_cache(None)
def edges():
    raw = np.fromfile(map_dir / "graph.bin", "<u4")
    n, m = raw[:2]
    return raw[2:2 + 2 * n].view("<f4").reshape(-1, 2), raw[2 + 2 * n:].reshape(m, 5)


class View:
    """A window on the map: center in meters, width in meters, size in pixels."""

    def __init__(self, center, width, size):
        self.size, self.scale = size, size[0] / width
        self.left, self.top = center[0] - width / 2, center[1] + size[1] / self.scale / 2

    def pixels(self, points):
        return np.stack([(points[..., 0] - self.left) * self.scale, (self.top - points[..., 1]) * self.scale], -1)

    def key(self):
        return self.left, self.top, self.scale, self.size


def whole(size):
    return View(((WEST + EAST) / 2, (SOUTH + NORTH) / 2), max(EAST - WEST, (NORTH - SOUTH) * size[0] / size[1]), size)


@lru_cache(4)
def ground(left, top, scale, size):
    """Water and roads, drawn twice as large then reduced."""
    big = Image.new("RGB", (size[0] * 2, size[1] * 2), (20, 25, 34))
    draw = ImageDraw.Draw(big)
    place = lambda p: [((x - left) * scale * 2, (top - y) * scale * 2) for x, y in p]
    for ring in json.loads((map_dir / "water.json").read_text()):
        if len(ring) > 2:
            draw.polygon(place(ring), (24, 44, 66))
    nodes, segments = edges()
    shades = [(150, 150, 160), (110, 114, 126), (92, 98, 112), (78, 84, 98), (66, 72, 86), (48, 54, 66), (38, 43, 54)]
    detail = 6 if scale > 0.12 else 5
    for kind in range(detail, -1, -1):
        part = segments[segments[:, 2] == kind]
        a, b = nodes[part[:, 0]], nodes[part[:, 1]]
        ends = np.concatenate([a, b], 1)
        ends[:, 0::2] = (ends[:, 0::2] - left) * scale * 2
        ends[:, 1::2] = (top - ends[:, 1::2]) * scale * 2
        inside = (ends[:, 0::2].max(1) > 0) & (ends[:, 0::2].min(1) < big.width)
        inside &= (ends[:, 1::2].max(1) > 0) & (ends[:, 1::2].min(1) < big.height)
        width = max(1, round([14, 11, 9, 8, 7, 5, 2][kind] * scale * 2))
        for line in ends[inside].tolist():
            draw.line(line, shades[kind], width)
    return np.asarray(big.resize(size, Image.LANCZOS)).astype(np.float32)


@lru_cache(24)
def backdrop(name, layout, version, second, left, top, scale, size, tint):
    """The streets, tinted by zone, with white borders. `second` is None when fights are too small to see."""
    base = ground(left, top, scale, size)
    if tint == 0:
        return base.astype(np.uint8)
    raster = np.array(recording(name).maps[version, 8:]).reshape(960, 1280)
    across, up = left + (np.arange(size[0]) + 0.5) / scale, top - (np.arange(size[1]) + 0.5) / scale
    xs, ys = np.clip((across - WEST) / 25, 0, 1279).astype(int), np.clip((up - SOUTH) / 25, 0, 959).astype(int)
    labels = raster[np.ix_(ys, xs)]
    if second is not None:
        kept = recording(name).grounds
        for _, _, x, y, server in kept[(kept[:, 0] == second * 2) & (kept[:, 1] == layout)][::-1]:
            labels[np.hypot(across[None] - x, up[:, None] - y) < 100] = server
    out = base * (1 - tint) + ZONES[labels] * tint
    border = np.zeros(labels.shape, bool)
    reach = 3 if scale > 0.5 else 1
    border[:, reach:] |= labels[:, reach:] != labels[:, :-reach]
    border[reach:, :] |= labels[reach:, :] != labels[:-reach, :]
    out[border] = out[border] * 0.25 + 255 * 0.75
    return out.astype(np.uint8)


def dots(image, points, colors, radius):
    h, w = image.shape[:2]
    p = points.astype(int)
    for dy in range(-radius, radius + 1):
        for dx in range(-radius, radius + 1):
            if radius > 1 and math.hypot(dx, dy) > radius + 0.3:
                continue
            x, y = p[:, 0] + dx, p[:, 1] + dy
            keep = (x >= 0) & (x < w) & (y >= 0) & (y < h)
            image[y[keep], x[keep]] = colors[keep]


def scene(name, layout, second, view, tint=0.42, radius=1, by_server=False):
    r = recording(name)
    near = int(second) if view.scale > 0.5 and layout > 4 else None
    image = backdrop(name, layout, r.version(layout, second), near, *view.key(), tint).copy()
    points = view.pixels(r.positions(second))
    if by_server:
        light = (ZONES * 0.55 + 255 * 0.45).astype(np.uint8)
        dots(image, points, np.zeros((PLAYERS, 3), np.uint8), radius + 2)
        dots(image, points, light[r.states[int(r.at(second)), layout] & 15], radius)
        return image
    order = np.argsort(r.roles, kind="stable")
    dots(image, points[order], COLORS[r.roles][order], radius)
    planes = r.roles == FLY
    dots(image, points[planes], np.broadcast_to(COLORS[FLY], (planes.sum(), 3)), radius + 1)
    return image


def draw_links(draw, name, layout, second, view, offset=(0, 0), width=2):
    """A line per shot or chase in view: white inside one server, red between two. Returns the number of red ones."""
    r = recording(name)
    pairs = r.linked(second)
    pairs = pairs[pairs[:, 2] > 0]
    points = view.pixels(r.positions(second))
    split, red = r.split(layout, second, pairs), 0
    for (a, b, _), cut in zip(pairs, split):
        if (points[[a, b]] > 0).all() and (points[[a, b]] < view.size).all():
            line = [(x + offset[0], y + offset[1]) for x, y in points[[a, b]]]
            red += int(cut)
            draw.line(line, SPLIT if cut else (235, 238, 245), width * 2 if cut else width)
    return red


def live(name, index, second):
    """Ghosts per 100 players, handovers per second over 10 s, busiest server."""
    r = recording(name)
    t = int(r.at(second))
    back = max(t - 20, 0)
    crossed = r.series[t, index, 3] - r.series[back, index, 3]
    return r.series[t, index, 2], crossed / max((t - back) / 2, 1), r.series[t, index, 4]


def clock(second):
    return f"{int(second) // 60:02d}:{int(second) % 60:02d}"


def caption(draw, title, line=""):
    text(draw, (48, 34), title, 44, weight="Bold")
    text(draw, (48, 92), line, 26, SOFT)


def footer(draw):
    text(draw, (W - 24, H - 14), "© contributeurs OpenStreetMap, ODbL", 16, SOFT, anchor="rs")


def legend(draw, x, y):
    for name, color in ROLES:
        draw.ellipse((x, y + 4, x + 14, y + 18), color)
        text(draw, (x + 22, y), name, 20, SOFT)
        x += 44 + font(20).getlength(name)


def overlay(array, box, alpha=225):
    x0, y0, x1, y1 = box
    a = alpha / 255
    array[y0:y1, x0:x1] = (array[y0:y1, x0:x1] * (1 - a) + np.array(DARK) * a).astype(np.uint8)


def intro(t, length):
    view = View((2_000, -1_500), 32_000 - 1_500 * t / length, (W, H))
    array = scene("Calm", 0, 120 + t * 12, view, tint=0, radius=1)
    overlay(array, (0, 0, W, 190), 215)
    image = Image.fromarray(array)
    draw = ImageDraw.Draw(image)
    caption(draw, "10 000 joueurs dans Montpellier",
            "Des quartiers vides, des quartiers vivants. Vraies rues, vraie A9. Un point = un joueur. Vidéo en accéléré.")
    legend(draw, 48, 142)
    footer(draw)
    return image


@lru_cache(None)
def life_center():
    """The busiest square kilometer, counting fights and chases twice."""
    r = recording("Wild")
    at = r.positions(300)[r.roles != FLY]
    cells = np.stack([(at[:, 0] - WEST) // 400, (at[:, 1] - SOUTH) // 400], 1).astype(int)
    found, counts = np.unique(cells, axis=0, return_counts=True)
    x, y = found[counts.argmax()]
    return WEST + (x + 0.5) * 400, SOUTH + (y + 0.5) * 400


def life(t, length):
    view, second = View(life_center(), 1_500, (W, H)), 300 + t * 3
    image = Image.fromarray(scene("Wild", 0, second, view, tint=0, radius=5))
    draw_links(ImageDraw.Draw(image), "Wild", 0, second, view)
    array = np.array(image)
    overlay(array, (0, 0, W, 190), 215)
    image = Image.fromarray(array)
    draw = ImageDraw.Draw(image)
    caption(draw, "Surtout de petits groupes",
            "Des gens seuls ou à 2, parfois 4, 8 ou 12. Des poursuites. Des duels, et quelques vraies batailles. Une ligne = un tir ou une poursuite.")
    legend(draw, 48, 142)
    footer(draw)
    return image


@lru_cache(None)
def worst(link):
    """Where the plain rule cuts the most interactions of one kind, in the winner's layout: players, first second."""
    r, layout = recording("Wild"), LAYOUTS.index(results["order"][0])
    pairs = r.links[r.links[:, 3] == link]
    owners = r.states[:, layout] & 15
    t = pairs[:, 0] - r.first
    pairs = pairs[owners[t, pairs[:, 1]] != owners[t, pairs[:, 2]]]
    group = r.groups[(pairs[:, 0] - r.first - r.first % 2) // 2, pairs[:, 1]]
    window = pairs[:, 0] // 2 // 45
    found, counts = np.unique(np.stack([group, window], 1), axis=0, return_counts=True)
    best = None
    for i in np.argsort(-counts, kind="stable")[:60]:
        start = found[i, 1] * 45
        members = np.where(r.groups[start + 20 - (r.first + 1) // 2] == found[i, 0])[0]
        # A border between the two sides tells more than one that runs beside them.
        at, raster = r.positions(start + 20)[members], r.maps[r.version(layout, start + 20), 8:].reshape(960, 1280)
        zones = raster[((at[:, 1] - SOUTH) // 25).astype(int), ((at[:, 0] - WEST) // 25).astype(int)]
        evenly = min(np.mean(zones == zones[0]), np.mean(zones != zones[0])) if link == SHOT else 1
        if best is None or evenly * counts[i] > best[0]:
            best = evenly * counts[i], members, start
    return best[1:]


def versus(link, title, line, wide, speed):
    def draw_it(t, length):
        winner = LAYOUTS.index(results["order"][0])
        members, start = worst(link)
        r, second, size = recording("Wild"), start + t * speed, (948, 830)
        middle = r.positions(second)[members].mean(0) if link == CHASE else r.positions(start + 20)[members].mean(0)
        view = View(np.round(middle), wide, size)
        array = np.full((H, W, 3), DARK, np.uint8)
        sides = [(8, winner, "Chacun change de serveur seul"), (964, winner + 5, "Le groupe change de serveur ensemble")]
        for x, layout, _ in sides:
            array[200:1030, x:x + 948] = scene("Wild", layout, second, view, tint=0.5, radius=6, by_server=True)
        image = Image.fromarray(array)
        draw = ImageDraw.Draw(image)
        caption(draw, title, line)
        for x, layout, name in sides:
            bad = draw_links(draw, "Wild", layout, second, view, (x, 200))
            text(draw, (x + 10, 150), name, 30, weight="SemiBold")
            words = f"{bad} lien{'s' * (bad > 1)} coupé{'s' * (bad > 1)}" if bad else "rien n'est coupé"
            text(draw, (x + 938, 150), words, 30, SPLIT if bad else GOOD, "Bold", "ra")
        footer(draw)
        return image
    return draw_it


def mosaic(name, title, line, start, end):
    def draw_it(t, length):
        second = start + (end - start) * t / length
        array = np.full((H, W, 3), DARK, np.uint8)
        size, spots, r = (632, 440), [], recording(name)
        for i in range(len(LAYOUTS)):
            x, y = 6 + (i % 3) * 638, 134 + (i // 3) * 474
            array[y:y + 440, x:x + 632] = scene(name, i + 5, second, whole(size), tint=0.42, radius=1)
            overlay(array, (x, y, x + 632, y + 74), 205)
            spots.append((i, x, y))
        image = Image.fromarray(array)
        draw = ImageDraw.Draw(image)
        text(draw, (24, 20), title, 40, weight="Bold")
        text(draw, (24, 76), line, 24, SOFT)
        text(draw, (W - 24, 30), f"temps simulé {clock(second)}", 24, SOFT, anchor="ra")
        now = {l: live(name, i + 5, second) for i, l in enumerate(LAYOUTS)}
        for i, x, y in spots:
            ghosts, handovers, peak = now[LAYOUTS[i]]
            text(draw, (x + 14, y + 8), TITLES[LAYOUTS[i]], 24, weight="Bold")
            text(draw, (x + 14, y + 42), f"{number(ghosts)} ghosts    {number(handovers)} passations/s    chargé × {number(peak, 1)}", 20,
                 (255, 150, 130) if peak > 3 else INK)
            pairs = r.linked(second)
            bad = int(r.split(i + 5, second, pairs).sum())
            text(draw, (x + 618, y + 8), f"{bad} coupée{'s' * (bad > 1)} sur {number(len(pairs))}", 20, SPLIT if bad else GOOD, "Bold", "ra")
        board(draw, 1290, 618, now)
        footer(draw)
        return image
    return draw_it


def board(draw, x, y, now):
    text(draw, (x, y), "En direct", 26, weight="Bold")
    tops = [max(v[i] for v in now.values()) or 1 for i in range(3)]
    for column, head in enumerate(("ghosts", "passations/s", "serveur chargé")):
        text(draw, (x + 200 + column * 140, y + 44), head, 18, SOFT)
    for row, layout in enumerate(LAYOUTS):
        top = y + 80 + row * 58
        text(draw, (x, top + 4), TITLES[layout], 20)
        for column in range(3):
            left, value = x + 200 + column * 140, now[layout][column]
            best = value == min(v[column] for v in now.values())
            color = GOOD if best else (110, 124, 150)
            draw.rounded_rectangle((left, top + 28, left + max(4, 118 * value / tops[column]), top + 36), 4, color)
            text(draw, (left, top + 2), number(value, 1 if column == 2 else 0), 20, color if best else INK)


def ranking(t, length):
    image = Image.new("RGB", (W, H), DARK)
    draw = ImageDraw.Draw(image)
    caption(draw, "Les cinq systèmes, avec la règle de groupe",
            f"Moyenne de {results['runs']} parties par système : monde calme et monde agité, 5 tirages au sort chacun.")
    grow = 1 - (1 - min(1, t / 1.2)) ** 3
    heads = [("ghosts", "Ghosts pour 100 joueurs", 1, "layouts"), ("handovers", "Passations par joueur et par heure", 1, "layouts"),
             ("peak", "Serveur le plus chargé (1 = idéal)", 2, "layouts"),
             ("shots", "Tirs coupés SANS la règle de groupe, en % (0 avec)", 1, "alone")]
    for i, (key, label, digits, source) in enumerate(heads):
        x, y = 48 + (i % 2) * 930, 160 + (i // 2) * 400
        draw.rounded_rectangle((x, y, x + 895, y + 380), 14, PANEL)
        text(draw, (x + 28, y + 22), label, 26, weight="SemiBold")
        top = max(r[key] for r in results[source].values())
        for row, layout in enumerate(results["order"]):
            value, line = results[source][layout][key], y + 80 + row * 56
            winner = row == 0
            text(draw, (x + 28, line + 4), TITLES[layout], 23, INK if winner else SOFT, "Bold" if winner else "Regular")
            draw.rounded_rectangle((x + 270, line + 4, x + 270 + max(6, 490 * value / top * grow), line + 34), 5,
                                   GOOD if winner else (92, 108, 138))
            text(draw, (x + 282 + 490 * value / top * grow, line + 5), number(value * grow, digits), 23,
                 weight="Bold" if winner else "Regular")
    text(draw, (48, 985), "La grille est éliminée : un seul serveur y porte environ 40 % de la charge.", 24, SOFT)
    footer(draw)
    return image


def facts():
    cells, voronoi = results["layouts"]["Cells"], results["layouts"]["Voronoi"]
    alone = results["alone"]["Cells"]
    gap = lambda key: f"{100 * (cells[key] / voronoi[key] - 1):+.0f} %".replace("-", "− ").replace("+", "+ ")
    return [
        ("0", "tir, poursuite ou groupe coupé entre deux serveurs",
         f"sans la règle de groupe : {number(alone['shots'], 1)} % des tirs et {number(alone['chases'], 1)} % des poursuites"),
        (gap("ghosts"), "de ghosts et de mises à jour", "cellules par rapport à Voronoï, le deuxième"),
        (gap("handovers"), "de passations", "cellules par rapport à Voronoï"),
        (gap("peak"), "de charge sur le pire serveur", "cellules par rapport à Voronoï"),
    ]


def verdict(t, length):
    second = 300 + t * 12
    array = scene("Calm", LAYOUTS.index(results["order"][0]) + 5, second, View((2_000, -1_500), 32_000, (W, H)), tint=0.4)
    overlay(array, (0, 0, W, H), 185)
    image = Image.fromarray(array)
    draw = ImageDraw.Draw(image)
    text(draw, (120, 130), "Le meilleur choix", 34, GOOD, "SemiBold")
    text(draw, (120, 178), "Cellules de 100 m, et les groupes restent ensemble", 58, weight="Bold")
    for i, (big, what, than) in enumerate(facts()):
        y = 330 + i * 150
        text(draw, (120, y), big, 56, GOOD, "Bold")
        text(draw, (420, y + 6), what, 30)
        text(draw, (420, y + 48), than, 24, SOFT)
    footer(draw)
    return image


SCENES = [
    (10, intro), (16, life),
    (18, versus(SHOT, "Une bagarre sur une frontière", "Couleur du point = son serveur. Ligne rouge = tir entre deux serveurs. À droite, la bagarre garde son terrain.", 420, 2.5)),
    (16, versus(CHASE, "Une poursuite qui passe la frontière", "Même poursuite des deux côtés. À droite, tout le monde bascule au même instant.", 900, 2.0)),
    (20, mosaic("Calm", "Monde calme, les cinq systèmes en même temps", "Mêmes joueurs, mêmes trajets. En vert, les interactions coupées : zéro.", 120, 1000)),
    (20, mosaic("Wild", "Monde agité : environ 80 bagarres et 100 poursuites à la fois", "Même règle de groupe partout. Seul le découpage change.", 120, 1000)),
    (13, ranking), (13, verdict),
]
TOTAL = sum(length for length, _ in SCENES)


def frame(index):
    t = index / FPS
    for length, draw_it in SCENES:
        if t < length:
            image = draw_it(t, length)
            fade = min(1, t / 0.35, (length - t) / 0.35)
            if fade < 1:
                image = Image.blend(Image.new("RGB", (W, H), DARK), image, max(fade, 0))
            return image.tobytes()
        t -= length


def segment(part):
    start, end, path = part
    encoder = subprocess.Popen(
        ["ffmpeg", "-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", f"{W}x{H}", "-r", str(FPS),
         "-i", "-", "-c:v", "libx264", "-preset", "medium", "-crf", "21", "-pix_fmt", "yuv420p", "-threads", "1", path],
        stdin=subprocess.PIPE)
    for index in range(start, end):
        encoder.stdin.write(frame(index))
    encoder.stdin.close()
    if encoder.wait():
        raise RuntimeError(f"ffmpeg failed on {path}")
    return path


def main():
    out = Path(sys.argv[4])
    if "--still" in sys.argv:
        at = sys.argv.index("--still")
        for second in sys.argv[at + 2:]:
            image = Image.frombytes("RGB", (W, H), frame(int(float(second) * FPS)))
            image.save(f"{sys.argv[at + 1]}-{second}.png")
        return
    frames, chunk = TOTAL * FPS, 5 * FPS
    parts = [(a, min(a + chunk, frames), str(out.with_suffix(f".{a:05d}.mp4"))) for a in range(0, frames, chunk)]
    with ProcessPoolExecutor(4) as pool:
        paths = list(pool.map(segment, parts))
    listing = out.with_suffix(".txt")
    listing.write_text("".join(f"file '{p}'\n" for p in paths))
    subprocess.run(["ffmpeg", "-y", "-loglevel", "error", "-f", "concat", "-safe", "0", "-i", str(listing), "-c", "copy",
                    "-movflags", "+faststart", str(out)], check=True)
    for path in [*paths, str(listing)]:
        Path(path).unlink()


main()
