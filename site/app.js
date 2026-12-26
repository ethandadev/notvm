const calm = matchMedia('(prefers-reduced-motion: reduce)').matches;
const $ = (s, root = document) => root.querySelector(s);
const $$ = (s, root = document) => [...root.querySelectorAll(s)];

// A value that is pulled toward its target like a weight on a spring, so it never starts or
// stops abruptly. It is stepped in real time, so it moves the same at 60 Hz and 120 Hz.
function spring(start = 0, stiffness = 170, damping = 24) {
  return {
    at: start, to: start, speed: 0,
    step(dt) {
      for (let left = dt; left > 0; left -= 0.004) {
        const h = Math.min(left, 0.004);
        this.speed += ((this.to - this.at) * stiffness - this.speed * damping) * h;
        this.at += this.speed * h;
      }
      return this.at;
    },
    jump(value) { this.at = this.to = value; this.speed = 0; },
  };
}

// The pointer, in window coordinates.
const pointer = { x: innerWidth / 2, y: innerHeight * 0.4, seen: false };
addEventListener('pointermove', (e) => { pointer.x = e.clientX; pointer.y = e.clientY; pointer.seen = true; }, { passive: true });

// Colour that drifts behind the headline and the closing panel, and leans toward the pointer.
// Drawn very small and stretched, which makes it soft without an expensive blur.
const auroras = $$('.aurora').map((canvas) => ({
  canvas, pen: canvas.getContext('2d'), strong: 'strong' in canvas.dataset, x: 0.7, y: 0.3, visible: false,
}));
const colours = ['154,91,255', '255,122,89', '47,155,255', '255,95,162'];
function paint(a, t, dt) {
  const box = a.canvas.getBoundingClientRect();
  const w = Math.max(1, Math.round(box.width / 12)), h = Math.max(1, Math.round(box.height / 12));
  if (a.canvas.width !== w || a.canvas.height !== h) { a.canvas.width = w; a.canvas.height = h; }
  if (pointer.seen) {
    const k = 1 - Math.exp(-dt * 2.5);
    a.x += ((pointer.x - box.left) / box.width - a.x) * k;
    a.y += ((pointer.y - box.top) / box.height - a.y) * k;
  }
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

// The first laptop opens as the page arrives, then turns toward the pointer and levels out as
// you scroll to it. It is measured on the stage around it, which does not move.
const stage = $('.stage'), laptop = $('.stage .mac'), screen = $('.stage .screen');
const tilt = spring(-24, 60, 15), turn = spring(-26, 45, 13), hinge = spring(-90, 34, 10.5);
const began = performance.now();
function lean(dt) {
  const box = stage.getBoundingClientRect();
  if (box.bottom < -50 || box.top > innerHeight + 50) return;
  const dx = pointer.seen ? (pointer.x - (box.left + box.width / 2)) / innerWidth : 0;
  const dy = pointer.seen ? (pointer.y - (box.top + box.height / 2)) / innerHeight : 0;
  const near = Math.min(1, Math.max(0, (innerHeight - box.top) / (innerHeight * 0.85)));
  if (performance.now() - began > 350) hinge.to = 0;
  tilt.to = -10 - dy * 10 - (1 - near) * 12;
  turn.to = dx * 18;
  laptop.style.setProperty('--lid', `${hinge.step(dt)}deg`);
  laptop.style.setProperty('--pitch', `${tilt.step(dt)}deg`);
  laptop.style.setProperty('--yaw', `${turn.step(dt)}deg`);
  screen.style.setProperty('--gx', `${pointer.x - box.left}px`);
  screen.style.setProperty('--gy', `${pointer.y - box.top}px`);
}

// The lens: a drop of glass that follows the pointer and shows what is underneath. It
// stretches the way it is moving, and swells into being rather than appearing.
const lens = $('.lens'), truth = $('.truth'), droplet = $('.droplet'), flip = $('.flip');
const dropX = spring(0, 210, 26), dropY = spring(0, 210, 26), dropR = spring(0, 150, 19);
let inside = false, everything = false;
function aim(e) {
  const box = lens.getBoundingClientRect();
  const x = e.clientX - box.left, y = e.clientY - box.top;
  if (dropR.at < 4) { dropX.jump(x); dropY.jump(y); }
  dropX.to = x;
  dropY.to = y;
  inside = true;
}
lens.addEventListener('pointermove', aim);
lens.addEventListener('pointerdown', aim);
for (const leaving of ['pointerleave', 'pointercancel']) lens.addEventListener(leaving, () => { inside = false; });
lens.addEventListener('pointerup', (e) => { if (e.pointerType !== 'mouse') inside = false; });
flip.addEventListener('click', () => {
  everything = !everything;
  flip.setAttribute('aria-pressed', everything);
  flip.textContent = everything ? 'Put the disguise back on' : 'Show everything underneath';
  truth.setAttribute('aria-hidden', !everything);
  $('.machine').setAttribute('aria-hidden', everything);
  if (calm) truth.style.clipPath = everything ? 'none' : '';
  else if (!inside && dropR.at < 4) { dropX.jump(lens.clientWidth / 2); dropY.jump(lens.clientHeight / 2); }
});
function ripple(dt) {
  const radius = Math.min(140, lens.clientWidth * 0.27);
  dropR.to = everything ? Math.hypot(lens.clientWidth, lens.clientHeight) * 1.05 : inside ? radius : 0;
  const x = dropX.step(dt), y = dropY.step(dt), r = Math.max(0, dropR.step(dt));
  const stretchX = Math.min(0.14, Math.abs(dropX.speed) / 8000), stretchY = Math.min(0.14, Math.abs(dropY.speed) / 8000);
  const rx = r * (1 + stretchX - stretchY * 0.6), ry = r * (1 + stretchY - stretchX * 0.6);
  // Inside the drop the view underneath is a little larger, as through a lens. It eases back to
  // true size as it takes over the whole card. The clip is scaled with it, so divide it out.
  const zoom = 1 + 0.12 * Math.max(0, 1 - Math.max(0, r - radius) / radius);
  truth.style.transformOrigin = `${x}px ${y}px`;
  truth.style.transform = `scale(${zoom})`;
  truth.style.clipPath = r < 1 ? 'circle(0 at 50% 50%)' : `ellipse(${rx / zoom}px ${ry / zoom}px at ${x}px ${y}px)`;
  droplet.style.width = `${rx * 2}px`;
  droplet.style.height = `${ry * 2}px`;
  droplet.style.translate = `${x - rx}px ${y - ry}px`;
  droplet.style.opacity = r < 4 ? 0 : Math.max(0, 1 - Math.max(0, r - radius) / radius);
}

// The first time the card is seen, the drop crosses it by itself, to show that it moves.
const preview = new IntersectionObserver(([entry]) => {
  if (!entry.isIntersecting) return;
  preview.disconnect();
  if (calm || inside) return;
  const began = performance.now();
  const sweep = (now) => {
    const t = (now - began) / 2200;
    if (lens.dataset.touched || t >= 1) { if (!lens.dataset.touched) inside = false; return; }
    const x = lens.clientWidth * (0.2 + 0.65 * t), y = lens.clientHeight * (0.5 + 0.2 * Math.sin(t * Math.PI * 2));
    if (dropR.at < 4) { dropX.jump(x); dropY.jump(y); }
    dropX.to = x;
    dropY.to = y;
    inside = true;
    requestAnimationFrame(sweep);
  };
  setTimeout(() => requestAnimationFrame(sweep), 500);
}, { threshold: 0.6 });
preview.observe(lens);
lens.addEventListener('pointermove', () => { lens.dataset.touched = 'yes'; });
lens.addEventListener('pointerdown', () => { lens.dataset.touched = 'yes'; });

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

// Buttons that are drawn a little toward the pointer, and spring back.
const magnets = $$('.magnet').map((button) => {
  const magnet = { button, x: spring(0, 200, 17), y: spring(0, 200, 17) };
  button.addEventListener('pointermove', (e) => {
    // Measured from where the button rests, not where it has been pulled to.
    const box = button.getBoundingClientRect();
    magnet.x.to = (e.clientX - (box.left + box.width / 2 - magnet.x.at)) * 0.18;
    magnet.y.to = (e.clientY - (box.top + box.height / 2 - magnet.y.at)) * 0.28;
  });
  button.addEventListener('pointerleave', () => { magnet.x.to = magnet.y.to = 0; });
  return magnet;
});
function pull(dt) {
  for (const { button, x, y } of magnets) button.style.translate = `${x.step(dt)}px ${y.step(dt)}px`;
}

// A soft light on each pane of glass, where the pointer is.
const panes = $$('.glass');
function light() {
  if (!pointer.seen) return;
  for (const pane of panes) {
    const box = pane.getBoundingClientRect();
    if (box.bottom < 0 || box.top > innerHeight) continue;
    pane.style.setProperty('--mx', `${pointer.x - box.left}px`);
    pane.style.setProperty('--my', `${pointer.y - box.top}px`);
  }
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
// The other pictures are fetched when somebody reaches for the switch, not with the page.
const fetchShots = () => { for (const button of $$('button', shots)) new Image().src = `img/${button.dataset.shot}`; };
for (const reach of ['pointerenter', 'focusin']) shots.addEventListener(reach, fetchShots, { once: true });
for (const button of $$('button', shots)) {
  button.addEventListener('click', () => {
    if (button.getAttribute('aria-pressed') === 'true') return;
    const index = $$('button', shots).indexOf(button);
    choose(shots, button);
    const picture = new Image();
    picture.src = `img/${button.dataset.shot}`;
    picture.alt = button.dataset.alt;
    picture.className = 'coming';
    picture.style.setProperty('--from', `${20 + index * 30}%`);
    const settle = () => { for (const old of $$('img', screen)) { if (old === picture) break; old.remove(); } };
    picture.decode().catch(() => {}).then(() => {
      if (button.getAttribute('aria-pressed') !== 'true') return; // another was chosen while this one loaded
      screen.insertBefore(picture, $('.glare', screen));
      if (calm) settle(); else picture.addEventListener('animationend', settle, { once: true });
    });
  });
}

// The names it goes by. Whatever changes shuffles into place.
function shuffle(el, text) {
  clearInterval(el.shuffling);
  if (calm) { el.textContent = text; return; }
  let shown = 0;
  el.shuffling = setInterval(() => {
    shown += 2;
    const rest = [...text.slice(shown)].map((c) => (c === ' ' ? ' ' : 'ABCDEFGHKMNPRSTXZ0123456789'[Math.random() * 27 | 0]));
    el.textContent = text.slice(0, shown) + rest.join('');
    if (shown >= text.length) clearInterval(el.shuffling);
  }, 28);
}
const parts = $$('.machine dd[data-part]');
for (const chip of $$('.chips button')) {
  chip.addEventListener('click', () => {
    for (const other of $$('.chips button')) other.setAttribute('aria-pressed', other === chip);
    chip.dataset.parts.split('|').forEach((text, i) => shuffle(parts[i], text));
  });
}
// The same characters the app accepts in a name.
const clean = (text) => text.replace(/[^ -~]|["'\\#]/g, '').trim().slice(0, 64);
for (const control of $$('[data-part-for]')) {
  const out = $(`.machine dd[data-name="${control.dataset.partFor}"]`);
  const fallback = out.textContent;
  const type = (input) => () => { clearInterval(out.shuffling); out.textContent = clean(input.value) || fallback; };
  if (control.tagName === 'INPUT') {
    control.addEventListener('input', type(control));
    continue;
  }
  const own = control.parentElement.querySelector('input');
  control.addEventListener('change', () => {
    own.hidden = control.value !== '';
    if (control.value) shuffle(out, control.value);
    else { own.focus(); type(own)(); }
  });
  own.addEventListener('input', type(own));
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
function count() {
  if (calm) return;
  const figures = $$('b', chart).map((b) => ({ b, text: b.textContent, value: parseFloat(b.textContent.replace(/,/g, '')) }));
  const began = performance.now();
  const step = (now) => {
    const t = Math.min(1, (now - began) / 1100), eased = 1 - (1 - t) ** 3;
    for (const { b, text, value } of figures) {
      if (!b.isConnected) continue;
      const figure = text.split(' ')[0], places = figure.split('.')[1]?.length ?? 0;
      b.textContent = text.replace(figure, (value * eased).toLocaleString('en', { minimumFractionDigits: places, maximumFractionDigits: places }));
    }
    if (t < 1) requestAnimationFrame(step);
  };
  requestAnimationFrame(step);
}
new IntersectionObserver(([entry], watcher) => {
  if (entry.isIntersecting) { watcher.disconnect(); count(); }
}, { threshold: 0.3 }).observe(chart);
const compare = $('#speed .switch');
for (const button of $$('button', compare)) {
  button.addEventListener('click', () => {
    choose(compare, button);
    chart.classList.remove('seen');
    draw(button.dataset.chart);
    chart.offsetWidth; // let the empty bars be laid out before they grow
    chart.classList.add('seen');
    count();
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
  auroras.forEach((a) => paint(a, 4, 0));
} else {
  let last = performance.now();
  const frame = (now) => {
    const dt = Math.min(0.05, (now - last) / 1000);
    last = now;
    for (const a of auroras) if (a.visible) paint(a, now / 1000, dt);
    lean(dt);
    ripple(dt);
    pull(dt);
    light();
    requestAnimationFrame(frame);
  };
  requestAnimationFrame(frame);
}

// The star count, if GitHub will tell us: one plain request from your browser, nothing sent, nothing kept.
fetch('https://api.github.com/repos/ethandadev/notvm', { headers: { Accept: 'application/vnd.github+json' }, credentials: 'omit', referrerPolicy: 'no-referrer' })
  .then((r) => (r.ok ? r.json() : null))
  .then((repo) => {
    const stars = repo && repo.stargazers_count;
    if (!Number.isInteger(stars)) return;
    for (const count of $$('.star .count')) count.textContent = stars.toLocaleString('en');
  })
  .catch(() => {});
