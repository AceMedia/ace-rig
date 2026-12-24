// The live wallpaper: one of the app's scenes, or a video, filling a window that sits behind
// the desktop icons.
const { invoke, convertFileSrc } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const video = document.getElementById('video');

function show(wp) {
  const isVideo = wp.kind === 'video' && wp.video;
  video.hidden = !isVideo;
  if (isVideo) {
    Backdrop.set('none');
    const src = convertFileSrc(wp.video);
    if (video.dataset.path !== wp.video) { video.dataset.path = wp.video; video.src = src; }
    video.play().catch(() => {});
  } else {
    video.pause(); video.removeAttribute('src'); video.dataset.path = ''; video.load();
    Backdrop.set(wp.kind === 'scene' ? wp.scene : 'none');
  }
}

listen('wallpaper', (e) => show(e.payload));
listen('snapshot', (e) => Backdrop.setLoad(e.payload.host_cpu / 100));
invoke('wallpaper_get').then(show);
