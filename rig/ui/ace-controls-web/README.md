# Ace Controls for Tauri and Electron

The mechanical keys from [controls.acemedia.ninja](https://controls.acemedia.ninja/) for desktop apps with a web UI: Tauri, Electron, WebView2 and similar. It is the site's own Buttons package, unmodified, plus a small helper that makes it comfortable inside an app:

- everything is local. No CDN, no network requests.
- it runs under a strict Content Security Policy: `script-src 'self'; style-src 'self'; img-src 'self' data:`.
- you write `<button data-ace>Play</button>` and the helper adds the key's layers, also for buttons your framework adds later.
- a title bar and pixel window glyphs for frameless windows.

## Install

No build step. Copy this folder into your app's web assets (for Tauri, your `frontendDist` or `public` folder) and load four files:

    <link rel="stylesheet" href="ace-controls-web/vendor/buttons.css">
    <link rel="stylesheet" href="ace-controls-web/ace-app.css">
    <script defer src="ace-controls-web/vendor/buttons.js"></script>
    <script defer src="ace-controls-web/ace-app.js"></script>

Keep `glyphs/` beside `ace-app.css`. Open `index.html` in a browser to see every key.

## Use

    <html class="ace-app" data-theme="dark">
    <body data-ace-skin="pixel">

    <button data-ace>Download</button>
    <button data-ace="small">Scan</button>
    <button data-ace="ghost">Cancel</button>
    <button data-ace data-glyph="play">Start</button>
    <button data-ace aria-pressed="true">Held down</button>
    <button data-ace disabled>Disabled</button>

    <span class="nav">
      <button data-ace="round" data-glyph="help" aria-label="Help"></button>
    </span>

    <div class="ace-cassette" role="group" aria-label="Transport"><div class="cassette-aperture">
      <button data-ace="small ghost">Previous</button>
      <button data-ace="small">Play</button>
      <button data-ace="small ghost">Next</button>
    </div></div>

| `data-ace` value | Key |
| --- | --- |
| (empty) | Standard key |
| `small` | Compact key |
| `ghost` | Neutral key, in the page's grey instead of the accent |
| `round` | Round icon key. Put round keys inside an element with `class="nav"`. |

Values combine: `data-ace="small ghost"`. The element stays a native `<button>` or `<a>`, so clicks, focus, forms and screen readers work as usual. `aria-pressed="true"` holds a key down. Glyph names for `data-glyph`: `close`, `minimize`, `maximize`, `restore`, `plus`, `minus`, `help`, `check`, `play`, `pause`, `stop`, `previous`, `next`, `menu`, `refresh`, `power`.

### Look

    AceControls.app.setSkin("pixel");      // pixel, vector, soft or wireframe
    AceControls.app.setTheme("dark");      // dark, light or system
    AceControls.app.setAccent("#d70a53");  // the cap colour; null restores the default
    AceControls.app.setScale(1.2);         // for keys inside class="ace-controls"

`setSkin` and `setAccent` take a container as a second argument to change one part of the page. You can also set them in markup: `data-theme` on `<html>`, `data-ace-skin` on `<body>` or any container (not on `<html>`), and `--accent` in CSS. Label colour is chosen from the cap for readable contrast.

The web default accent is the site's orange, `#f39510`. The native Windows and Qt kits default to `#d70a53`. Call `setAccent` to match them.

### Inputs, switches, selects, ranges and progress

Load `vendor/controls.css` and `vendor/controls.js` in place of `buttons.css` and `buttons.js` (they include the keys; do not load both). Put the controls inside an element with `class="ace-controls"` and add `data-ace` to the native element:

    <main class="ace-controls">
      <div class="ace-field"><label class="ace-label" for="name">Name</label><input data-ace id="name"></div>
      <select data-ace><option>Rounded</option></select>
      <textarea data-ace></textarea>
      <label><input type="checkbox" data-ace> Remember</label>
      <label><input type="radio" name="style" data-ace> Pixel</label>
      <label><input type="checkbox" data-ace="switch"> Sound</label>
      <input type="range" data-ace data-ace-output="volume-value">
      <progress data-ace value="65" max="100"></progress>
      <meter data-ace min="0" max="100" value="72"></meter>
    </main>

`ace-app.js` adds the wells and caps the site's markup uses, and copies the page theme and skin onto each `ace-controls` element (controls.css reads them from that element, not from its ancestors). Set `data-theme` or `data-ace-skin` on an `ace-controls` element yourself and it is left alone. `ace-field`, `ace-label`, `ace-help`, `ace-error` and the floating label (`ace-field ace-field--float`) are used as on https://controls.acemedia.ninja/forms/. Inputs have Pixel and Vector paint; under Soft and Wireframe they use the base paint, as on the site. `controls.html` shows every control.

### Game controller and keyboard

Load `vendor/games.css` and `vendor/games.js` instead. `<div data-ace-gamepad="xbox"></div>` and `<div data-ace-keyboard="60"></div>` mount when the page loads and emit `ace-control` and `ace-key` events. See `games.html`.

### Key profiles and depth effects

`vendor/shapes.css` (eight key profiles: wrap `.btn.shape-key[data-shape="pill"]` in a `data-ace-shapes` element) and `vendor/effects.css` with `vendor/effects.js` (`data-ace-depth-effects`, `data-positional-light`) are the site's optional files, unmodified.
### Frameless windows

    <header class="ace-titlebar" data-tauri-drag-region>
      <span class="ace-titlebar-title" data-tauri-drag-region>My app</span>
      <div class="ace-cassette ace-window-keys" role="group" aria-label="Window"><div class="cassette-aperture">
        <button data-ace="small ghost" data-glyph="minimize" aria-label="Minimise" id="min"></button>
        <button data-ace="small ghost" data-glyph="maximize" aria-label="Maximise" id="max"></button>
        <button data-ace="small ghost" data-glyph="close" aria-label="Close" id="close"></button>
      </div></div>
    </header>

`ace-window-keys` makes the window keys a cassette at reduced depth (`--ace-cassette-depth: 0.3`) whose keys sit one rim width apart. Any other cassette gets the same rim-width gaps with `class="ace-cassette ace-tight"`.

Keys have no focus outline. Add `class="ace-show-focus"` to `<html>` to bring it back for keyboard users.

The bar drags the window in Electron through `app-region`. Tauri uses the `data-tauri-drag-region` attribute, which needs the `core:window:allow-start-dragging` permission. Wire the three keys to your window API, for example in Tauri 2:

    import { getCurrentWindow } from "@tauri-apps/api/window";
    const win = getCurrentWindow();
    document.getElementById("min").onclick = () => win.minimize();
    document.getElementById("max").onclick = () => win.toggleMaximize();
    document.getElementById("close").onclick = () => win.close();

### Frameworks

React, Svelte, Vue and others can render `<button data-ace>` directly. The helper watches the page and adds the layers to new keys, and puts them back if a framework rewrites a key's text. If you prefer to own the markup, write the layers yourself as the [site guide](https://controls.acemedia.ninja/use/) shows and leave `data-ace` off.

Known limit: `vendor/buttons.js` sets up cassettes once, when the page loads. A cassette added to the page later gets its keys but not the shared rim lighting. Render cassettes in the initial HTML, or load `buttons.js` after your first render.

## Files

| File | What it is |
| --- | --- |
| `vendor/buttons.css`, `vendor/buttons.js` | The Ace Controls Buttons package, release `846c3143be4ec73bd2509f47`, unmodified. `vendor/SOURCE.txt` has the checksums. |
| `vendor/controls.*`, `vendor/games.*`, `vendor/shapes.css`, `vendor/effects.*` | The Controls and Games packages and the optional profiles and effects from the same release, unmodified. |
| `controls.html`, `games.html`, `games-demo.js` | Demo pages for the inputs and the game controls. |
| `ace-app.js` | The helper: `data-ace` keys and `AceControls.app`. |
| `ace-app.css`, `glyphs/` | App page defaults, title bar, round key spacing and pixel glyphs. Optional. |
| `index.html`, `demo.css`, `demo.js` | The demo page. Not needed in your app. |

Licence: free to use in personal and commercial projects.
