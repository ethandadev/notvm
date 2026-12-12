const calm = matchMedia('(prefers-reduced-motion: reduce)').matches;
const $ = (s, root = document) => root.querySelector(s);
const $$ = (s, root = document) => [...root.querySelectorAll(s)];
const ease = (from, to, k) => from + (to - from) * k;

// The pointer, in window coordinates. It starts off to one side.
const pointer = { x: innerWidth * 0.7, y: innerHeight * 0.3 };
addEventListener('pointermove', (e) => { pointer.x = e.clientX; pointer.y = e.clientY; }, { passive: true });

// Colour that drifts behind the hero and the last panel, and leans toward the pointer.
// Drawn very small and stretched, which makes it soft without an expensive blur.
const auroras = $$('.aurora').map((canvas) => ({
  canvas, pen: canvas.getContext('2d'), strong: 'strong' in canvas.dataset, x: 0.7, y: 0.3, visible: false,
}));
const colours = ['154,91,255', '255,122,89', '47,155,255', '255,95,162'];
function paint(a, t) {
  const box = a.canvas.getBoundingClientRect();
  const w = Math.max(1, Math.round(box.width / 12)), h = Math.max(1, Math.round(box.height / 12));
  if (a.canvas.width !== w || a.canvas.height !== h) { a.canvas.width = w; a.canvas.height = h; }
  a.x = ease(a.x, (pointer.x - box.left) / box.width, 0.04);
  a.y = ease(a.y, (pointer.y - box.top) / box.height, 0.04);
  a.pen.clearRect(0, 0, w, h);
  colours.forEach((colour, i) => {
    const follow = i === 0;
    const x = (follow ? a.x : 0.5 + 0.42 * Math.sin(t * (0.11 + i * 0.03) + i * 2)) * w;
    const y = (follow ? a.y : 0.32 + 0.24 * Math.cos(t * (0.13 + i * 0.02) + i)) * h;
    const r = Math.max(w, h) * (follow ? 0.3 : 0.38);
    const glow = a.pen.createRadialGradient(x, y, 0, x, y, r);
    glow.addColorStop(0, `rgba(${colour},${a.strong ? 0.85 : 0.5})`);
    glow.addColorStop(1, `rgba(${colour},0)`);
    a.pen.fillStyle = glow;
    a.pen.fillRect(0, 0, w, h);
  });
}

// The laptop leans toward the pointer and stands up straighter as you scroll to it.
const laptop = $('.laptop'), screen = $('.screen');
const tilt = { x: 0, y: 0 };
function lean() {
  const box = screen.getBoundingClientRect();
  if (box.bottom < 0 || box.top > innerHeight) return;
  const dx = (pointer.x - (box.left + box.width / 2)) / innerWidth;
  const dy = (pointer.y - (box.top + box.height / 2)) / innerHeight;
  const near = Math.min(1, Math.max(0, (innerHeight - box.top) / (innerHeight * 0.85)));
  tilt.x = ease(tilt.x, -dy * 7 + (1 - near) * 22, 0.08);
  tilt.y = ease(tilt.y, dx * 11, 0.08);
  laptop.style.transform = `rotateX(${tilt.x}deg) rotateY(${tilt.y}deg) scale(${0.9 + near * 0.1})`;
  screen.style.setProperty('--gx', `${pointer.x - box.left}px`);
  screen.style.setProperty('--gy', `${pointer.y - box.top}px`);
}

