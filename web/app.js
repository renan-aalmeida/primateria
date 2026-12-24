import { aim, at, chalk, draw, dye, gape, round, starOf, STAR, still, tint } from './circle.js';
import { classOf, FORMATS, iconOf } from './formats.js';

const $ = (id) => document.getElementById(id);
const { body, documentElement: root } = document;
const wait = (ms) => new Promise((done) => setTimeout(done, still.matches ? 0 : ms));

const EXTENSIONS = { jpeg: 'jpg', markdown: 'md', text: 'txt', vorbis: 'ogg' };
const ext = (format) => `.${EXTENSIONS[format] ?? format}`;
const PREVIEW = ['png', 'jpeg', 'webp', 'gif', 'bmp', 'ico', 'svg']; // what an <img> can show
const icon = (d) => `<svg class="icon" viewBox="0 0 24 24" aria-hidden="true"><path d="${d}"/></svg>`;
/** An element with `html` of this page's own, then `text`, which may come from the visitor's file. */
function make(tag, html = '', text = '') {
  const element = document.createElement(tag);
  element.innerHTML = html;
  element.append(text);
  return element;
}

function size(bytes) {
  if (bytes < 1e3) return `${bytes} bytes`;
  return bytes < 1e6 ? `${(bytes / 1e3).toFixed(1)} KB` : `${(bytes / 1e6).toFixed(1)} MB`;
}
const time = (ms) => (ms < 1e3 ? `${Math.ceil(ms)} ms` : `${(ms / 1e3).toFixed(1)} s`);
function versus(bytes) {
  const change = Math.round((bytes / file.size - 1) * 100);
  if (!change) return 'the same as now';
  if (change < 0) return `${-change}% smaller`;
  return change < 200 ? `${change}% larger` : `${Math.round(bytes / file.size)} times larger`;
}

// Theme. The first one is set in the head, before anything shows.
const SUN = 'M12 8a4 4 0 1 0 .01 0M12 2.5v2M12 19.5v2M2.5 12h2M19.5 12h2M5.3 5.3l1.4 1.4M17.3 17.3l1.4 1.4M5.3 18.7l1.4-1.4M17.3 6.7l1.4-1.4';
const MOON = 'M19.5 14.5A8 8 0 0 1 9.5 4.5a8 8 0 1 0 10 10z';
function paint(theme) {
  const other = theme === 'dark' ? 'light' : 'dark';
  root.dataset.theme = theme;
  $('theme').innerHTML = icon(other === 'light' ? SUN : MOON);
  $('theme').ariaLabel = $('theme').title = `Switch to ${other} mode`;
  $('theme').onclick = () => {
    try { localStorage.theme = other; } catch { /* storage is blocked: the choice lasts until the page closes */ }
    paint(other);
    tint();
  };
}
paint(root.dataset.theme);

// The file and what is being done with it. Answers to an older job are dropped.
let worker, reading, file, from, url;
let job = 0, closing;
// The page around it: one item per format, the one chosen, the figure to go back to and the line that goes with it.
let items = [], chosen, rest, seed, summary, stopCheck, leaving;

function start() {
  worker?.terminate();
  worker = new Worker('worker.js', { type: 'module' });
  worker.onmessage = ({ data }) => data.job === job && answer(data);
  worker.onerror = () => explain('load');
}

function read(chosenFile) {
  if (!chosenFile) return;
  reading = chosenFile;
  $('line').textContent = 'Reading the file.';
  worker.postMessage({ job: ++job, file: reading });
}

function answer(data) {
  if (data.error) return explain(data.error);
  if (data.output) return finish(data);
  const kind = classOf(data.from);
  if (kind) return offer(kind, data);
  begin(body.dataset.class);
  trouble(/\.hei[cf]$/i.test(reading.name)
    ? 'HEIC photos are off in this page, because their codec is patented. The library reads them with the heic feature.'
    : /\.avif$/i.test(reading.name)
    ? 'AVIF images are off in this page, because some companies claim patents on their codec. The library reads them with the avif feature.'
    : 'Primateria does not know this kind of file.');
}

function explain(error) {
  if (error === 'load') return trouble('The converter did not load. Reload the page to try again.');
  const [, message] = /^primateria:\w+: (.*)/s.exec(error) ?? [];
  // Anything else is a failure of the module itself, which cannot be used after one.
  if (!message) start();
  trouble(message ? `Not converted: ${message}.` : 'The browser could not finish this file. It may be too large.');
}

