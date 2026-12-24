"""Draw the comparison video from recordings and results.

usage: video.py MAP_DIR RECORDINGS_DIR RESULTS.json OUT.mp4 [--scenes 9,11,12] [--still PREFIX SECOND...]

RECORDINGS_DIR holds one recording per scenario: RushHour, GangWar, Convoy.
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
KINDS = [("immobile", (150, 158, 170)), ("à pied", (236, 240, 245)), ("court sur l'autoroute", (120, 230, 160)),
         ("voiture", (255, 200, 70)), ("moto", (255, 110, 80)), ("avion", (90, 210, 255))]
COLORS = np.array([c for _, c in KINDS], np.uint8)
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
        self.states = np.memmap(d / "states.bin", "u1").reshape(-1, 5, PLAYERS)
        self.maps = np.memmap(d / "maps.bin", "u1").reshape(-1, 8 + 960 * 1280)
        self.heads = np.array(self.maps[:, :8]).view("<u4")
        self.series = np.loadtxt(d / "series.tsv").reshape(-1, 5, 5)
        self.kinds = np.fromfile(d / "kinds.bin", "u1")
        self.wars = np.fromfile(d / "wars.bin", "u1")
        self.first = int(self.series[0, 0, 0])
        self.last = len(self.places) - 1

    def at(self, second):
        return min(max((second * 2) - self.first, 0), self.last - 1)

    def version(self, layout, second):
        frame = self.at(second) + self.first
        return np.where((self.heads[:, 1] == layout) & (self.heads[:, 0] <= frame))[0][-1]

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
def backdrop(name, layout, version, left, top, scale, size, tint):
    """The ground, tinted by zone, with white borders."""
    base = ground(left, top, scale, size)
    if tint == 0:
        return base.astype(np.uint8)
    raster = np.array(recording(name).maps[version, 8:]).reshape(960, 1280)
    xs = np.clip(((left + (np.arange(size[0]) + 0.5) / scale) - WEST) / 25, 0, 1279).astype(int)
    ys = np.clip(((top - (np.arange(size[1]) + 0.5) / scale) - SOUTH) / 25, 0, 959).astype(int)
    labels = raster[np.ix_(ys, xs)]
    out = base * (1 - tint) + ZONES[labels] * tint
    border = np.zeros(labels.shape, bool)
    reach = 1 if size[0] < 1000 else 2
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


def scene(name, layout, second, view, tint=0.42, radius=1, ghosts=False):
    r = recording(name)
    index = LAYOUTS.index(layout)
    image = backdrop(name, index, r.version(index, second), *view.key(), tint).copy()
    points = view.pixels(r.positions(second))
    order = np.argsort(r.kinds, kind="stable")
    colors = COLORS[r.kinds]
    if ghosts:
        marked = r.states[int(r.at(second)), index] >= 128
        colors = np.where(marked[:, None], np.array(GHOST, np.uint8), (colors * 0.75).astype(np.uint8))
        order = np.argsort(marked, kind="stable")
    dots(image, points[order], colors[order], radius)
    if name == "Convoy":
        convoy = np.where(r.kinds == 4)[0][:200]
        dots(image, points[convoy], np.full((200, 3), 255, np.uint8), 3)
    planes = r.kinds == 5
    dots(image, points[planes], np.broadcast_to(COLORS[5], (planes.sum(), 3)), radius + 1)
    return image


def fights(name, layout, second):
    """Fighters on site, and whether their fight is split between servers."""
    r, index, t = recording(name), LAYOUTS.index(layout), int(recording(name).at(second))
    where, owners = r.places[t, :, :2].astype(np.float32), r.states[t, index] & 15
    on_site, split, count = np.zeros(PLAYERS, bool), np.zeros(PLAYERS, bool), 0
    for war in range(1, r.wars.max() + 1):
        members = np.where(r.wars == war)[0]
        close = members[np.hypot(*(where[members] - np.median(where[members], axis=0)).T) < 150]
        if len(close) > len(members) / 2:
            on_site[close] = True
            cut = len(np.unique(owners[close])) > 1
            split[close] = cut
            count += cut
    return on_site, split, count


def live(name, layout, second):
    """Ghosts per 100 players, handovers per second over 10 s, busiest server."""
    r, index = recording(name), LAYOUTS.index(layout)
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
    for name, color in KINDS[:-1]:
        draw.ellipse((x, y + 4, x + 14, y + 18), color)
        text(draw, (x + 22, y), name, 20, SOFT)
        x += 44 + font(20).getlength(name)


def overlay(array, box, alpha=225):
    x0, y0, x1, y1 = box
    a = alpha / 255
    array[y0:y1, x0:x1] = (array[y0:y1, x0:x1] * (1 - a) + np.array(DARK) * a).astype(np.uint8)


def intro(t, length):
    zoom = 1 - 0.15 * t / length
    view = View((2_000, -1_000), 32_000 * zoom, (W, H))
    array = scene("RushHour", "Grid", 120 + t * 12, view, tint=0, radius=1)
    overlay(array, (0, 0, W, 190), 215)
    image = Image.fromarray(array)
    draw = ImageDraw.Draw(image)
    caption(draw, "10 000 joueurs dans Montpellier",
            "Vraies rues, vraie A9. Chaque point est un joueur. La vidéo passe en accéléré.")
    legend(draw, 48, 142)
    footer(draw)
    return image


def explain(t, length):
    """Zoom on a border with ghosts in yellow."""
    view = View((-500, -300), 5_200, (W, H))
    array = scene("RushHour", "Voronoi", 400 + t * 2.5, view, tint=0.38, radius=4, ghosts=True)
    overlay(array, (0, 0, W, 210), 225)
    image = Image.fromarray(array)
    draw = ImageDraw.Draw(image)
    caption(draw, "Le problème : la frontière entre deux serveurs",
            "Une couleur = un serveur. En jaune, les ghosts : à moins de 300 m d'une frontière, le joueur est copié chez le voisin.")
    text(draw, (48, 134), "Chaque ghost coûte 20 mises à jour par seconde. Franchir la ligne blanche coûte une passation.", 26, SOFT)
    text(draw, (48, 172), "Il faut donc peu de monde près des frontières, et une charge égale entre les 16 serveurs.", 24, GOOD)
    footer(draw)
    return image


def meters(draw, x, y, name, layout, second, wide=330):
    ghosts, handovers, peak = live(name, layout, second)
    rows = [("Ghosts", number(ghosts), ghosts / 6000, ghosts > 3_200),
            ("Mises à jour entre serveurs", number(ghosts * 20) + " /s", ghosts / 6000, ghosts > 3_200),
            ("Passations", number(handovers) + " /s", handovers / 100, handovers > 50),
            ("Serveur le plus chargé", "× " + number(peak, 1), peak / 7, peak > 2)]
    for label, value, share, bad in rows:
        text(draw, (x, y), label, 22, SOFT)
        text(draw, (x, y + 28), value, 40, weight="Bold")
        draw.rounded_rectangle((x, y + 84, x + wide, y + 92), 4, (50, 58, 74))
        draw.rounded_rectangle((x, y + 84, x + max(8, wide * min(share, 1)), y + 92), 4, (240, 110, 90) if bad else GOOD)
        y += 128
    text(draw, (x, y), "× 1 = charge idéale", 18, SOFT)


ABOUT = {
    "Grid": ("Des rectangles égaux qui ne bougent jamais.", "Tout le centre-ville tombe sur un ou deux serveurs."),
    "Quadtree": ("Les carrés chargés sont coupés en quatre, puis groupés.", "Équilibré, mais les coupes traversent les foules."),
    "Cells": ("Des cases de 100 m données une à une aux serveurs.", "Les bords suivent les endroits vides."),
    "Voronoi": ("Chaque serveur a un centre et un poids.", "Changer un poids pousse la frontière."),
    "Kd": ("La carte est coupée en deux, encore et encore.", "Un candidat de plus, absent de la documentation."),
}


def solo(layout):
    def draw_it(t, length):
        size = (1400, 1050)
        array = np.full((H, W, 3), DARK, np.uint8)
        second = 120 + t * 660 / length
        array[15:1065, 500:1900] = scene("RushHour", layout, second, whole(size), tint=0.45, radius=1)
        image = Image.fromarray(array)
        draw = ImageDraw.Draw(image)
        rank = LAYOUTS.index(layout) + 1
        text(draw, (40, 34), f"Système {rank} sur 5", 22, SOFT)
        text(draw, (40, 64), TITLES[layout], 44, weight="Bold")
        for i, line in enumerate(ABOUT[layout]):
            wrap(draw, 40, 136 + i * 66, line, 23, 430, SOFT if i == 0 else INK)
        meters(draw, 40, 300, "RushHour", layout, second)
        text(draw, (40, 880), "Heure de pointe", 26, weight="SemiBold")
        text(draw, (40, 916), "les voitures convergent vers le centre", 20, SOFT)
        text(draw, (40, 950), f"temps simulé {clock(second)}", 20, SOFT)
        footer(draw)
        return image
    return draw_it


def wrap(draw, x, y, words, size, width, color):
    line = ""
    for word in words.split():
        if font(size).getlength(f"{line} {word}") > width:
            text(draw, (x, y), line, size, color)
            line, y = "", y + size + 7
        line = f"{line} {word}".strip()
    text(draw, (x, y), line, size, color)


def mosaic(name, title, line, start, end):
    def draw_it(t, length):
        second = start + (end - start) * t / length
        array = np.full((H, W, 3), DARK, np.uint8)
        size, spots, cuts = (632, 440), [], {}
        for i, layout in enumerate(LAYOUTS):
            x, y = 6 + (i % 3) * 638, 134 + (i // 3) * 474
            wars = name == "GangWar"
            view = View((300, 300), 9_000, size) if wars else whole(size)
            panel = scene(name, layout, second, view, tint=0.42, radius=1)
            if wars:
                on_site, split, cuts[layout] = fights(name, layout, second)
                colors = np.where(split[:, None], SPLIT, 255).astype(np.uint8)
                points = view.pixels(recording(name).positions(second))
                dots(panel, points[on_site], colors[on_site], 3)
            array[y:y + 440, x:x + 632] = panel
            overlay(array, (x, y, x + 632, y + 74), 205)
            spots.append((layout, x, y))
        image = Image.fromarray(array)
        draw = ImageDraw.Draw(image)
        text(draw, (24, 20), title, 40, weight="Bold")
        text(draw, (24, 76), line, 24, SOFT)
        text(draw, (W - 24, 30), f"temps simulé {clock(second)}", 24, SOFT, anchor="ra")
        now = {l: live(name, l, second) for l in LAYOUTS}
        for layout, x, y in spots:
            ghosts, handovers, peak = now[layout]
            text(draw, (x + 14, y + 8), TITLES[layout], 24, weight="Bold")
            text(draw, (x + 14, y + 42), f"{number(ghosts)} ghosts    {number(handovers)} passations/s    chargé × {number(peak, 1)}", 20,
                 (255, 150, 130) if peak > 3 else INK)
            if cuts.get(layout):
                text(draw, (x + 618, y + 8), f"{cuts[layout]} coupée{'s' * (cuts[layout] > 1)}", 22, tuple(SPLIT), "Bold", "ra")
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
    caption(draw, "Sans avions, avec les guerres de gangs : c'est serré",
            f"Moyenne de {results['runs']} parties par système : heure de pointe, guerres de gangs, convoi, 2 répartitions de joueurs, 5 tirages au sort.")
    grow = min(1, t / 1.2)
    grow = 1 - (1 - grow) ** 3
    heads = [("ghosts", "Ghosts pour 100 joueurs", 0), ("handovers", "Passations par joueur et par heure", 1),
             ("peak", "Serveur le plus chargé (1 = idéal)", 1), ("crossed", "Tirs qui traversent deux serveurs, en % (guerres de gangs)", 1)]
    for i, (key, label, digits) in enumerate(heads):
        x, y = 48 + (i % 2) * 930, 160 + (i // 2) * 400
        draw.rounded_rectangle((x, y, x + 895, y + 380), 14, PANEL)
        text(draw, (x + 28, y + 22), label, 26, weight="SemiBold")
        top = max(r[key] for r in results["layouts"].values())
        for row, layout in enumerate(results["order"]):
            value, line = results["layouts"][layout][key], y + 80 + row * 56
            winner = layout == results["winner"]
            text(draw, (x + 28, line + 4), TITLES[layout], 23, INK if winner else SOFT, "Bold" if winner else "Regular")
            draw.rounded_rectangle((x + 270, line + 4, x + 270 + max(6, 490 * value / top * grow), line + 34), 5,
                                   GOOD if winner else (92, 108, 138))
            text(draw, (x + 282 + 490 * value / top * grow, line + 5), number(value * grow * (100 if key == "crossed" else 1), digits), 23,
                 weight="Bold" if winner else "Regular")
    text(draw, (48, 1008), "Les cellules équilibrent mieux la charge. Voronoï coupe deux fois moins de tirs.", 24, SOFT)
    text(draw, (48, 972), "La grille est éliminée : un seul serveur y porte environ 40 % des joueurs.", 24, SOFT)
    footer(draw)
    return image


def facts():
    cells, voronoi = results["layouts"]["Cells"], results["layouts"]["Voronoi"]
    gap = lambda key: f"{100 * (cells[key] / voronoi[key] - 1):+.0f} %".replace("-", "− ").replace("+", "+ ")
    return [
        (gap("peak"), "de charge sur le pire serveur", "cellules par rapport à Voronoï"),
        (gap("ghosts"), "de ghosts et de mises à jour", "cellules par rapport à Voronoï"),
        (gap("handovers"), "de passations", "ici, Voronoï fait mieux"),
        (f"{number(100 * cells['crossed'], 1)} %", "des tirs entre deux serveurs",
         f"contre {number(100 * voronoi['crossed'], 1)} % avec Voronoï, qui fait mieux"),
    ]


def verdict(t, length):
    second = 300 + t * 12
    array = scene("RushHour", results["winner"], second, View((2_000, -1_500), 32_000, (W, H)), tint=0.4)
    overlay(array, (0, 0, W, H), 185)
    image = Image.fromarray(array)
    draw = ImageDraw.Draw(image)
    text(draw, (120, 130), "Le meilleur choix, de peu", 34, GOOD, "SemiBold")
    text(draw, (120, 178), "Cellules de 100 m, marge de 50 m", 68, weight="Bold")
    for i, (big, what, than) in enumerate(facts()):
        y = 330 + i * 150
        text(draw, (120, y), big, 56, (255, 170, 80) if "mieux" in than else GOOD, "Bold")
        text(draw, (420, y + 6), what, 30)
        text(draw, (420, y + 48), than, 24, SOFT)
    footer(draw)
    return image


SCENES = [
    (9, intro), (13, explain),
    *[(9, solo(layout)) for layout in LAYOUTS],
    (15, mosaic("RushHour", "Heure de pointe, les cinq en même temps", "Mêmes joueurs, mêmes trajets. Seul le découpage change.", 150, 900)),
    (24, mosaic("GangWar", "20 guerres de gangs, sans avions", "Bagarres en blanc. En rouge, une bagarre coupée entre deux serveurs : ses tirs doivent traverser.", 150, 1150)),
    (13, mosaic("Convoy", "Convoi : 200 motos groupées sur l'A9", "Le convoi est en blanc. À 200 km/h, tout le groupe change de serveur en quelques secondes.", 80, 700)),
    (13, ranking), (13, verdict),
]
if "--scenes" in sys.argv:
    SCENES = [SCENES[int(i)] for i in sys.argv[sys.argv.index("--scenes") + 1].split(",")]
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