// The lens: a wobbling drop that follows the pointer and shows what is underneath.
const lens = $('.lens'), truth = $('.truth'), flip = $('.flip');
const drop = { x: 0, y: 0, r: 0, inside: false, everything: false, tx: 0, ty: 0 };
function aim(e) {
  const box = lens.getBoundingClientRect();
  drop.tx = e.clientX - box.left;
  drop.ty = e.clientY - box.top;
  if (!drop.inside && drop.r < 2) { drop.x = drop.tx; drop.y = drop.ty; }
  drop.inside = true;
}
lens.addEventListener('pointermove', aim);
lens.addEventListener('pointerdown', aim);
lens.addEventListener('pointerleave', () => { drop.inside = false; });
lens.addEventListener('pointercancel', () => { drop.inside = false; });
flip.addEventListener('click', () => {
  drop.everything = !drop.everything;
  flip.setAttribute('aria-pressed', drop.everything);
  flip.textContent = drop.everything ? 'Put the disguise back on' : 'Show everything underneath';
  truth.setAttribute('aria-hidden', !drop.everything);
  $('.machine').setAttribute('aria-hidden', drop.everything);
  if (calm) truth.style.clipPath = drop.everything ? 'none' : '';
  else if (!drop.inside) { drop.x = drop.tx = lens.clientWidth / 2; drop.y = drop.ty = lens.clientHeight / 2; }
});
function ripple(t) {
  const full = Math.hypot(lens.clientWidth, lens.clientHeight) * 1.1;
  const target = drop.everything ? full : drop.inside ? Math.min(175, lens.clientWidth * 0.3) : 0;
  const vx = drop.tx - drop.x, vy = drop.ty - drop.y;
  drop.x += vx * 0.16;
  drop.y += vy * 0.16;
  drop.r = ease(drop.r, target, 0.11);
  if (drop.r < 1) { truth.style.clipPath = 'circle(0 at 50% 50%)'; return; }
  const speed = Math.min(0.35, Math.hypot(vx, vy) / 300), heading = Math.atan2(vy, vx);
  const points = [];
  for (let i = 0; i < 48; i++) {
    const a = (i / 48) * Math.PI * 2;
    const wobble = 1 + 0.05 * Math.sin(3 * a + t * 3) + 0.035 * Math.sin(5 * a - t * 4) + speed * Math.cos(2 * (a - heading));
    points.push(`${drop.x + Math.cos(a) * drop.r * wobble}px ${drop.y + Math.sin(a) * drop.r * wobble}px`);
  }
  truth.style.clipPath = `polygon(${points.join(',')})`;
}

// One highlight per group that flows to whatever is pointed at or focused.
for (const group of $$('.glide')) {
  const glider = document.createElement(group.tagName === 'UL' ? 'li' : 'span');
  glider.className = 'glider';
  glider.setAttribute('aria-hidden', 'true');
  group.append(glider);
  const items = $$(':scope > :not(.glider)', group);
  const move = (item) => {
    for (const other of items) other.classList.toggle('on', other === item);
    glider.style.opacity = item ? 1 : 0;
    if (!item) return;
    glider.style.width = `${item.offsetWidth}px`;
    glider.style.height = `${item.offsetHeight}px`;
    glider.style.transform = `translate(${item.offsetLeft}px, ${item.offsetTop}px)`;
  };
  for (const item of items) {
    item.addEventListener('pointerenter', () => move(item));
    item.addEventListener('focusin', () => move(item));
  }
  group.addEventListener('pointerleave', () => move(null));
  group.addEventListener('focusout', () => move(null));
}

// Buttons that are drawn toward the pointer and fill from where it enters.
for (const button of $$('.magnet')) {
  button.addEventListener('pointermove', (e) => {
    const box = button.getBoundingClientRect();
    const x = e.clientX - box.left, y = e.clientY - box.top;
    button.style.setProperty('--x', `${x}px`);
    button.style.setProperty('--y', `${y}px`);
    if (!calm) button.style.translate = `${(x - box.width / 2) * 0.18}px ${(y - box.height / 2) * 0.3}px`;
  });
  button.addEventListener('pointerleave', () => { button.style.translate = ''; });
}

// The sliding pill: its two edges move at different speeds, so it stretches as it travels.
function choose(group, button) {
  const buttons = $$('button', group);
  const before = buttons.findIndex((b) => b.getAttribute('aria-pressed') === 'true');
  group.classList.toggle('to-right', buttons.indexOf(button) > before);
  group.classList.toggle('to-left', buttons.indexOf(button) < before);
  for (const b of buttons) b.setAttribute('aria-pressed', b === button);
  group.style.setProperty('--l', `${button.offsetLeft}px`);
  group.style.setProperty('--r', `${group.clientWidth - button.offsetLeft - button.offsetWidth}px`);
}

// What the laptop shows. The new picture pours in from the side of the button pressed.
const shots = $('.hero .switch');
for (const button of $$('button', shots)) {
  new Image().src = `img/${button.dataset.shot}`;
  button.addEventListener('click', () => {
    if (button.getAttribute('aria-pressed') === 'true') return;
    const index = $$('button', shots).indexOf(button);
    choose(shots, button);
    const picture = new Image();
    picture.src = `img/${button.dataset.shot}`;
    picture.alt = button.dataset.alt;
    picture.className = 'coming';
    picture.style.setProperty('--from', `${20 + index * 30}%`);
    screen.insertBefore(picture, $('.glare'));
    const settle = () => { for (const old of $$('img', screen)) { if (old === picture) break; old.remove(); } };
    if (calm) settle(); else picture.addEventListener('animationend', settle, { once: true });
  });
}

