"use strict";

// The server decides where everyone is. The page only draws it: the others a little in the past, between two
// states, and the player ahead of its state by the wishes that the state cannot hold yet.

const TICK_MS = 50;
// The others are shown this far behind the newest state, so that there is one on each side.
const BEHIND_MS = 100;
// Past the newest state, another player goes on at its velocity for this long at most.
const EXTRAPOLATE_MS = 300;
// The player is never ahead of its state by more than this.
const MOST_AHEAD_MS = 600;
// A correction fades with this time constant. A larger one than SNAP_M is shown at once. For the others, what they
// cover in EXTRAPOLATE_MS comes on top.
const FADE_MS = 100;
const SNAP_M = 4;
const RADIUS_M = 0.4; // the walker's, against buildings
const EDGE_M = 0.01; // the zone server lets its center reach the edge of the ground
const REPEAT_WISH_MS = 200;
const RETRY_MS = 1000;
// The outcome of a choice of weapon is awaited for this long at most: another page may have chosen since.
const SETTLE_MS = 5000;
// A shot goes this often while the trigger is held. With no pointer, it aims this far ahead of the player.
const FIRE_EVERY_MS = 250;
const AHEAD_M = 20;

const canvas = document.getElementById("view");
const context = canvas.getContext("2d", { alpha: false });
const light = document.getElementById("light");
const line = document.getElementById("line");
const notice = document.getElementById("notice");
const message = document.getElementById("message");
const hint = document.getElementById("hint");
const stick = document.getElementById("stick");
const knob = document.getElementById("knob");
const take = document.getElementById("take");
const arm = document.getElementById("arm");
const fire = document.getElementById("fire");
const ride = document.getElementById("ride");

let colors = {};
let ratio = 1;
let width = 0;
let height = 0;
let zoom = Math.min(innerWidth, innerHeight) < 600 ? 7 : 9; // pixels per meter
const camera = { x: 0, y: 0 };

// ---- The map ----

const CELL_M = 128;
// `walls` holds seven numbers per segment. `near` finds them: for each square of WALLS_M, where its segments start.
const map = { ground: new Path2D(), cells: new Map(), walls: new Float32Array(0), near: new Map(), reach: 0 };
const WALLS_M = 16;

async function loadMap() {
  const response = await fetch("/map");
  if (!response.ok) throw new Error(response.statusText);
  const data = new DataView(await response.arrayBuffer());
  let at = 0;
  const number = () => {
    const value = data.getUint32(at, true);
    at += 4;
    return value;
  };
  const coordinate = () => {
    const value = data.getFloat32(at, true);
    at += 4;
    return value;
  };
  const segments = [];
  for (const layer of ["ground", "obstacles"]) {
    for (let loops = number(); loops > 0; loops -= 1) {
      const points = [];
      for (let count = number(); count > 0; count -= 1) points.push([coordinate(), coordinate()]);
      let path = map.ground;
      if (layer === "obstacles") {
        const [x, y] = points[0];
        const key = `${Math.floor(x / CELL_M)},${Math.floor(y / CELL_M)}`;
        if (!map.cells.has(key)) map.cells.set(key, new Path2D());
        path = map.cells.get(key);
      }
      points.forEach(([x, y], index) => {
        if (index === 0) path.moveTo(x, y);
        else path.lineTo(x, y);
        const [nextX, nextY] = points[(index + 1) % points.length];
        // With the side that can be walked: left of the ground, right of an obstacle.
        const length = Math.hypot(nextX - x, nextY - y) || 1;
        const side = layer === "ground" ? 1 / length : -1 / length;
        const keep = layer === "ground" ? EDGE_M : RADIUS_M;
        segments.push(x, y, nextX, nextY, (y - nextY) * side, (nextX - x) * side, keep);
        if (layer === "obstacles") {
          map.reach = Math.max(map.reach, Math.abs(x - points[0][0]), Math.abs(y - points[0][1]));
        }
      });
      path.closePath();
    }
  }
  map.walls = Float32Array.from(segments);
  for (let i = 0; i < segments.length; i += 7) {
    const [ax, ay, bx, by] = segments.slice(i, i + 4);
    for (const key of squares(Math.min(ax, bx), Math.min(ay, by), Math.max(ax, bx), Math.max(ay, by))) {
      if (!map.near.has(key)) map.near.set(key, []);
      map.near.get(key).push(i);
    }
  }
  layer.zoom = 0;
}

// Drawing the whole city 60 times a second is too slow: it is drawn once on a canvas larger than the view,
// which is then only moved.
const MARGIN = 0.35;
const layer = { canvas: document.createElement("canvas"), x: 0, y: 0, zoom: 0, at: 0 };

function drawLayer(now) {
  const spanX = width * (1 + 2 * MARGIN);
  const spanY = height * (1 + 2 * MARGIN);
  const scale = layer.zoom / zoom;
  const moved =
    Math.abs(camera.x - layer.x) * zoom > width * MARGIN * 0.8 ||
    Math.abs(camera.y - layer.y) * zoom > height * MARGIN * 0.8;
  // While a zoom goes on, the picture is stretched, and drawn again at most 10 times a second.
  const rescaled = layer.zoom !== zoom && (now - layer.at > 100 || scale > 1.3 || scale < 0.77);
  if (layer.zoom === 0 || rescaled || (layer.zoom === zoom && moved)) {
    layer.canvas.width = Math.ceil(spanX * ratio);
    layer.canvas.height = Math.ceil(spanY * ratio);
    Object.assign(layer, { x: camera.x, y: camera.y, zoom, at: now });
    paint(layer.canvas.getContext("2d"), spanX, spanY);
  }
  const stretch = zoom / layer.zoom;
  const w = (layer.canvas.width / ratio) * stretch;
  const h = (layer.canvas.height / ratio) * stretch;
  // On whole device pixels: a picture moved by a part of one is resampled, at several times the cost.
  const whole = (value) => Math.round(value * ratio) / ratio;
  const left = whole(width / 2 + (layer.x - camera.x) * zoom - w / 2);
  const top = whole(height / 2 - (layer.y - camera.y) * zoom - h / 2);
  if (stretch !== 1) {
    context.fillStyle = colors.water;
    context.fillRect(0, 0, width, height);
  }
  context.drawImage(layer.canvas, left, top, w, h);
}

