// The circle: chalk on cloth. Everything here is geometry on an 800 by 800 board with its centre at 0, 0.
import { classOf, FORMATS, iconOf } from './formats.js';

const $ = (id) => document.getElementById(id);
const HALF = 400, HEART = 150, NODE = 21;
export const still = matchMedia('(prefers-reduced-motion: reduce)');

/** The point at `turn` (0 is the top, 1 a full circle) of a circle of radius `r`. */
export const at = (r, turn) => [r * Math.sin(turn * 2 * Math.PI), -r * Math.cos(turn * 2 * Math.PI)];

/** The same numbers for the same seed, so a file always gets the same figure. */
function random(seed) {
  return () => {
    seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 2 ** 32;
  };
}

// The grain is made once and used as a mask. An SVG noise filter looks the same, but is worked out again on every frame.
{
  const S = 256, canvas = Object.assign(document.createElement('canvas'), { width: S, height: S });
  const pen = canvas.getContext('2d'), image = pen.createImageData(S, S);
  const raw = Float32Array.from({ length: S * S }, random(4)), px = (x, y) => raw[(y + S) % S * S + (x + S) % S];
  for (let y = 0; y < S; y++) {
    for (let x = 0; x < S; x++) {
      const near = px(x + 1, y) + px(x - 1, y) + px(x, y + 1) + px(x, y - 1);
      image.data[(y * S + x) * 4 + 3] = 255 * Math.min(1, Math.max(.05, 3.4 * (px(x, y) * .4 + near * .15) - .85));
    }
  }
  pen.putImageData(image, 0, 0);
  document.documentElement.style.setProperty('--grain', `url(${canvas.toDataURL()})`);
}

// A stroke is a curve, its length and its width. The width never holds still, and a loose stroke lands heavy and thins out.
const next = random(9);
function trace(curve, length, wide, { t0 = 0, t1 = 1, loose = false } = {}) {
  const long = length * (t1 - t0), n = Math.max(4, Math.round(long / Math.min(9, 1 + length / 18)));
  const f = [next() * 6, next() * 6, next() * 6];
  const waves = (size) => 2 * Math.PI * Math.round(long / size); // whole waves, so a ring meets itself
  return Array.from({ length: n + 1 }, (_, i) => {
    const u = i / n, t = t0 + (t1 - t0) * u, [x, y] = curve(t), [x1, y1] = curve(t + 1e-3), l = Math.hypot(x1 - x, y1 - y) || 1;
    const shake = 1 + .16 * Math.sin(waves(295) * u + f[0]) + .1 * Math.sin(waves(107) * u + f[1]) + .05 * Math.sin(waves(31) * u + f[2]);
    const w = wide * shake * (loose ? Math.min(1, .5 + u * 9) * (1 - .6 * u ** 2.2) : 1);
    return { x, y, w, nx: (y1 - y) / l * w / 2, ny: (x1 - x) / l * w / 2 };
  });
}

/** A stroke as the outline of an SVG path. */
export function chalk(...stroke) {
  const a = [], b = [], xy = (x, y) => `${x.toFixed(1)} ${y.toFixed(1)}`;
  for (const { x, y, nx, ny } of trace(...stroke)) { a.push(xy(x - nx, y + ny)); b.unshift(xy(x + nx, y - ny)); }
  return `M${[...a, ...b].join('L')}Z`;
}
const between = (a, b) => [(t) => [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t], Math.hypot(b[0] - a[0], b[1] - a[1])];
export const round = (r, [x, y] = [0, 0], from = 0) => [(t) => {
  const p = at(r * (1 + .004 * Math.sin(t * 12.566 + from * 9)), t + from);
  return [p[0] + x, p[1] + y];
}, 2 * Math.PI * r];
function dashed(curve, length, wide, on, off) {
  const n = Math.round(length / (on + off));
  return Array.from({ length: n }, (_, i) => [curve, length, wide, { t0: i / n, t1: (i + on / (on + off)) / n }]);
}
const outline = (strokes) => strokes.map((stroke) => chalk(...stroke)).join('');

// What never changes: the seam of the header, the outer ring and the band around the figure.
$('seam').setAttribute('d', outline(dashed((t) => [3000 * t, 4 + .7 * Math.sin(t * 40)], 3000, 2.6, 12, 8)));
$('ring').setAttribute('d', outline([[...round(388), 13], ...dashed(...round(371), 3, 11, 7)]));
$('band').setAttribute('d', outline([
  [...round(274), 3.5], [...round(247), 4.5], [...round(HEART), 5],
  ...Array.from({ length: 120 }, (_, i) => [...between(at(253, i / 120), at(268, (i + .8) / 120)), 2.6]),
]));

