// The live wallpaper: one of the app's scenes, or a video, filling a window that sits behind
// the desktop icons.
const { invoke, convertFileSrc } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const video = document.getElementById('video');
let paused = false;

// Held still by a pause rule: the scene keeps its frame and the video stops where it is.
function hold(on) {
  paused = !!on;
  Backdrop.hold(paused);
  if (video.hidden) return;
  if (paused) video.pause(); else video.play().catch(() => {});
}

// The scene on show, and how each scene is set. A scene reads its settings on every frame, so
// a change from the Wallpaper page shows without the scene starting again.
let scene = 'none', tune = {};
function setScene(name) {
  if (name === scene) return;
  scene = name;
  Backdrop.set(name, () => tune[name]);
}

function show(wp) {
  const isVideo = wp.kind === 'video' && wp.video;
  tune = wp.tune || {};
  video.hidden = !isVideo;
  if (isVideo) {
    setScene('none');
    const src = convertFileSrc(wp.video);
    if (video.dataset.path !== wp.video) { video.dataset.path = wp.video; video.src = src; }
    if (!paused) video.play().catch(() => {});
  } else {
    video.pause(); video.removeAttribute('src'); video.dataset.path = ''; video.load();
    setScene(wp.kind === 'scene' && wp.scene ? wp.scene : 'none');
  }
}

// The scenes take their colour from Ace Rig's accent.
const dress = () => invoke('colour_app').then((c) => document.documentElement.style.setProperty('--accent', c || '#ff4fd8')).catch(() => {});
listen('settings', dress);
dress();
listen('wallpaper', (e) => show(e.payload));
// Each screen's window is held on its own: a full-screen app holds only the screen it is on.
// So the event only says that something changed, and this window asks for its own answer.
const askHold = () => invoke('wallpaper_paused').then(hold).catch(() => {});
listen('wallpaper-pause', askHold);
askHold();
listen('snapshot', (e) => Backdrop.setLoad(e.payload.host_cpu / 100));
invoke('wallpaper_get').then(show);