async function trouble(message) {
  const mine = job;
  await closing;
  if (mine !== job) return;
  if (body.dataset.state === 'busy') { body.dataset.state = 'open'; gape(100); }
  $('after').textContent = '';
  $('title').textContent = 'That did not work';
  $('line').textContent = summary = message;
}

// 1. Before there is a file, the middle goes through what it takes.
const HELLO = [$('title').textContent, $('line').textContent];
const KINDS = Object.keys(STAR), WORD = { image: 'a photo', audio: 'a song', data: 'a config', document: 'a report', font: 'a font' };
let cycle;
function idle(kind) {
  body.dataset.class = kind;
  $('word').textContent = WORD[kind];
  draw({ star: STAR[kind], seed: 11 + KINDS.indexOf(kind), formats: Object.keys(FORMATS[kind]).filter((format) => !['heic', 'avif'].includes(format)) });
}
const busyWith = (id) => $(id).matches(':hover') || $(id).querySelector(':focus-visible');

function begin(kind) {
  job++;
  stopCheck?.();
  clearTimeout(leaving);
  clearInterval(cycle);
  URL.revokeObjectURL(url);
  URL.revokeObjectURL($('thumb').src);
  items = [];
  body.dataset.state = 'idle';
  body.classList.remove('wont');
  $('held').hidden = $('again').hidden = true;
  $('call').hidden = $('samples').hidden = false;
  $('labels').replaceChildren();
  $('why').replaceChildren();
  [$('title').textContent, $('line').textContent] = HELLO;
  dye(0);
  gape(360);
  idle(kind);
  let turn = KINDS.indexOf(kind);
  const last = turn + 3 * KINDS.length;
  cycle = setInterval(() => {
    if (document.hidden || still.matches || busyWith('heart') || busyWith('samples')) return;
    if (++turn > last) return clearInterval(cycle);
    idle(KINDS[turn % KINDS.length]);
  }, 3800);
}

// 2. With a file, its formats stand around the circle.
async function offer(kind, { from: format, targets }) {
  const mine = job, head = new Uint8Array(await reading.slice(0, 65536).arrayBuffer());
  if (mine !== job) return;
  clearInterval(cycle);
  stopCheck?.();
  URL.revokeObjectURL($('thumb').src);
  file = reading;
  from = format;
  seed = head.reduce((hash, byte) => Math.imul(hash ^ byte, 16777619), 2166136261); // FNV-1a

  body.dataset.class = kind;
  body.dataset.state = 'open';
  body.classList.remove('wont');
  dye(0);
  draw(rest = { star: STAR[kind], seed, formats: [from] });
  aim(0);
  gape(40);

  $('call').hidden = $('samples').hidden = $('download').hidden = true;
  $('held').hidden = $('again').hidden = false;
  $('name').textContent = file.name;
  $('before').textContent = size(file.size);
  $('after').textContent = '';
  const seen = PREVIEW.includes(from);
  $('thumb').hidden = !seen;
  $('sort').innerHTML = seen ? '' : icon(iconOf(from));
  if (seen) $('thumb').src = URL.createObjectURL(file);
  $('title').textContent = 'Pick what it becomes';
  $('line').textContent = summary = 'Checking which formats can hold it.';
  $('why').replaceChildren();

  // The formats of its own class first. Few documents are only tables, so data is not offered for them.
  const order = [kind, ...KINDS.filter((other) => other !== kind && !(kind === 'document' && other === 'data'))].flatMap((each) => Object.keys(FORMATS[each]));
  const offered = order.filter((to) => to !== from && targets.includes(to));
  items = offered.map((to, i) => label(to, i / offered.length, i));
  $('labels').replaceChildren(...items.map((item) => item.li));
  stopCheck = check(offered);
}

function label(format, turn, i) {
  const li = make('li', `<button type="button">${icon(iconOf(format))}<b>${ext(format)}</b></button>`), button = li.firstChild;
  const item = { format, li, button, turn }, [x, y] = at(40.3, turn);
  li.style.cssText = `--x:${x.toFixed(2)};--y:${y.toFixed(2)};--i:${i}`;
  button.onpointerenter = (event) => { if (event.pointerType !== 'touch') point(item); };
  button.onfocus = () => { if (button.matches(':focus-visible')) point(item); };
  button.onpointerleave = button.onblur = leave;
  button.onclick = () => (item.why ? point(item) : convert(item));
  return item;
}