function paint(target, spanX, spanY) {
  target.fillStyle = colors.water;
  target.fillRect(0, 0, layer.canvas.width, layer.canvas.height);
  const scale = layer.zoom * ratio;
  target.setTransform(
    scale, 0, 0, -scale,
    (spanX / 2) * ratio - layer.x * scale,
    (spanY / 2) * ratio + layer.y * scale,
  );
  target.fillStyle = colors.ground;
  target.fill(map.ground, "nonzero");
  target.fillStyle = colors.building;
  target.strokeStyle = colors.edge;
  target.lineWidth = 1 / layer.zoom;
  const halfX = spanX / 2 / layer.zoom + map.reach;
  const halfY = spanY / 2 / layer.zoom + map.reach;
  const draw = (path) => {
    target.fill(path, "nonzero");
    if (layer.zoom >= 2) target.stroke(path);
  };
  const [west, east] = [layer.x - halfX, layer.x + halfX].map((x) => Math.floor(x / CELL_M));
  const [south, north] = [layer.y - halfY, layer.y + halfY].map((y) => Math.floor(y / CELL_M));
  for (let column = west; column <= east; column += 1) {
    for (let row = south; row <= north; row += 1) {
      const path = map.cells.get(`${column},${row}`);
      if (path) draw(path);
    }
  }
}

// ---- Names ----

// What each number of a kind or a stance means. A number with no name is an ordinary entity.
let names = { kinds: [], stances: [] };

async function loadNames() {
  const response = await fetch("/names");
  if (!response.ok) throw new Error(response.statusText);
  names = await response.json();
}

// ---- Walls, for the guess of the player's own position ----

function squares(west, south, east, north) {
  const keys = [];
  for (let column = Math.floor(west / WALLS_M); column <= Math.floor(east / WALLS_M); column += 1) {
    for (let row = Math.floor(south / WALLS_M); row <= Math.floor(north / WALLS_M); row += 1) {
      keys.push(`${column},${row}`);
    }
  }
  return keys;
}

// The segments that a walk of `length` meters from there can meet.
function wallsAround(x, y, length) {
  const far = length + 2 * RADIUS_M;
  const found = new Set();
  for (const key of squares(x - far, y - far, x + far, y + far)) {
    for (const i of map.near.get(key) ?? []) found.add(i);
  }
  return [...found].map((i) => map.walls.subarray(i, i + 7));
}