// The star of a figure: points, step of its line, step of the dashed line. A class has one, and so has every format.
export const STAR = { image: [6, 2, 1], audio: [5, 2, 0], data: [8, 3, 2], document: [7, 2, 3], font: [5, 1, 2] };
const STARS = [[5, 2, 1], [7, 3, 0], [9, 4, 0], [6, 2, 0], [8, 3, 0], [10, 3, 0], [7, 2, 1], [9, 2, 0], [12, 5, 0], [8, 2, 1], [10, 4, 0],
  [9, 3, 1], [11, 3, 0], [11, 4, 0], [8, 2, 3], [12, 4, 1], [7, 3, 2], [9, 4, 1], [10, 2, 0], [11, 5, 0], [6, 2, 1]];
export const starOf = (format) => STARS[Object.keys(FORMATS[classOf(format)]).indexOf(format) % STARS.length];

// The figure is drawn the way a hand would do it, one line after another. Every piece of a line knows its turn,
// and a frame only adds the pieces that are due, so it costs the same however much is already there.
const board = $('figure'), ghost = $('ghost'), pen = board.getContext('2d');
let pieces = [], drawn = 0, cut, ink, frame, shown, dyed = 0;

function brush() {
  const css = getComputedStyle(document.body), color = pen.createRadialGradient(0, 0, 0, 0, 0, HALF);
  color.addColorStop(Math.max(0, dyed * 1.2 - .2), css.getPropertyValue('--dye').trim());
  color.addColorStop(Math.min(1, dyed * 1.2), css.getPropertyValue('--ink').trim());
  return color;
}

/** Gives what is drawn the colours of now. */
export function tint() {
  pen.globalCompositeOperation = 'source-in';
  pen.fillStyle = ink = brush();
  pen.fillRect(-HALF, -HALF, 2 * HALF, 2 * HALF);
  pen.globalCompositeOperation = 'source-over';
}

function lay(turn) {
  const from = drawn;
  while (drawn < pieces.length && pieces[drawn].turn <= turn) drawn++;
  const due = pieces.slice(from, drawn);
  pen.strokeStyle = ink;
  for (const over of [false, true]) {
    pen.save();
    if (!over) pen.clip(cut, 'evenodd');
    for (const { a, b } of due.filter((piece) => piece.over === over)) {
      const stroke = (width, alpha, cap) => {
        Object.assign(pen, { lineWidth: width, globalAlpha: alpha, lineCap: cap });
        pen.beginPath(); pen.moveTo(a.x, a.y); pen.lineTo(b.x, b.y); pen.stroke();
      };
      stroke(b.w + 5, .13, 'butt'); // the dust
      stroke(b.w, 1, 'round');
    }
    pen.restore();
  }
}

function fit() {
  const side = Math.round(board.clientWidth * devicePixelRatio * 1.26); // 1.26: the ring is scaled up while there is no file
  if (!side || side === board.width) return;
  board.width = board.height = ghost.width = ghost.height = side;
  pen.setTransform(side / HALF / 2, 0, 0, side / HALF / 2, side / 2, side / 2);
  if (!cut) return;
  const turn = pieces[drawn - 1]?.turn ?? 0;
  drawn = 0;
  lay(turn);
}
new ResizeObserver(fit).observe(board);
fit();