/** The figure of a format. For one that cannot hold the file, it is never finished. */
const figure = ({ format, why }) => ({
  star: starOf(format),
  seed: seed ^ (format.length * 7919 + format.charCodeAt(0) * 104729 + format.charCodeAt(1)),
  formats: [format],
  pace: 850,
  until: why ? .42 : 1,
});

function point(item) {
  clearTimeout(leaving);
  if (item.why) $('line').textContent = `${ext(item.format)} ${item.why}.`;
  else if (item.size !== undefined) $('line').textContent = `As ${ext(item.format)} it would be ${size(item.size)}, ${versus(item.size)}.`;
  light(item.why);
  if (body.dataset.state === 'busy') return;
  body.classList.toggle('wont', !!item.why);
  draw(figure(item));
  if (body.dataset.state === 'open') { aim(item.turn * 360); gape(item.why ? 100 : 40); }
}

function leave() {
  clearTimeout(leaving);
  leaving = setTimeout(() => {
    $('line').textContent = summary;
    light();
    if (body.dataset.state === 'busy') return;
    body.classList.remove('wont');
    draw({ ...rest, pace: 850 });
    if (body.dataset.state === 'open') gape(40);
  }, 220);
}

// Tries every format in a second worker, so the page knows what fails before anyone picks it.
// shortcut: stops after 8 s of work, so a very large file leaves some formats untried; the icon formats, which
// refuse most photos, go first. A check in the library that skips the encoding would lift this.
function check(offered) {
  const checker = new Worker('worker.js', { type: 'module' }), end = performance.now() + 8000;
  const icons = (format) => /^ic(o|ns)$/.test(format), queue = [...offered].sort((a, b) => icons(b) - icons(a));
  let to;
  const next = () => {
    to = performance.now() < end ? queue.shift() : undefined;
    if (to) return checker.postMessage({ file, from, to });
    checker.terminate();
    judge(true);
  };
  checker.onmessage = ({ data }) => {
    const item = items.find(({ format }) => format === to);
    if (data.output) item.size = data.output.length;
    else item.why = reason(data.error);
    if (!data.output && !item.why) queue.length = 0; // the module itself failed
    item.li.classList.toggle('bad', !!item.why);
    if (item.why) item.button.ariaDisabled = 'true';
    judge(false);
    next();
  };
  next();
  return () => checker.terminate();
}

/** The library's message as the end of a sentence that starts with the format, or nothing if it is not one of its messages. */
const reason = (error) => /^primateria:\w+: (?:conversion would lose data: \w+: )?(.*)/s.exec(error)?.[1]
  .replace(/^the top level must be /, 'needs ')
  .replace(/^a list of/, 'needs a list of')
  .replace(/^unsupported feature: \w+: /, 'cannot take this file: ')
  .replace(/^corrupt data: \w+: /, 'cannot be made, because the file is damaged: ')
  .replace(/^(?!needs |cannot )/, 'cannot hold ');

// The page says it the way the circle does: closed for what works, open for what does not.
const SIGN = [chalk(...round(12), 3.2), chalk(...round(12), 3.2, { t0: .13, t1: .87 })]
  .map((d) => `<svg class="sign" viewBox="-16 -16 32 32" aria-hidden="true"><path d="${d}"/></svg>`);
const formats = (n) => `<b>${n} format${n === 1 ? '' : 's'}</b>`;

function judge(done) {
  const bad = items.filter((item) => item.why), good = items.filter((item) => item.size !== undefined);
  $('why').replaceChildren(...(good.length ? [make('p', `${SIGN[0]}<span>${formats(good.length)} can hold this file</span>`)] : []));
  if (bad.length) {
    const list = make('ul');
    for (const [why, group] of Map.groupBy(bad, (item) => item.why)) {
      const li = make('li', `<span>${group.map(({ format }) => `<b>${icon(iconOf(format))}${ext(format)}</b>`).join(' ')}</span>`);
      li.append(make('span', '', why.replace(/ whose columns are .*/, '')));
      li.why = why;
      list.append(li);
    }
    $('why').append(make('p', `${SIGN[1]}<span>${formats(bad.length)} cannot, so the circle stays open</span>`), list);
  }
  if (!done || body.dataset.state !== 'open') return;
  if (bad.length === items.length) return trouble('No format can hold this file.');
  $('line').textContent = summary = good.length + bad.length < items.length
    ? 'This file is too big to try every format up front, so another one may still refuse it.'
    : 'Choose a format, and its circle closes around your file.';
}
const light = (why) => $('why').querySelectorAll('li').forEach((li) => li.classList.toggle('on', li.why === why));

