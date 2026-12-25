// Scripts of a page share one scope, so no two may declare the same name. Run: node --test rig/tests
const test = require('node:test');
const assert = require('node:assert');
const fs = require('node:fs');
const path = require('node:path');
const ui = path.join(__dirname, '..', 'ui');

for (const page of ['index.html', 'popup.html']) test(`${page}: every script loads and no name is declared twice`, () => {
  const files = [...fs.readFileSync(path.join(ui, page), 'utf8').matchAll(/<script(?! defer)[^>]*src="([^"]+)"/g)].map((m) => m[1]);
  const seen = new Map();
  for (const f of files) {
    const text = fs.readFileSync(path.join(ui, f), 'utf8');
    new Function(text.replace(/^\(async function init/m, '(async function init'));
    for (const [, name] of text.matchAll(/^(?:async )?(?:const|let|class|function\*?) +([A-Za-z_$][\w$]*)/gm)) {
      assert.ok(!seen.has(name), `${name} is in ${seen.get(name)} and in ${f}`);
      seen.set(name, f);
    }
  }
  assert.ok(files.length > 4);
});