// The laptop it pretends to be: the name shuffles into place.
let shuffle;
for (const chip of $$('.chips button')) {
  chip.addEventListener('click', () => {
    for (const other of $$('.chips button')) other.setAttribute('aria-pressed', other === chip);
    const out = $('#model'), name = chip.dataset.model;
    clearInterval(shuffle);
    if (calm) { out.textContent = name; return; }
    let shown = 0;
    out.setAttribute('aria-busy', 'true');
    shuffle = setInterval(() => {
      shown += 2;
      const rest = [...name.slice(shown)].map((c) => (c === ' ' ? ' ' : 'ABCDEFGHKMNPRSTXZ0123456789'[Math.random() * 27 | 0]));
      out.textContent = name.slice(0, shown) + rest.join('');
      if (shown >= name.length) { clearInterval(shuffle); out.removeAttribute('aria-busy'); }
    }, 28);
  });
}

// Speed bars. Each row: what it measures, ours, theirs, and whether less is better.
const measurements = {
  apple: { them: 'Apple', rows: [
    ['Start to login prompt', 6.9, 7.0, 's', true], ['SHA-256, one core', 2916, 2949, 'MB/s'],
    ['Disk write, 1 GiB', 1.7, 1.7, 'GB/s'], ['Disk read, 1 GiB', 8.2, 6.0, 'GB/s'],
    ['Small disk reads', 118000, 23000, '/s'], ['Small flushed writes', 1700, 6700, '/s']] },
  mac: { them: 'Mac', rows: [
    ['Integer, four cores', 1588, 1601, 'M/s'], ['Floating point', 26.3, 27.1, 'GFLOPS'],
    ['Memory copy', 48, 52, 'GB/s'], ['Random memory latency', 152, 112, 'ns', true],
    ['GPU compute', 6523, 6742, 'GFLOPS'], ['GPU round trips', 5600, 12300, '/s']] },
};
const chart = $('#chart');
function draw(which) {
  const { them, rows } = measurements[which];
  chart.innerHTML = rows.map(([label, ours, theirs, unit, less]) => {
    const [a, b] = less ? [1 / ours, 1 / theirs] : [ours, theirs];
    const places = Number.isInteger(ours) && Number.isInteger(theirs) ? 0 : 1;
    const line = (cls, who, value, share) => `<div class="row ${cls}"><span>${who}</span>
      <b>${value.toLocaleString('en', { minimumFractionDigits: places, maximumFractionDigits: places })} ${unit}</b>
      <span class="track"><i style="--w:${(share / Math.max(a, b)).toFixed(3)}"></i></span></div>`;
    return `<div class="stat"><h3>${label}</h3>${line('', 'notvm', ours, a)}${line('theirs', them, theirs, b)}</div>`;
  }).join('');
}
draw('apple');
const compare = $('#speed .switch');
for (const button of $$('button', compare)) {
  button.addEventListener('click', () => {
    choose(compare, button);
    chart.classList.remove('seen');
    draw(button.dataset.chart);
    chart.offsetWidth; // let the empty bars be laid out before they grow
    chart.classList.add('seen');
  });
}

// Things arrive as they are scrolled to.
const arrivals = new IntersectionObserver((entries) => {
  entries.filter((e) => e.isIntersecting).forEach((e, i) => {
    e.target.style.setProperty('--d', `${i * 0.08}s`);
    e.target.classList.add('seen');
    arrivals.unobserve(e.target);
  });
}, { threshold: 0.12 });
$$('.reveal').forEach((el) => arrivals.observe(el));

const place = () => $$('.switch').forEach((g) => choose(g, $('button[aria-pressed="true"]', g)));
place();
addEventListener('resize', place);
document.fonts.ready.then(place);

const watch = new IntersectionObserver((entries) => {
  for (const e of entries) auroras.find((a) => a.canvas === e.target).visible = e.isIntersecting;
});
auroras.forEach((a) => watch.observe(a.canvas));

if (calm) {
  auroras.forEach((a) => paint(a, 4));
} else {
  const frame = (ms) => {
    const t = ms / 1000;
    for (const a of auroras) if (a.visible) paint(a, t);
    lean();
    ripple(t);
    requestAnimationFrame(frame);
  };
  requestAnimationFrame(frame);
}