// 3. The circle closes, and the colour of the class runs through it.
function convert(item) {
  clearTimeout(leaving);
  chosen = item;
  for (const { button } of items) button.ariaPressed = String(button === chosen.button);
  body.dataset.state = 'busy';
  body.classList.remove('wont');
  dye(0);
  draw(rest = figure(item));
  aim(item.turn * 360);
  gape(0);
  $('download').hidden = true;
  $('after').textContent = `turning into ${ext(item.format)}`;
  closing = wait(620);
  worker.postMessage({ job: ++job, file, from, to: item.format });
}

async function finish({ to, output, ms }) {
  const mine = job;
  await closing;
  if (mine !== job) return;
  const name = file.name.replace(/\.[^.]*$/, '') + ext(to);
  URL.revokeObjectURL(url);
  url = URL.createObjectURL(new Blob([output]));
  Object.assign($('download'), { href: url, download: name, hidden: false });
  dye(1);
  body.dataset.state = 'done';
  $('after').textContent = `now ${ext(to)}, ${size(output.length)}`;
  $('title').textContent = `Your ${ext(to)} is ready`;
  $('line').textContent = summary = `${name} took ${time(ms)}. Pick another format to turn the same file again.`;
}

// Ways in.
$('file').onclick = () => { $('file').value = ''; }; // The same file can be chosen twice.
$('file').onchange = () => read($('file').files[0]);
$('again').firstChild.onclick = () => { begin(body.dataset.class); $('file').focus(); scrollTo(0, 0); };
// Anywhere on the page: a file dropped beside the circle would replace the page.
ondragover = (event) => { event.preventDefault(); body.classList.add('over'); };
ondragleave = (event) => { if (!event.relatedTarget) body.classList.remove('over'); };
ondrop = (event) => {
  event.preventDefault();
  body.classList.remove('over');
  read(event.dataTransfer.files[0]);
};

const SAMPLES = {
  image: ['jpeg', sunset],
  audio: ['mp3', () => sample('song.mp3')],
  data: ['yaml', () => sample('compose.yaml')],
  document: ['docx', () => sample('report.docx')],
};
for (const button of $('samples').querySelectorAll('button')) {
  const kind = button.dataset.sample, [format, get] = SAMPLES[kind];
  button.prepend(make('span', icon(iconOf(format))).firstChild);
  button.onpointerenter = () => idle(kind);
  button.onfocus = () => { if (button.matches(':focus-visible')) idle(kind); };
  button.onclick = async () => {
    try { read(await get()); } catch { trouble('The example did not load. Choose a file of your own.'); }
  };
}
async function sample(name) {
  const response = await fetch(`samples/${name}`);
  if (!response.ok) throw new Error(response.statusText);
  return new File([await response.blob()], name);
}
async function sunset() {
  const canvas = new OffscreenCanvas(1500, 1000), pen = canvas.getContext('2d'), sky = pen.createLinearGradient(0, 0, 0, 1000);
  [[0, '#1c2f6b'], [.4, '#b5487a'], [.62, '#ff9a55'], [.75, '#ffd98a']].forEach((stop) => sky.addColorStop(...stop));
  pen.fillStyle = sky;
  pen.fillRect(0, 0, 1500, 1000);
  pen.fillStyle = '#fff3c9';
  pen.beginPath(); pen.arc(1010, 560, 74, 0, 7); pen.fill();
  [['#7a3b6e', 640, 120, 170], ['#4a2a5e', 740, 95, 120], ['#24193f', 850, 70, 90]].forEach(([color, base, height, step], n) => {
    pen.fillStyle = color;
    pen.beginPath(); pen.moveTo(0, 1000);
    for (let x = 0; x <= 1500 + step; x += step) pen.lineTo(x, base - height * (.5 + .5 * Math.sin(x * 1.7 + n * 2)) * (1 + (x / step % 3) / 3));
    pen.lineTo(1500, 1000); pen.fill();
  });
  return new File([await canvas.convertToBlob({ type: 'image/jpeg', quality: .92 })], 'sunset.jpg');
}

// Around the circle there is room for the formats on a wide screen only. On a narrow one they go below it.
const wide = matchMedia('(min-width: 56.01rem)');
(wide.onchange = () => $(wide.matches ? 'circle' : 'altar').append($('labels')))();

start();
begin('image');
