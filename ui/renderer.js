const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const { getCurrentWindow } = window.__TAURI__.window;

const $ = (id) => document.getElementById(id);
const body = document.body;
const STREAM_URL = 'http://127.0.0.1:50556/stream';

// ---------- Rahmen je nach iPhone-Modell ----------
// AirPlay meldet die Modellkennung, z. B. "iPhone16,2" (= iPhone 15 Pro Max).

const HOME_BUTTON = ['iPhone8,', 'iPhone9,', 'iPhone10,1', 'iPhone10,2', 'iPhone10,4', 'iPhone10,5', 'iPhone12,8', 'iPhone14,6'];
const NOTCH = ['iPhone10,3', 'iPhone10,6', 'iPhone11,', 'iPhone12,1', 'iPhone12,3', 'iPhone12,5', 'iPhone13,',
  'iPhone14,2', 'iPhone14,3', 'iPhone14,4', 'iPhone14,5', 'iPhone14,7', 'iPhone14,8', 'iPhone17,5'];

function frameStyleFor(model) {
  if (!model) return 'island';
  if (HOME_BUTTON.some((p) => model.startsWith(p))) return 'home';
  if (NOTCH.some((p) => model.startsWith(p))) return 'notch';
  return 'island'; // iPhone 14 Pro und neuer
}

function setFrameStyle(style) {
  body.classList.remove('style-island', 'style-notch', 'style-home');
  body.classList.add('style-' + style);
}

// ---------- Video ----------
// Das Bild kommt als MJPEG-Strom vom Rust-Teil; der Browser zeigt es direkt an.

const video = $('video');
function connectVideo() {
  video.src = STREAM_URL + '?t=' + Date.now();
}
video.addEventListener('error', () => setTimeout(connectVideo, 1000));
connectVideo();

function setStatus(text, isError = false) {
  $('status').textContent = text;
  $('status').classList.toggle('error', isError);
}

listen('mirror-state', ({ payload: streaming }) => {
  body.classList.toggle('streaming', streaming);
  if (!streaming) setOrientation(false);
});

let landscape = false;
function setOrientation(l) {
  if (l === landscape) return;
  landscape = l;
  body.classList.toggle('landscape', l);
  invoke('set_orientation', { landscape: l });
}
listen('orientation', ({ payload }) => setOrientation(payload));

listen('client', ({ payload: { name, model } }) => {
  setFrameStyle(frameStyleFor(model));
  setStatus(`Verbunden mit ${name} (${model})`);
});

listen('error', ({ payload }) => setStatus(payload, true));

listen('bluetooth', ({ payload: { connected, name } }) => {
  $('bt').textContent = connected ? `● ${name} per Bluetooth verbunden` : '● Bluetooth: nicht verbunden';
  $('bt').classList.toggle('on', connected);
});

// ---------- Fenster ----------

const win = getCurrentWindow();
for (const el of [$('device'), document.querySelector('.toolbar')]) {
  el.addEventListener('mousedown', (e) => {
    if (e.button === 0 && !e.target.closest('button')) win.startDragging();
  });
}

$('close').onclick = () => invoke('window_action', { action: 'close' });
$('min').onclick = () => invoke('window_action', { action: 'minimize' });
$('pin').onclick = async () => {
  const on = await invoke('window_action', { action: 'pin' });
  $('pin').classList.toggle('on', on);
};

// Uhr auf dem Wartebildschirm
function tick() {
  $('clock').textContent = new Date().toLocaleTimeString('de-AT', { hour: '2-digit', minute: '2-digit' });
}
tick();
setInterval(tick, 10000);

// ---------- Start ----------

invoke('start').then(({ receiver, error }) => {
  $('receiver-name').textContent = receiver;
  if (error) setStatus(error, true);
  else setStatus('Bereit – warte auf iPhone');
});