function closest(x, y, ax, ay, bx, by) {
  const [dx, dy] = [bx - ax, by - ay];
  const along = Math.max(0, Math.min(1, ((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy || 1)));
  const [px, py] = [ax + along * dx, ay + along * dy];
  return { far: Math.hypot(x - px, y - py), px, py, along };
}

// A short walk that slides along walls, much as the server's does. A wall never pushes further than where the step
// started, so a position that the server rounded onto a wall is not thrown through it.
function walk(from, dx, dy) {
  const steps = Math.ceil(Math.hypot(dx, dy) / (RADIUS_M / 2));
  const walls = wallsAround(from.x, from.y, Math.hypot(dx, dy));
  let { x, y } = from;
  for (let step = 0; step < steps; step += 1) {
    const [lastX, lastY] = [x, y];
    x += dx / steps;
    y += dy / steps;
    for (const [ax, ay, bx, by, nx, ny, keep] of walls) {
      const reach = keep + RADIUS_M;
      if (Math.min(ax, bx) > x + reach || Math.max(ax, bx) < x - reach) continue;
      if (Math.min(ay, by) > y + reach || Math.max(ay, by) < y - reach) continue;
      const near = closest(x, y, ax, ay, bx, by);
      if (near.along > 0 && near.along < 1) {
        const now = (x - ax) * nx + (y - ay) * ny;
        const before = (lastX - ax) * nx + (lastY - ay) * ny;
        const least = Math.min(keep, before);
        if (now < least && before > -RADIUS_M) {
          x += nx * (least - now);
          y += ny * (least - now);
        }
      } else if (near.far > 0) {
        // Around a corner.
        const least = Math.min(keep, closest(lastX, lastY, ax, ay, bx, by).far);
        if (near.far < least) {
          x = near.px + ((x - near.px) / near.far) * least;
          y = near.py + ((y - near.py) / near.far) * least;
        }
      }
    }
  }
  return { x, y };
}

// ---- Wishes ----

// Every change of wish with its time, to replay those that a state does not hold yet.
let wishes = [{ at: 0, east: 0, north: 0 }];
const held = new Set();
let touch = { east: 0, north: 0 };

const KEYS = {
  ArrowUp: [0, 1], KeyW: [0, 1],
  ArrowDown: [0, -1], KeyS: [0, -1],
  ArrowLeft: [-1, 0], KeyA: [-1, 0],
  ArrowRight: [1, 0], KeyD: [1, 0],
};

function wish() {
  let east = touch.east;
  let north = touch.north;
  for (const code of held) {
    east += KEYS[code][0];
    north += KEYS[code][1];
  }
  const length = Math.max(1, Math.hypot(east, north));
  return { east: east / length, north: north / length };
}

// The heading that the player walks to. Null when it stands.
function walking() {
  const { east, north } = wishes[wishes.length - 1];
  return east !== 0 || north !== 0 ? Math.atan2(north, east) : null;
}

function wished() {
  const next = wish();
  const last = wishes[wishes.length - 1];
  if (next.east === last.east && next.north === last.north) return;
  wishes.push({ at: performance.now(), ...next });
  sendWish(next);
}

function send(value) {
  if (socket && socket.readyState === WebSocket.OPEN) socket.send(JSON.stringify(value));
}

// Only a walk is repeated: the relay keeps the stance by itself.
setInterval(() => {
  const now = wish();
  if (now.east !== 0 || now.north !== 0) sendWish(now);
}, REPEAT_WISH_MS);

// ---- The weapon ----

// Whether this page wants the weapon out. Null until the server has said how the player holds itself, so that a page
// that was just opened does not put it away.
let drawn = null;
// The last time that this page had its say, until a state holds the outcome. The number tells it from any other choice,
// also of another page.
const choice = { number: 0, at: 0, awaited: false };

function choose() {
  Object.assign(choice, { number: Math.floor(Math.random() * 2 ** 32), at: performance.now(), awaited: true });
  sendWish(wish());
}

function sendWish(walking) {
  if (drawn === null) return;
  if (aboard()) walking = { east: 0, north: 0 };
  send({ ...walking, stance: drawn ? names.stances.indexOf("armed") : 0, choice: choice.number });
}

// A shot holds the player in a stance of its own for a moment, with the weapon still out.
function armed() {
  const how = state && state.own && names.stances[state.own[6]];
  return how === "armed" || how === "firing";
}

// At health 0, it lies where it is until it gets up.
function down() {
  return Boolean(state && state.own) && state.own[7] === 0;
}

function canArm() {
  if (!state || !state.own || down() || aboard()) return false;
  return state.link === "connected" && drawn !== null && names.stances.includes("armed");
}

// The server has the last word: it may refuse, or another page may choose.
function heed(next) {
  // Who is out holds nothing: the choice from before stands for when it gets up.
  if (!next.own || next.link !== "connected" || names.stances.length === 0 || down()) return;
  if (next.choice === choice.number || next.came > choice.at + SETTLE_MS) choice.awaited = false;
  if (drawn === null || !choice.awaited) drawn = armed();
}

function showArm() {
  const out = armed();
  const label = out ? "Ranger (F)" : "Dégainer (F)";
  if (arm.textContent !== label) arm.textContent = label;
  arm.classList.toggle("out", out);
  arm.disabled = !canArm();
  fire.disabled = !canShoot();
  canvas.classList.toggle("aim", canShoot());
  // A disabled button may never say that the finger left it.
  if (!canShoot()) letGo();
}

function toggle() {
  if (!canArm()) return;
  drawn = !drawn;
  choose();
  showArm();
}

// On press: a second finger gets no click while the first one holds the stick. A click with no press is the keyboard's.
arm.addEventListener("pointerdown", (event) => {
  event.preventDefault();
  if (event.button === 0) toggle();
});
arm.addEventListener("click", (event) => {
  if (event.detail === 0) toggle();
});

// ---- Shots ----

// What holds the trigger: "mouse", "space" or "button". The last one to press has it.
let trigger = null;
let repeat = 0;
const pointer = { x: 0, y: 0 };

function canShoot() {
  return canArm() && drawn && armed() && clock !== null;
}

function ahead() {
  const heading = walking() ?? own.heading;
  return { x: own.x + Math.cos(heading) * AHEAD_M, y: own.y + Math.sin(heading) * AHEAD_M };
}

// The page says when the picture that it aims at was: the server looks for the others where they were then.
function shoot({ x, y }) {
  if (!canShoot()) return;
  send({ shoot: [x, y], at: (performance.now() + clock - BEHIND_MS) / TICK_MS });
}

function pull(source, aim) {
  if (!canShoot()) return;
  letGo();
  trigger = source;
  shoot(aim());
  repeat = setInterval(() => shoot(aim()), FIRE_EVERY_MS);
}

// With no source, whatever holds it lets go.
function letGo(source) {
  if (source !== undefined && source !== trigger) return;
  clearInterval(repeat);
  trigger = null;
}

canvas.addEventListener("pointerdown", (event) => {
  if (event.pointerType !== "mouse" || event.button !== 0) return;
  canvas.setPointerCapture(event.pointerId);
  Object.assign(pointer, { x: event.clientX, y: event.clientY });
  pull("mouse", () => onMap(pointer.x, pointer.y));
});
canvas.addEventListener("pointermove", (event) => {
  if (event.pointerType !== "mouse") return;
  Object.assign(pointer, { x: event.clientX, y: event.clientY });
  // While another button is down, no "pointerup" says that this one was released.
  if (!(event.buttons & 1)) letGo("mouse");
});
fire.addEventListener("pointerdown", (event) => {
  event.preventDefault();
  if (event.button === 0) pull("button", ahead);
});
// A click with no press is the keyboard's.
fire.addEventListener("click", (event) => {
  if (event.detail === 0) shoot(ahead());
});
for (const end of ["pointerup", "pointercancel", "lostpointercapture"]) {
  canvas.addEventListener(end, (event) => {
    if (event.pointerType === "mouse") letGo("mouse");
  });
  fire.addEventListener(end, () => letGo("button"));
}

function release() {
  letGo();
  held.clear();
  lift();
  wished();
}

// `code` names a key by its place on the keyboard: WASD there is ZQSD on a French one.
addEventListener("keydown", (event) => {
  if (event.ctrlKey || event.metaKey || event.altKey) return;
  if (event.code === "KeyF" && !event.repeat) toggle();
  if (event.code === "KeyE" && !event.repeat) hop();
  // On a button, the space bar presses the button.
  if (event.code === "Space" && !(event.target instanceof HTMLButtonElement)) {
    event.preventDefault();
    if (!event.repeat) pull("space", ahead);
  }
  if (!(event.code in KEYS)) return;
  event.preventDefault();
  held.add(event.code);
  hint.hidden = true;
  wished();
});
take.addEventListener("click", () => {
  send({ take_back: true });
  take.blur();
});

addEventListener("keyup", (event) => {
  if (event.code === "Space") letGo("space");
  if (held.delete(event.code)) wished();
});
addEventListener("blur", release);
addEventListener("pagehide", release);
document.addEventListener("visibilitychange", () => {
  if (!document.hidden) return;
  release();
  // Nothing steers it any more.
  if (wheel) Object.assign(wheel, { speed: 0, slide: { east: 0, north: 0 }, stands: LETS_GO_MS + 1 });
});

// ---- The wheel ----

// The page moves the car at once, and the zone server checks where it went. When the server decides otherwise, its
// `placed` changes, and the page starts again from there.

// The slowest car that the server has: it takes whatever this one does.
const TOP_SPEED = 30;
const PUSH = 5; // meters per second, per second
const BRAKES = 9;
const COASTS = 1.5;
const BACKWARD = 5; // meters per second
const AXLES_M = 2.6;
const MOST_STEER = 0.6; // radians
const STEERS = 2.5; // radians per second
const GRIP = 8; // meters per second, per second, sideways
const WHEEL_STEP_MS = 10;
const DRIVE_EVERY_MS = 50;
// A page whose car has stood for this long says nothing of it any more, and shows it where the server has it: the same
// player may drive on another page.
const LETS_GO_MS = 700;
// A crash is worked out as the zone server does, from a slightly deeper overlap, so that the server sees every crash that
// the page shows. Its answer comes within WAITS_MS, or there was none.
const BRUSH_M = 0.15;
const BOUNCE = 0.2;
// Slower than this, two cars only touch, up to an overlap of STUCK_M and what the slower one covers in a tick
// toward the other.
const GENTLE = 1.5; // meters per second
const STUCK_M = 0.3;
const SLIDES = 6; // meters per second, per second
const WAITS_MS = 400;
const HOP_M = 5; // from the middle of a car
const MOST_LEAD_MS = 200;
const LEAD_CHANGES = 0.3;
const LEAD_SETTLES_MS = 1000;
const HOP_AGAIN_MS = 1000;
// Those that a player can take. The others belong to the traffic.
const FIRST_PARKED = 2 ** 52 + 2 ** 51 + 2 ** 50;

// The car that the player drives, as the page moved it. It slides east and north after a crash, on top of its speed.
// `waits` is until when the page expects what the server makes of a crash. `stands` is for how long it has, in milliseconds. While `glides`,
// the camera is still on its way to it.
let wheel = null;
let leaving = false;
let hopping = 0; // a timer

function aboard() {
  return state && state.own ? state.own[8] : 0;
}

// The nearest car to get into.
function nearest() {
  if (!state || !state.own || down() || aboard()) return null;
  let best = null;
  let least = HOP_M;
  for (const [id, , x, y, , , , kind] of state.others) {
    if (names.kinds[kind] !== "car" || id < FIRST_PARKED) continue;
    const far = Math.hypot(x - own.x, y - own.y);
    if (far < least) [best, least] = [id, far];
  }
  return best;
}

function hop() {
  clearTimeout(hopping);
  if (aboard()) {
    leaving = true;
    send({ board: null });
    return;
  }
  const car = nearest();
  if (car === null) return;
  send({ board: car });
  // Another player may have it. Without this, the player would get in much later, on walking by.
  hopping = setTimeout(() => {
    if (!aboard()) send({ board: null });
  }, HOP_AGAIN_MS);
}

function showRide() {
  const inside = aboard() !== 0;
  const label = inside ? "Descendre (E)" : "Monter (E)";
  if (ride.textContent !== label) ride.textContent = label;
  ride.hidden = !inside && nearest() === null;
}

// The place that the walls leave between them and the car, in meters. Below 0, it is in one.
function room(x, y, heading) {
  const wide = CAR_WIDE_M / 2;
  const reach = CAR_LONG_M / 2 - wide;
  let least = Infinity;
  for (const [ax, ay, bx, by, , , keep] of wallsAround(x, y, CAR_LONG_M)) {
    // The middle of the car stays on the ground. All of it stays out of the obstacles.
    const obstacle = keep > EDGE_M * 2;
    for (const along of obstacle ? [-reach, -reach / 2, 0, reach / 2, reach] : [0]) {
      const { far } = closest(x + Math.cos(heading) * along, y + Math.sin(heading) * along, ax, ay, bx, by);
      least = Math.min(least, far - (obstacle ? wide : 0.3));
    }
  }
  return least;
}

// The other cars near the wheel, where they are by now rather than where the last states had them.
function carsAround(now) {
  if (clock === null) return [];
  const cars = [];
  for (const [id, other] of others) {
    if (names.kinds[other.kind] !== "car" || id === wheel.id) continue;
    const car = place(other, now, now + clock + leads);
    if (Math.hypot(car.x - wheel.x, car.y - wheel.y) < 40) cars.push(car);
  }
  return cars;
}

// The way from one car to another that it touches, and how deep. `null` if they are apart.
function overlap(one, other) {
  const [east, north] = [other.x - one.x, other.y - one.y];
  if (Math.hypot(east, north) > CAR_LONG_M + CAR_WIDE_M) return null;
  const axes = ({ heading }) => {
    const [cos, sin] = [Math.cos(heading), Math.sin(heading)];
    return [[cos, sin], [-sin, cos]];
  };
  const [mine, theirs] = [axes(one), axes(other)];
  const reach = ([long, wide], x, y) =>
    (Math.abs(long[0] * x + long[1] * y) * CAR_LONG_M + Math.abs(wide[0] * x + wide[1] * y) * CAR_WIDE_M) / 2;
  let least = null;
  for (const [x, y] of [...mine, ...theirs]) {
    const apart = east * x + north * y;
    const depth = reach(mine, x, y) + reach(theirs, x, y) - Math.abs(apart);
    if (depth <= 0) return null;
    const side = apart < 0 ? -1 : 1;
    if (!least || depth < least.depth) least = { x: x * side, y: y * side, depth };
  }
  return least;
}

function goesTo() {
  const { heading, speed: goes, slide } = wheel;
  return { east: Math.cos(heading) * goes + slide.east, north: Math.sin(heading) * goes + slide.north };
}

// The player sees the crash at once. The server gets the motion that led to it, and nothing after it before it answers:
// it would else see a car that turned back just before the other one.
function bump(now) {
  if (now < wheel.waits) return;
  for (const car of wheel.cars) {
    const touch = overlap(wheel, car);
    if (!touch || touch.depth <= BRUSH_M) continue;
    const { east, north } = goesTo();
    const closing = (east - car.east) * touch.x + (north - car.north) * touch.y;
    const slower = Math.min(
      Math.abs(east * touch.x + north * touch.y),
      Math.abs(car.east * touch.x + car.north * touch.y),
    );
    const stuck = touch.depth > Math.min(STUCK_M + (slower * TICK_MS) / 1000, CAR_WIDE_M / 2);
    if (closing <= (stuck ? 0 : GENTLE)) continue;
    tellMotion();
    // Both weigh the same here.
    const push = ((1 + BOUNCE) * closing) / 2;
    wheel.slide = { east: east - touch.x * push, north: north - touch.y * push };
    wheel.speed = 0;
    wheel.waits = now + WAITS_MS;
    return;
  }
}

function turnWheel(seconds) {
  const { east: side, north: push } = leaving ? { east: 0, north: 0 } : wish();
  const { speed: was } = wheel;
  const slow = (by) => Math.sign(was) * Math.max(0, Math.abs(was) - by * seconds);
  if (leaving || (push !== 0 && was !== 0 && Math.sign(push) !== Math.sign(was))) wheel.speed = slow(BRAKES);
  else if (push === 0) wheel.speed = slow(COASTS);
  else wheel.speed = Math.max(-BACKWARD, Math.min(TOP_SPEED, was + push * PUSH * seconds));
  const steer = -side * MOST_STEER;
  wheel.steer += Math.max(-STEERS * seconds, Math.min(STEERS * seconds, steer - wheel.steer));
  const { speed: goes } = wheel;
  const most = GRIP / Math.max(1, Math.abs(goes));
  const turns = Math.max(-most, Math.min(most, (goes * Math.tan(wheel.steer)) / AXLES_M));
  const heading = wheel.heading + turns * seconds;
  const slides = Math.hypot(wheel.slide.east, wheel.slide.north);
  const keeps = slides > 0 ? Math.max(0, 1 - (SLIDES * seconds) / slides) : 0;
  wheel.slide = { east: wheel.slide.east * keeps, north: wheel.slide.north * keeps };
  const x = wheel.x + (Math.cos(heading) * goes + wheel.slide.east) * seconds;
  const y = wheel.y + (Math.sin(heading) * goes + wheel.slide.north) * seconds;
  const left = room(x, y, heading);
  // A car that already touches can still move away.
  if (left > 0.02 || left > room(wheel.x, wheel.y, wheel.heading)) Object.assign(wheel, { x, y, heading });
  else Object.assign(wheel, { speed: 0, slide: { east: 0, north: 0 } });
}

// Whether what the page does now still counts. The server stops a car that it hears nothing of.
function heard(now) {
  return state !== null && state.link === "connected" && state.silent + now - state.came <= MOST_AHEAD_MS;
}

function driveOn(now, elapsed) {
  if (!wheel || !heard(now)) return;
  const { east, north } = wish();
  const still = wheel.speed === 0 && wheel.slide.east === 0 && wheel.slide.north === 0;
  wheel.stands = still && east === 0 && north === 0 ? wheel.stands + elapsed : 0;
  wheel.owed += elapsed;
  wheel.cars = carsAround(now);
  for (; wheel.owed >= WHEEL_STEP_MS; wheel.owed -= WHEEL_STEP_MS) {
    turnWheel(WHEEL_STEP_MS / 1000);
    bump(now);
  }
}

function tellMotion() {
  if (state.placed !== wheel.placed) return;
  const { placed, x, y, heading } = wheel;
  send({ drive: { placed, x, y, ...goesTo(), heading } });
}

setInterval(() => {
  if (wheel && state && wheel.stands <= LETS_GO_MS && performance.now() >= wheel.waits) tellMotion();
}, DRIVE_EVERY_MS);

// Takes what the server says of the car: a new decision, or that the player is out of it.
function obey(next) {
  if (next.link === "replaced" || !next.own || next.own[8] === 0 || next.own[7] === 0) {
    wheel = null;
    leaving = false;
  } else if (next.ride && (!wheel || wheel.placed !== next.placed || wheel.stands > LETS_GO_MS)) {
    const [id, x, y, east, north, heading] = next.ride;
    const goes = east * Math.cos(heading) + north * Math.sin(heading);
    const follows = wheel !== null && wheel.placed === next.placed;
    // Nobody drives on this page. It leaves a car that was hit to the server, or to the page that does.
    const quiet = wheel !== null && wheel.stands > LETS_GO_MS;
    wheel = {
      id, placed: next.placed, x, y, heading, steer: 0,
      // The state is from a moment ago. The car has slid on since.
      owed: wheel && !follows && !quiet ? Math.min(MOST_LEAD_MS, next.age ?? 0) : 0,
      // What is left of a crash is a slide. A page that takes over a moving car goes on.
      speed: wheel ? 0 : goes,
      slide: wheel && !follows && !quiet ? { east, north } : { east: 0, north: 0 },
      waits: 0,
      cars: [],
      stands: wheel ? wheel.stands : LETS_GO_MS + 1,
      glides: wheel ? wheel.glides : true,
    };
  }
}

ride.addEventListener("pointerdown", (event) => {
  event.preventDefault();
  if (event.button === 0) hop();
});
ride.addEventListener("click", (event) => {
  if (event.detail === 0) hop();
});

// ---- Touch and zoom ----

const STICK_M = 46;
const fingers = new Map();
let stickFinger = null;
let pinch = 0;

function setZoom(value) {
  zoom = Math.max(0.5, Math.min(48, value));
}

addEventListener("wheel", (event) => {
  event.preventDefault();
  const pixels = event.deltaMode === 1 ? event.deltaY * 30 : event.deltaY;
  setZoom(zoom * Math.exp(-pixels * (event.ctrlKey ? 0.01 : 0.0015)));
}, { passive: false });

function lift() {
  stickFinger = null;
  touch = { east: 0, north: 0 };
  stick.classList.remove("held");
  stick.style.left = "";
  stick.style.top = "";
  stick.style.bottom = "";
  knob.style.translate = "";
}

function spread() {
  const [a, b] = [...fingers.values()];
  return Math.hypot(a.x - b.x, a.y - b.y);
}

canvas.addEventListener("pointerdown", (event) => {
  if (event.pointerType === "mouse") return;
  canvas.setPointerCapture(event.pointerId);
  fingers.set(event.pointerId, { x: event.clientX, y: event.clientY });
  if (fingers.size === 1) {
    // The stick comes under the finger, wherever it lands.
    stickFinger = { id: event.pointerId, x: event.clientX, y: event.clientY };
    stick.classList.add("held");
    stick.style.left = `${event.clientX - 60}px`;
    stick.style.top = `${event.clientY - 60}px`;
    stick.style.bottom = "auto";
  } else if (fingers.size === 2) {
    // A second finger far from the first one zooms. The player stops.
    lift();
    wished();
    pinch = spread();
  }
});

canvas.addEventListener("pointermove", (event) => {
  const finger = fingers.get(event.pointerId);
  if (!finger) return;
  finger.x = event.clientX;
  finger.y = event.clientY;
  if (fingers.size === 2) {
    const now = spread();
    if (pinch > 0) setZoom(zoom * (now / pinch));
    pinch = now;
  } else if (stickFinger && stickFinger.id === event.pointerId) {
    let dx = event.clientX - stickFinger.x;
    let dy = event.clientY - stickFinger.y;
    const far = Math.hypot(dx, dy);
    if (far > STICK_M) {
      dx *= STICK_M / far;
      dy *= STICK_M / far;
    }
    knob.style.translate = `${dx}px ${dy}px`;
    // A small dead zone, so that a resting finger does not walk.
    touch = far < 8 ? { east: 0, north: 0 } : { east: dx / STICK_M, north: -dy / STICK_M };
    wished();
  }
});

for (const end of ["pointerup", "pointercancel"]) {
  canvas.addEventListener(end, (event) => {
    fingers.delete(event.pointerId);
    pinch = 0;
    if (stickFinger && stickFinger.id === event.pointerId) {
      lift();
      wished();
    }
  });
}

// ---- States ----

let socket = null;
let state = null; // the last message, with the time it came
let everConnected = false;
let speed = 4; // meters per second: what a zone server gives a walker, then the fastest velocity seen
let clock = null; // server milliseconds less page milliseconds
const NO_GAP = { x: 0, y: 0, heading: 0 };
const others = new Map(); // of each, the last states, and the gap that fades since the last one
const newStates = []; // when each newer tick came, over the last second
const own = { offsetX: 0, offsetY: 0, x: 0, y: 0, heading: Math.PI / 2, seen: false };

function connect() {
  socket = new WebSocket(`ws://${location.host}/ws`);
  socket.onmessage = (event) => hear(JSON.parse(event.data));
  socket.onopen = choose;
  socket.onclose = () => {
    state = null;
    wheel = null;
    others.clear();
    clock = null;
    showArm();
    setTimeout(connect, RETRY_MS);
  };
}

// Where the state puts the player, moved by what was wished after what the state holds.
function guess(now) {
  if (wheel) return { x: wheel.x, y: wheel.y };
  if (!state || !state.own) return null;
  const [x, y] = state.own;
  let at = { x, y };
  if (down() || aboard() || state.age === null || state.silent > MOST_AHEAD_MS) return at;
  let from = Math.max(state.came - state.age, now - MOST_AHEAD_MS);
  for (let i = 0; i < wishes.length; i += 1) {
    const end = i + 1 < wishes.length ? wishes[i + 1].at : now;
    if (end <= from) continue;
    const seconds = (Math.min(end, now) - from) / 1000;
    const { east, north } = wishes[i];
    if (seconds > 0 && (east !== 0 || north !== 0)) {
      at = walk(at, east * speed * seconds, north * speed * seconds);
    }
    from = end;
  }
  return at;
}

function hear(next) {
  const now = performance.now();
  next.came = now;
  if (next.link === "connected") everConnected = true;
  const clockBefore = clock;
  const newer = !state || next.tick > state.tick;
  if (newer && next.link === "connected") newStates.push(now);
  if (newer) {
    const offset = next.tick * TICK_MS - now;
    if (clock === null || offset > clock || clock - offset > 1000) clock = offset;
    else clock += (offset - clock) * 0.05;
  }
  const before = guess(now);
  const wasDown = down();
  state = next;
  heed(next);
  obey(next);
  showArm();
  showRide();
  if (next.own && !aboard()) speed = Math.max(speed, Math.hypot(next.own[2], next.own[3]));
  const after = guess(now);
  if (wasDown || down()) {
    // It falls and gets up where the state says, with no glide.
    own.offsetX = own.offsetY = 0;
  } else if (before && after) {
    own.offsetX += before.x - after.x;
    own.offsetY += before.y - after.y;
    if (Math.hypot(own.offsetX, own.offsetY) > SNAP_M) own.offsetX = own.offsetY = 0;
  }
  // Wishes that no guess can need any more.
  while (wishes.length > 1 && wishes[1].at < now - 2 * MOST_AHEAD_MS) wishes.shift();

  const present = new Set();
  for (const [id, tick, x, y, east, north, heading, kind, stance, health, inside] of next.others) {
    present.add(id);
    if (names.kinds[kind] !== "car" && !inside) speed = Math.max(speed, Math.hypot(east, north));
    if (!others.has(id)) others.set(id, { samples: [], gap: NO_GAP, since: now });
    const other = others.get(id);
    other.kind = kind;
    other.inside = inside;
    const { samples } = other;
    const at = tick * TICK_MS;
    const shown = clockBefore === null ? null : now + clockBefore + drawnAt(other);
    const drawn = samples.length > 0 && shown !== null ? place(other, now, shown) : null;
    const fresh = samples.length === 0 || samples[samples.length - 1].at < at;
    if (fresh) {
      samples.push({ at, x, y, east, north, heading, stance, health });
      if (samples.length > 8) samples.shift();
    }
    // A change of the clock moves those without a new state too.
    const shows = clock === null ? null : now + clock + drawnAt(other);
    if (drawn && shows !== null && (fresh || shows !== shown)) keep(other, now, shows, drawn);
  }
  for (const id of others.keys()) if (!present.has(id)) others.delete(id);
}

// How far the cars are drawn from the newest state, in milliseconds. A driver has to see them where they are by the time
// that the server hears of its own car, or it would run into what it does not see.
let leads = -BEHIND_MS;

function lead(elapsed) {
  const goal = wheel ? Math.min(MOST_LEAD_MS, state?.age ?? 0) : -BEHIND_MS;
  // Slowly, so that the cars do not jump.
  const most = elapsed * LEAD_CHANGES;
  // The age changes with each packet. Followed at once, the cars would speed up and slow down all the time.
  const gently = ((goal - leads) * elapsed) / LEAD_SETTLES_MS;
  leads += Math.max(-most, Math.min(most, gently));
}

function drawnAt(other) {
  return names.kinds[other.kind] === "car" ? leads : -BEHIND_MS;
}

// Where another player is in a picture drawn at `now`, that shows the time `at` of the world.
function place(other, now, at) {
  const picture = between(other.samples, at);
  const { x, y, heading } = picture;
  const left = Math.exp(-(now - other.since) / FADE_MS);
  return { ...picture, x: x + other.gap.x * left, y: y + other.gap.y * left, heading: heading + other.gap.heading * left };
}

// A new state can put it elsewhere than where it was drawn. The gap between the two fades.
function keep(other, now, at, drawn) {
  const to = between(other.samples, at);
  const gap = { x: drawn.x - to.x, y: drawn.y - to.y, heading: turn(to.heading, drawn.heading) };
  // The guess used the velocity of the state before. After a crash, the newest one is 0.
  const speeds = other.samples.slice(-2).map((sample) => Math.hypot(sample.east, sample.north));
  const covers = (Math.max(...speeds) * EXTRAPOLATE_MS) / 1000;
  other.since = now;
  other.gap = Math.hypot(gap.x, gap.y) <= SNAP_M + covers ? gap : NO_GAP;
}

// From one heading to another, the short way round.
function turn(from, to) {
  return Math.atan2(Math.sin(to - from), Math.cos(to - from));
}

// The picture of an entity at a time. Its stance and health are those of the last state before that time.
function between(samples, at) {
  const newest = samples[samples.length - 1];
  if (at >= newest.at) {
    const seconds = Math.min(at - newest.at, EXTRAPOLATE_MS) / 1000;
    return { ...newest, x: newest.x + newest.east * seconds, y: newest.y + newest.north * seconds };
  }
  for (let i = samples.length - 2; i >= 0; i -= 1) {
    const a = samples[i];
    if (a.at <= at) {
      const b = samples[i + 1];
      // Who gets up does it elsewhere, and is not seen on the way.
      if (a.health === 0) return a;
      const share = (at - a.at) / (b.at - a.at);
      return {
        ...a,
        x: a.x + (b.x - a.x) * share,
        y: a.y + (b.y - a.y) * share,
        heading: a.heading + turn(a.heading, b.heading) * share,
      };
    }
  }
  return samples[0];
}

// ---- Pictures ----

// A drop whose point shows where the player looks. Drawing hundreds of shapes 60 times a second is slow without a
// graphics card: each one is drawn once per direction, then copied.
const DIRECTIONS = 48;
const sprites = new Map();

// How an entity looks. Passers-by are smaller than players, and of another color. A stance adds a mark, and running
// and confronting also take a color of their own.
function look(kind, stance, small) {
  const who = names.kinds[kind];
  const how = names.stances[stance];
  let radius = small;
  let color = colors.stranger;
  if (who === "player") [radius, color] = [small + 1, colors.other];
  if (who === "pedestrian") [radius, color] = [small * 0.8, colors.passer];
  if (who === "officer") [radius, color] = [small, colors.officer];
  let mark = "";
  if (how === "armed" || how === "firing") mark = how;
  if (how === "fleeing" || how === "hurrying") [mark, color] = ["running", colors.running];
  if (how === "confronting") [mark, color] = ["confronting", colors.confronting];
  if (how === "calling") mark = "calling";
  if (how === "searching") mark = "confronting";
  if (how === "pursuing") mark = "running";
  return { radius: Math.round(radius * 2) / 2, color, mark };
}

// How far each mark goes from the center, in radii.
const REACH = { "": 1.85, armed: 3.3, firing: 6, running: 2.9, confronting: 1.85, calling: 2.6 };

function sprite(direction, { radius, color, mark }) {
  const key = `${color} ${radius} ${mark} ${ratio} ${direction}`;
  let picture = sprites.get(key);
  if (picture) return picture;
  if (sprites.size > 2000) sprites.clear(); // after many zooms
  picture = document.createElement("canvas");
  const half = Math.ceil((radius * REACH[mark] + 3) * ratio);
  picture.width = picture.height = 2 * half;
  const target = picture.getContext("2d");
  target.translate(half, half);
  target.scale(ratio, ratio);
  target.rotate((-direction / DIRECTIONS) * 2 * Math.PI);
  target.fillStyle = color;
  target.strokeStyle = colors.ring;
  target.lineWidth = 1.5;
  target.beginPath();
  target.arc(0, 0, radius, 0.7, 2 * Math.PI - 0.7);
  target.lineTo(radius * 1.85, 0);
  target.closePath();
  target.fill();
  target.stroke();
  const line = (from, to, side, color, thickness) => {
    target.strokeStyle = color;
    target.lineWidth = thickness;
    target.beginPath();
    target.moveTo(from * radius, side * radius);
    target.lineTo(to * radius, side * radius);
    target.stroke();
  };
  if (mark === "armed" || mark === "firing") {
    // A barrel forward, edged so that it shows on any ground.
    line(0.5, 3.2, 0, colors.ring, 5);
    line(0.5, 3.1, 0, colors.ink, 2.5);
    if (mark === "firing") {
      line(3.3, 5.9, 0, colors.ink, 5);
      line(3.4, 5.8, 0, colors.flash, 3);
    }
  } else if (mark === "running") {
    // Streaks behind.
    for (const side of [-0.65, 0.65]) line(-2.8, -1.3, side, color, 2);
  } else if (mark === "confronting") {
    // Squared up: a bar across the front.
    target.strokeStyle = colors.ink;
    target.lineWidth = 2;
    target.beginPath();
    target.arc(0, 0, radius * 1.7, -1.1, 1.1);
    target.stroke();
  } else if (mark === "calling") {
    target.strokeStyle = color;
    target.lineWidth = 1.5;
    for (const far of [1.7, 2.4]) {
      target.beginPath();
      target.arc(0, 0, radius * far, 0, 2 * Math.PI);
      target.stroke();
    }
  }
  sprites.set(key, picture);
  return picture;
}

// The size of every car, in meters.
const CAR_LONG_M = 4.3;
const CAR_WIDE_M = 1.8;

// A rounded box to scale, with a lighter windshield towards the front.
function carSprite(direction, color) {
  const key = `car ${color} ${zoom} ${ratio} ${direction}`;
  let picture = sprites.get(key);
  if (picture) return picture;
  if (sprites.size > 2000) sprites.clear();
  const [long, wide] = [CAR_LONG_M * zoom, CAR_WIDE_M * zoom];
  picture = document.createElement("canvas");
  const half = Math.ceil((long / 2 + 3) * ratio);
  picture.width = picture.height = 2 * half;
  const target = picture.getContext("2d");
  target.translate(half, half);
  target.scale(ratio, ratio);
  target.rotate((-direction / DIRECTIONS) * 2 * Math.PI);
  target.fillStyle = color;
  target.beginPath();
  target.roundRect(-long / 2, -wide / 2, long, wide, wide * 0.3);
  target.fill();
  target.fillStyle = colors.windshield;
  target.beginPath();
  target.roundRect(long * 0.08, -wide * 0.38, long * 0.18, wide * 0.76, wide * 0.1);
  target.fill();
  sprites.set(key, picture);
  return picture;
}

// Where a point of the map is on the screen, and back.
function onScreen(x, y) {
  return { x: width / 2 + (x - camera.x) * zoom, y: height / 2 - (y - camera.y) * zoom };
}

function onMap(x, y) {
  return { x: camera.x + (x - width / 2) / zoom, y: camera.y - (y - height / 2) / zoom };
}

function seen({ x, y }, out = 50) {
  return x >= -out && y >= -out && x <= width + out && y <= height + out;
}

// An entity that is out: flat and faded, with no side that it looks to.
function lying(x, y, { radius, color }) {
  const at = onScreen(x, y);
  if (!seen(at)) return;
  context.beginPath();
  context.ellipse(at.x, at.y, radius * 1.4, radius * 0.7, 0, 0, 2 * Math.PI);
  context.globalAlpha = 0.4;
  context.fillStyle = color;
  context.fill();
  context.globalAlpha = 1;
}

// The health of who is hurt, as an arc around it that empties.
function hurt(x, y, radius, health) {
  const at = onScreen(x, y);
  if (health >= 100 || !seen(at)) return;
  const arc = (share, color, thickness) => {
    context.beginPath();
    context.arc(at.x, at.y, radius + 4, -Math.PI / 2, (share * 2 - 0.5) * Math.PI);
    context.strokeStyle = color;
    context.lineWidth = thickness;
    context.stroke();
  };
  arc(1, colors.edge, 2.5);
  arc(health / 100, colors.bad, 2.5);
}

// `appearance` is a color for a car.
function marker(x, y, heading, appearance) {
  const { x: sx, y: sy } = onScreen(x, y);
  if (!seen({ x: sx, y: sy }, typeof appearance === "string" ? CAR_LONG_M * zoom : 50)) return;
  const turn = Math.round((heading / (2 * Math.PI)) * DIRECTIONS);
  const direction = ((turn % DIRECTIONS) + DIRECTIONS) % DIRECTIONS;
  const picture = typeof appearance === "string" ? carSprite(direction, appearance) : sprite(direction, appearance);
  const size = picture.width / ratio;
  context.drawImage(
    picture,
    Math.round(sx * ratio - picture.width / 2) / ratio,
    Math.round(sy * ratio - picture.height / 2) / ratio,
    size,
    size,
  );
}

let lastFrame = performance.now();
let frames = 0;
let written = 0;

function frame(now) {
  const elapsed = Math.min(100, Math.max(0, now - lastFrame));
  lastFrame = now;
  frames += 1;
  const time = performance.now();

  lead(elapsed);
  driveOn(time, elapsed);
  const target = guess(time);
  const fade = Math.exp(-elapsed / FADE_MS);
  own.offsetX *= fade;
  own.offsetY *= fade;
  if (target) {
    own.x = target.x + own.offsetX;
    own.y = target.y + own.offsetY;
    // A shooter faces where it aimed, even while it walks elsewhere.
    if (wheel) own.heading = wheel.heading;
    else own.heading = names.stances[state.own[6]] === "firing" ? state.own[4] : (walking() ?? state.own[4]);
    own.seen = true;
    camera.x = own.x;
    camera.y = own.y;
  }

  drawLayer(time);
  const small = Math.max(5, Math.min(14, RADIUS_M * zoom));
  if (clock !== null) {
    // Players over passers-by, and both over cars: neither must hide them. Who is out lies under both.
    const layers = [[], [], [], []];
    // Who is in a car shows by the color of the car.
    const taken = new Set([...others.values()].map(({ inside }) => inside));
    for (const [id, other] of others) {
      if (other.inside || (wheel && wheel.id === id)) continue;
      const picture = place(other, time, time + clock + drawnAt(other));
      const who = names.kinds[other.kind];
      const above = who === "player" ? 3 : who === "car" ? 1 : 2;
      layers[picture.health === 0 ? 0 : above].push({ id, kind: other.kind, ...picture });
    }
    for (const { id, x, y, heading, kind, stance, health } of layers.flat()) {
      if (names.kinds[kind] === "car") {
        marker(x, y, heading, taken.has(id) ? colors.other : colors.car);
        continue;
      }
      const appearance = look(kind, stance, small);
      if (health === 0) {
        lying(x, y, appearance);
      } else {
        marker(x, y, heading, appearance);
        hurt(x, y, appearance.radius, health);
      }
    }
  }
  if (wheel) {
    if (Math.hypot(own.offsetX, own.offsetY) < 0.05) wheel.glides = false;
    const { x, y } = wheel.glides ? wheel : own;
    marker(x, y, own.heading, colors.own);
    hurt(x, y, small + 9, state.own[7]);
  } else if (own.seen && state && state.own) {
    context.beginPath();
    context.arc(width / 2, height / 2, small + 9, 0, 2 * Math.PI);
    context.fillStyle = colors.own;
    context.globalAlpha = 0.18;
    context.fill();
    context.globalAlpha = 1;
    const { mark } = look(state.own[5], state.own[6], small);
    const appearance = { radius: Math.round((small + 2) * 2) / 2, color: colors.own, mark };
    if (down()) {
      lying(own.x, own.y, appearance);
    } else {
      marker(own.x, own.y, own.heading, appearance);
      hurt(own.x, own.y, appearance.radius, state.own[7]);
    }
  }
  if (time - written > 250) {
    written = time;
    write(time);
  }
  requestAnimationFrame(frame);
}

function write(now) {
  while (newStates.length > 0 && now - newStates[0] > 1000) newStates.shift();
  const connected = state !== null && state.link === "connected";
  light.classList.toggle("on", connected && state.silent < 1000);
  if (connected) {
    const count = (kind) => state.others.filter((other) => names.kinds[other[7]] === kind).length;
    const [players, passers, officers, cars] = ["player", "pedestrian", "officer", "car"].map(count);
    const strangers = state.others.length - players - passers - officers - cars;
    const many = (number, word) => `${number} ${word}${number > 1 ? "s" : ""}`;
    const parts = ["Connecté"];
    if (state.own) parts.push(`santé ${state.own[7]} %`);
    if (state.delay !== null) parts.push(`délai ${state.delay} ms`);
    parts.push(many(players, "joueur"), many(passers, "passant"));
    if (officers > 0) parts.push(many(officers, "agent"));
    parts.push(many(cars, "voiture"));
    if (strangers > 0) parts.push(many(strangers, "autre"));
    parts.push(`${newStates.length} états/s`);
    // A narrow screen breaks the line between two figures, never inside one.
    line.textContent = parts.map((part) => part.replaceAll(" ", "\u00a0")).join(" · ");
  } else {
    line.textContent = "Déconnecté";
  }
  let trouble = "";
  if (state === null) {
    trouble = everConnected ? "Le programme ne répond plus. Nouvel essai…" : "";
  } else if (state.link === "replaced") {
    trouble = "Un autre appareil a pris ce personnage.";
  } else if (state.link === "version") {
    trouble = "Le serveur a une autre version. Relancez tout.";
  } else if (state.link === "full") {
    trouble = "Le serveur est plein. Nouvel essai…";
  } else if (state.link === "connecting") {
    trouble = everConnected ? "Connexion perdue. Nouvel essai…" : "Connexion au serveur…";
  } else if (state.silent >= 1000) {
    trouble = "Le monde ne répond pas. Patientez…";
  } else if (down()) {
    trouble = "Vous êtes à terre. Retour dans quelques secondes…";
  }
  message.textContent = trouble;
  notice.hidden = trouble === "";
  take.hidden = !(state && state.link === "replaced");
}

function fit() {
  ratio = devicePixelRatio || 1;
  width = innerWidth;
  height = innerHeight;
  canvas.width = Math.round(width * ratio);
  canvas.height = Math.round(height * ratio);
  context.setTransform(ratio, 0, 0, ratio, 0, 0);
  layer.zoom = 0;
}

function theme() {
  const style = getComputedStyle(document.documentElement);
  for (const name of ["water", "ground", "building", "edge", "own", "other", "passer", "stranger", "car", "windshield", "running", "confronting", "officer", "ring", "ink", "flash", "bad"]) {
    colors[name] = style.getPropertyValue(`--${name}`).trim();
  }
  sprites.clear();
  layer.zoom = 0;
}

addEventListener("resize", fit);
matchMedia("(prefers-color-scheme: dark)").addEventListener("change", theme);

// For the tools that drive the page.
window.probe = () => ({
  own: own.seen ? { x: own.x, y: own.y } : null,
  server: state && state.own ? { x: state.own[0], y: state.own[1] } : null,
  health: state && state.own ? state.own[7] : null,
  stance: state && state.own ? (names.stances[state.own[6]] ?? null) : null,
  others: others.size,
  aboard: aboard(),
  placed: wheel ? wheel.placed : null,
  goes: wheel ? wheel.speed : null,
  heading: own.heading,
  car: nearest(),
  frames,
  zoom,
  speed,
});

theme();
fit();
Promise.all([loadMap(), loadNames()]).catch(() => {
  message.textContent = "La carte ne se charge pas. Rechargez la page.";
  notice.hidden = false;
});
connect();
requestAnimationFrame(frame);
