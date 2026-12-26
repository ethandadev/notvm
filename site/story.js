// The 3D laptop and the parts of the page that play out as you scroll. Runs after app.js and
// borrows its springs and helpers.
(() => {
  const clamp = (v) => Math.min(1, Math.max(0, v));
  const mix = (a, b, t) => a + (b - a) * t;
  // How far p has got from a to b, eased at both ends.
  const span = (p, a, b) => { const t = clamp((p - a) / (b - a)); return t * t * (3 - 2 * t); };
  const make = (cls, parent) => {
    const el = document.createElement('div');
    el.className = cls;
    parent.append(el);
    return el;
  };

  // Every laptop on the page gets the same lower half: a top with its keys, and three sides.
  for (const mac of $$('.mac')) {
    const deck = make('deck', mac);
    make('floor', deck);
    const top = make('top', deck);
    const keys = make('keys', top);
    for (const widths of [[1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1],
      [1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1.6], [1.6, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1],
      [2, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2.1], [2.6, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2.6],
      [1, 1, 1, 1.3, 5.6, 1.3, 1, 1, 1, 1]]) {
      const row = make('keyrow', keys);
      for (const width of widths) make('key', row).style.flexGrow = width;
    }
    make('pad', top);
    make('side left', deck);
    make('side right', deck);
    make('edge', deck);
  }

  const stand = (mac, pose) => {
    for (const [name, value] of Object.entries(pose)) mac.style.setProperty(`--${name}`, value);
  };

  // Tiles lean toward the pointer, with a light where it is.
  for (const tile of $$('.tilt')) {
    tile.addEventListener('pointermove', (e) => {
      if (calm || e.pointerType !== 'mouse') return;
      const box = tile.getBoundingClientRect();
      const x = (e.clientX - box.left) / box.width, y = (e.clientY - box.top) / box.height;
      tile.style.setProperty('--rx', `${(0.5 - y) * 9}deg`);
      tile.style.setProperty('--ry', `${(x - 0.5) * 11 * Math.min(1, 350 / box.width)}deg`); // wide tiles lean no further
      tile.style.setProperty('--gx', `${x * 100}%`);
      tile.style.setProperty('--gy', `${y * 100}%`);
    });
    tile.addEventListener('pointerleave', () => {
      tile.style.setProperty('--rx', '0deg');
      tile.style.setProperty('--ry', '0deg');
    });
  }

  // Suspend closes the lid; resume opens it.
  const nap = $('.nap'), napMac = $('.nap .mac'), napButton = $('.nap button'), said = $('.said');
  const lid = spring(0, 70, 15), pitch = spring(-12, 70, 16), yaw = spring(0, 60, 15), rise = spring(-0.06, 70, 16);
  let asleep = false;
  napButton.addEventListener('click', () => {
    asleep = !asleep;
    nap.classList.toggle('asleep', asleep);
    napButton.textContent = asleep ? 'Resume' : 'Suspend';
    said.textContent = asleep ? 'Suspended. It’s no longer using your Mac’s memory.' : 'Running again, right where you left off.';
    lid.to = asleep ? -90 : 0;
    pitch.to = asleep ? -30 : -12;
    yaw.to = asleep ? -28 : 0;
    rise.to = asleep ? -0.55 : -0.06;
    if (calm) stand(napMac, { lid: `${lid.to}deg`, pitch: `${pitch.to}deg`, yaw: `${yaw.to}deg` });
  });

  if (calm) return;

  // A sentence that lights up word by word as it rises through the window.
  const line = $('.lit');
  const whole = document.createElement('span'); // for a screen reader, which should not hear it word by word
  whole.className = 'said-only';
  whole.textContent = line.textContent.trim();
  const words = line.textContent.trim().split(/\s+/).map((word) => {
    const el = document.createElement('span');
    el.textContent = word;
    el.setAttribute('aria-hidden', 'true');
    return el;
  });
  line.textContent = '';
  line.append(whole);
  for (const word of words) line.append(word, ' ');
  function light() {
    const box = line.getBoundingClientRect();
    if (box.bottom < -100 || box.top > innerHeight + 100) return;
    const t = clamp((innerHeight * 0.88 - box.top) / (innerHeight * 0.45 + box.height * 0.5));
    words.forEach((word, i) => { word.style.opacity = mix(0.12, 1, clamp(t * (words.length + 4) - i - 1)); });
  }

  // The film: a closed laptop turns toward you, opens, changes system and then comes forward
  // until its screen is the page. Scrolling moves it; it glides rather than jumping.
  const film = $('.film'), mac = $('.film .mac'), second = $('.film .second'), bar = $('.bar');
  const captions = $$('.film .words p');
  film.classList.add('moving');
  let at = 0;
  function play(dt) {
    const box = film.getBoundingClientRect();
    bar.classList.toggle('away', box.top < -innerHeight * 0.3 && box.bottom > innerHeight * 0.75);
    if (box.top > innerHeight || box.bottom < 0) return;
    const target = clamp(-box.top / Math.max(1, box.height - innerHeight));
    at += (target - at) * (1 - Math.exp(-dt * 8));
    const close = span(at, 0.76, 0.96);
    const width = mac.offsetWidth;
    const small = Math.min(0.7, innerWidth * 0.84 / width);
    const full = Math.max(small, innerWidth / width * 1.01);
    stand(mac, {
      lid: `${mix(-90, 0, span(at, 0.12, 0.42))}deg`,
      pitch: `${mix(mix(-38, -11, span(at, 0, 0.42)), 0, close)}deg`,
      yaw: `${mix(-40, 0, span(at, 0, 0.4)) + 26 * span(at, 0.44, 0.58) - 26 * span(at, 0.64, 0.76)}deg`,
      zoom: mix(mix(small * 0.86, small, span(at, 0, 0.42)), full, close),
      // The base hangs below the hinge, so raise the whole machine while it shows.
      lift: `${-mix(mix(0.62, 0.24, span(at, 0.1, 0.42)), 0, close) * mac.offsetHeight * small}px`,
    });
    second.style.clipPath = `circle(${span(at, 0.52, 0.66) * 125}% at 50% 100%)`;
    const now = at < 0.2 ? 0 : at < 0.5 ? 1 : at < 0.76 ? 2 : 3;
    captions.forEach((caption, i) => caption.classList.toggle('on', i === now));
  }

  let last = performance.now();
  const frame = (time) => {
    const dt = Math.min(0.05, (time - last) / 1000);
    last = time;
    light();
    play(dt);
    const box = napMac.parentElement.getBoundingClientRect();
    if (box.bottom > 0 && box.top < innerHeight) {
      stand(napMac, { lid: `${lid.step(dt)}deg`, pitch: `${pitch.step(dt)}deg`, yaw: `${yaw.step(dt)}deg`, lift: `${rise.step(dt) * napMac.offsetHeight}px` });
    }
    requestAnimationFrame(frame);
  };
  requestAnimationFrame(frame);
})();
