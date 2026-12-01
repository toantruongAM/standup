const primary = !window.STANDUP || window.STANDUP.primary;
const MOVE_THRESHOLD = 3; // pixels; a bumped desk should not restart the timer

const clock = document.getElementById('clock');
const statusLine = document.getElementById('status');
const headline = document.getElementById('headline');
const snooze = document.getElementById('snooze');

if (primary) {
  invoke('next_photo').then((picture) => {
    if (!picture) return;
    document.getElementById('photo').src = picture.url;
    showCaption(picture.caption);
    // A short health sentence under the picture, dealt shuffled: all of them before any repeats.
    document.getElementById('fact').textContent = picture.fact;
  });
  window.addEventListener('resize', () => showCaption(currentCaption));
  snooze.style.left = `${6 + Math.random() * 86}vw`;
} else {
  document.body.classList.add('secondary');
}

let currentCaption = null;

/**
 * Draws the caption strip under a built-in picture, as it would look printed on the picture:
 * the picture is 1200 x 740 and the strip adds 160 more, with a dark rule and hand-written text
 * ('|' splits it over two lines). Your own pictures have no caption and show as they are.
 */
function showCaption(caption) {
  currentCaption = caption;
  const figure = document.getElementById('picture');
  const strip = document.getElementById('caption');
  figure.classList.toggle('plain', !caption);
  if (!caption) return;

  // Fit the whole 1200 x 900 card in 80% of the width and 55% of the height.
  const width = Math.min(innerWidth * 0.8, innerHeight * 0.55 * 1200 / 900);
  const unit = width / 1200;
  const lines = caption.split('|');
  figure.style.width = `${width}px`;
  strip.style.height = `${152 * unit}px`;
  strip.style.borderTopWidth = `${8 * unit}px`;
  strip.style.fontSize = `${(lines.length > 1 ? 50 : 64) * unit}px`;
  strip.replaceChildren(...lines.map((text) => {
    const line = document.createElement('div');
    line.textContent = text;
    return line;
  }));
  // Longer translations shrink to fit, as they did when captions were drawn into the pictures.
  for (const line of strip.children) {
    let size = parseFloat(strip.style.fontSize);
    while (line.getBoundingClientRect().width > 1140 * unit && size > 8) {
      size -= 1;
      line.style.fontSize = `${size}px`;
    }
  }
}

async function refresh() {
  const state = await invoke('break_state');
  const seconds = Math.ceil(state.left_ms / 1000);
  clock.textContent = `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`;
  headline.textContent = primary ? t(state.long ? 'overlay.headlineLong' : 'overlay.headline') : t('overlay.secondary');
  statusLine.classList.toggle('warn', state.restarted);
  // Long breaks don't restart on input, so they have no status line.
  statusLine.textContent = state.restarted ? t('overlay.restarted') : state.long ? '' : t('overlay.status');
  snooze.hidden = !(primary && state.can_snooze);
}

loadStrings().then(() => {
  refresh();
  setInterval(refresh, 250);
});

let anchor = null;
window.addEventListener('mousemove', (event) => {
  // The first event only says where the pointer already is.
  if (!anchor) {
    anchor = { x: event.screenX, y: event.screenY };
    return;
  }
  if (Math.abs(event.screenX - anchor.x) + Math.abs(event.screenY - anchor.y) >= MOVE_THRESHOLD) {
    anchor = { x: event.screenX, y: event.screenY };
    invoke('activity');
  }
});
window.addEventListener('mousedown', () => invoke('activity'));
window.addEventListener('wheel', () => invoke('activity'), { passive: true });

window.addEventListener('keydown', (event) => {
  event.preventDefault();
  if (event.ctrlKey && event.metaKey && event.code === 'KeyQ') {
    invoke('lock_screen');
    return;
  }
  // Holding Control and Command on the way to the lock shortcut doesn't count as using the Mac.
  if (event.key !== 'Control' && event.key !== 'Meta') invoke('activity');
});

window.addEventListener('contextmenu', (event) => event.preventDefault());

snooze.addEventListener('click', () => invoke('snooze'));