/** Draws a figure in `pace` ms, up to `until` of it, with the icons of `formats` at its points. */
export function draw({ star: [n, step, second], seed, formats, pace = 1700, until = 1 }) {
  const id = JSON.stringify([n, step, second, seed, formats, until]);
  if (id === shown) return;
  shown = id;
  const rnd = random(seed), pick = (k) => Math.floor(rnd() * k), each = Array.from({ length: n }, (_, i) => i);
  const nodes = each.map((i) => at(224, i / n)), all = [];
  const hidden = (p) => Math.hypot(p.x, p.y) < HEART || nodes.some(([x, y]) => Math.hypot(p.x - x, p.y - y) < NODE);
  const add = (strokes, from, to, over = false) => {
    const seen = strokes.flatMap((stroke) => trace(...stroke).map((b, i, points) => ({ a: points[i - 1], b, over })).slice(1))
      .filter(({ a, b }) => over || !hidden(a) || !hidden(b));
    seen.forEach((piece, i) => all.push({ ...piece, turn: from + (to - from) * i / seen.length }));
  };
  const chord = (i, by) => between(at(226, i / n), at(226, (i + by) / n));

  // A star is one line that never lifts, or a few when its points do not all connect.
  const order = [];
  for (let s = 0; order.length < n; s++) for (let i = s; !order.includes(i); i = (i + step) % n) order.push(i);
  const arrives = (i) => .62 * order.indexOf(i) / n;
  add(order.map((i) => [...chord(i, step), 7.5, { loose: true }]), 0, .62);
  each.forEach((i) => add([[...round(NODE, nodes[i], rnd()), 3.6]], arrives(i), arrives(i) + .16, true));
  if (second) add(each.flatMap((i) => dashed(...chord(i, second), 3, 8, 7)), .3, .85);
  const kind = pick(3), lobes = n * (1 + pick(3));
  if (kind === 1) add([[(t) => at(186 + 14 * Math.sin(t * lobes * 2 * Math.PI), t), 1400, 3]], .35, .95);
  if (kind === 2) add(dashed(...round(176), 2.8, 5, 8), .35, .95);
  const spokes = n * (2 + pick(3)), long = 9 + pick(14);
  add(Array.from({ length: spokes }, (_, i) => [...between(at(156, i / spokes), at(156 + (i % 2 ? long : long / 2), i / spokes)), 3]), .5, 1);
  add(Array.from({ length: pick(n) + 1 }, (_, i) => [...round(5 + pick(4), at(212, (i + .5) / n)), 2.6]), .75, 1, true);

  cancelAnimationFrame(frame);
  const old = ghost.getContext('2d');
  old.clearRect(0, 0, ghost.width, ghost.height);
  old.drawImage(board, 0, 0);
  pen.clearRect(-HALF, -HALF, 2 * HALF, 2 * HALF);
  ink = brush();
  pieces = all.filter((piece) => piece.turn <= until).sort((a, b) => a.turn - b.turn);
  drawn = 0;
  cut = new Path2D(); // Lines stop at the centre and at the small circles.
  cut.rect(-HALF, -HALF, 2 * HALF, 2 * HALF);
  for (const [x, y, r] of [[0, 0, HEART + 2], ...nodes.map((node) => [...node, NODE])]) { cut.moveTo(x + r, y); cut.arc(x, y, r, 0, 7); }
  $('marks').innerHTML = each.filter((i) => arrives(i) <= until).map((i) => `<path pathLength="1" style="--k:${arrives(i).toFixed(3)}" d="${iconOf(formats[i % formats.length])}" transform="translate(${nodes[i].map((v) => (v - 12).toFixed(1)).join(' ')})"/>`).join('');

  const { body } = document;
  body.style.setProperty('--pace', `${pace}ms`);
  body.classList.remove('draw'); void body.offsetWidth; body.classList.add('draw'); // starts its animations again
  const begun = performance.now();
  (function step(now) {
    const t = still.matches ? 1 : Math.min(1, Math.max(0, (now - begun) / pace));
    lay(t);
    if (t < 1) frame = requestAnimationFrame(step);
  })(begun);
}

/** Runs the colour of the class from the centre out through the chalk (1), or back (0). */
const stops = document.querySelectorAll('#dye stop');
let dyeing;
export function dye(to) {
  cancelAnimationFrame(dyeing);
  const from = dyed, begun = performance.now();
  if (from === to) return;
  dyeing = requestAnimationFrame(function step(now) {
    const t = still.matches ? 1 : Math.min(1, Math.max(0, (now - begun) / 900));
    dyed = from + (to - from) * (1 - (1 - t) ** 3);
    stops[0].setAttribute('offset', Math.max(0, dyed * 1.2 - .2));
    stops[1].setAttribute('offset', Math.min(1, dyed * 1.2));
    tint();
    if (t < 1) dyeing = requestAnimationFrame(step);
  });
}

let angle = 0;
/** Turns the opening of the outer ring to `to` degrees, the short way round. */
export const aim = (to) => $('outer').style.setProperty('--at', `${angle += ((to - angle) % 360 + 540) % 360 - 180}deg`);
/** Makes the opening `width` degrees wide: 0 closes the ring, 360 leaves nothing of it. */
export const gape = (width) => $('outer').style.setProperty('--w', `${width}deg`);
