// Runs test/browser.html in headless Chrome and checks what it measured: the canvas player,
// pointer input, data binding, events, WebGL2 shader paints, text, 3D, the custom element.
// Needs: built package (pnpm --filter @seedexr/zuri build) and examples (scripts/build-examples.sh).
//   node packages/web/test/browser.mjs
import { readFile } from 'node:fs';
import { createServer } from 'node:http';
import { extname, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { checker, measure, same } from './chrome.mjs';

const repo = fileURLToPath(new URL('../../..', import.meta.url));

// The repository over HTTP: modules and wasm need real MIME types, which file:// does not give.
const TYPES = { '.html': 'text/html', '.js': 'text/javascript', '.mjs': 'text/javascript', '.css': 'text/css', '.json': 'application/json', '.wasm': 'application/wasm', '.svg': 'image/svg+xml', '.png': 'image/png' };
const server = createServer((request, response) => {
  // For the page to let real time pass: see `settle` in browser.html.
  if (request.url === '/wait') return void setTimeout(() => response.writeHead(204).end(), 100);
  const file = resolve(repo, '.' + decodeURIComponent(new URL(request.url, 'http://x').pathname));
  if (!file.startsWith(resolve(repo) + sep)) return response.writeHead(403).end();
  readFile(file, (error, bytes) => {
    if (error) return response.writeHead(404).end();
    response.writeHead(200, { 'content-type': TYPES[extname(file)] ?? 'application/octet-stream' }).end(bytes);
  });
});
await new Promise((done) => server.listen(0, '127.0.0.1', done));
const r = await measure(`http://127.0.0.1:${server.address().port}/packages/web/test/browser.html`).finally(() => server.close());
const check = checker(r);
check(r.ok, `the page ran to its end (it got to ${r.reached ?? 'before the GPU checks'}${r.error ? `: ${r.error}` : ''}; the page's clock at each: ${JSON.stringify(r.clock)})`);
check(same(r.buttonSize, [320, 160]), 'canvas backing store follows CSS size');
check(same(r.buttonIdle, [0x4f, 0x7c, 0xff, 255]), 'button renders its blue');
check(r.clicks === 1 && r.hover === true, 'pointer events reach listeners (hover, click)');
check(same(r.events, ['clicked']), 'the click event is reported once');
check(same(r.keys, [true, false, true, false, 2]), 'Enter on the focused canvas presses the button once; other keys and shortcuts pass through');
check(same(r.gamepad, [1, 0.5, -0.25, false]), `the player reports the page's gamepads: a first press, the stick, the pad gone (${JSON.stringify(r.gamepad)})`);
check(same(r.elementKeys, [true, 1]), '<zuri-player> takes keys on itself (its canvas is in a shadow root)');
check(same(r.elementEvents, [['clicked', 'clicked', '']]), `<zuri-player> dispatches an event with its name and its report (${JSON.stringify(r.elementEvents)})`);
check(same(r.fingers, [7, true]), `a second finger and another mouse button are not the scene's (${r.fingers}: clicks, hover)`);
check(same(r.wheel, [[true, 17], [true, 33], [true, 0], [false, 0], [false, 0]]), `the wheel scrolls a list by pixels and by lines and is the page's at the list's end and with Ctrl (${JSON.stringify(r.wheel)})`);
check(same(r.wheelPixels, [[16, 32], [300, 200]]), `a line of the wheel is 16 pixels, a page the size given, across and down (${JSON.stringify(r.wheelPixels)})`);
check(
  same(r.slider, [40, 70, 100, 100, 20, 20, [0xf1, 0xf1, 0xf1, 255], [0x26, 0x2a, 0x3a, 255]]),
  `a slider's thumb goes with the pointer, and its value is kept in range (${JSON.stringify(r.slider)})`,
);
check(r.listPixels === 480 && same(r.slop, [3, 3, 3, 7]), `at two pixels to the CSS pixel (${r.listPixels} across), a press scrolls a list after 4 CSS pixels with a mouse and 10 with a finger or a pen (${r.slop})`);
check(
  Math.abs(r.pages[0] - 56) < 0.01 && r.pages[1] > 57 && r.pages[1] < 100 && Math.abs(r.pages[2] - 420) < 0.01 && same(r.pages.slice(3), [[255, 255, 255, 255], [0x26, 0x2a, 0x3a, 255]]),
  `a list let go of goes on by itself and comes to rest at a card, and what is bound to how far it is follows (${JSON.stringify(r.pages)})`,
);
check(!same(r.buttonRecolored.slice(0, 3), r.buttonIdle.slice(0, 3)) && r.buttonRecolored[0] > 200, 'setColor recolors through the binding');
check(r.shaderRequests === 1, 'the scene asks the host for one shader texture');
check(!same(r.shaderLater, [0x5b, 0x3d, 0xf5, 255]), 'WebGL2 drew the shader (not the fallback color)');
check(!same(r.shaderLater, r.shaderEarly), 'the shader animates with time');
check(same(r.shaderOutsideCard, [0x0e, 0x10, 0x16, 255]), 'the shader is clipped to its shape');
check(same(r.shaderDotOnTop.slice(0, 3), [255, 255, 255]), 'vector content still draws over the shader');
check(r.textInk > 1000 && r.textInkLonger > r.textInk + 500, 'text renders and follows its bound string');
check(r.modelCentre[3] === 255, 'the 3D model renders');
check(same(r.links.asked, [['site', 'https://example.org/', 'blank'], ['mail', 'mailto:hello@example.org', 'self']]), `an event says what address it asks for: ${JSON.stringify(r.links.asked)}`);
check(same(r.links.opened, [['https://example.org/', '_blank', 'noopener'], ['https://example.org/', '_blank', 'noopener']]), `the player opens a page's address where it was told it may (by its option, and by the element's attribute), and nothing else: ${JSON.stringify(r.links.opened)}`);
check(same(r.soundAssets, [2690]), 'the file hands over its sound');
check(same(r.soundBeforeTouch, [1, 0]), 'before anyone has touched the page an event is reported and its sound is not played');
check(same(r.sounds.heard, ['tapped', 'tapped', 'tapped', 'tapped']), 'each tap reports the event');
check(same(r.ownSound, [[5000, 0.5]]) && same(r.ownStopped, [1, 1, 1]), '`Sounds` on its own plays a sound asked for while it is decoding (and none for an unknown id), and `stop` cuts it off once');
check(same(r.sounds.started, [[60, 0.8], [60, 0.8]]), 'the player plays the event\'s sound at its volume, once per tap (nothing held over), and not while muted');
check(same(r.typist, ['textarea', true, null, 'true']), `a press on a TextInput gives the page's focus to a text box, which a screen reader finds only then: ${JSON.stringify(r.typist)}`);
check(same(r.pausedInEvent, [1, false, 0]), `pause() called from onEvent ends the frame loop (${JSON.stringify(r.pausedInEvent)}: ticks before, playing, ticks after)`);
check(same(r.pausedResize, [0x4f, 0x7c, 0xff, 255]), `a paused player resized draws its picture again (${r.pausedResize})`);
check(same(r.overtaken, ['AbortError', 'AbortError', [0x4f, 0x7c, 0xff, 255]]), `a load given up rejects, and draws nothing on the canvas (${JSON.stringify(r.overtaken)})`);
check(r.oneContext === true, 'the shaders of all players the CPU draws share one WebGL context');
check(
  same(r.sharedShader, [[255, 255, 255, 255, 255, 255, 255, 255], [255, 255, 255, 255, 0, 0, 0, 0], true]),
  `there, what a shader discards is clear, not what another drew; and a context refused once is asked for again (${JSON.stringify(r.sharedShader)})`,
);
check(
  !same(r.pausedShader[0], [0x5b, 0x3d, 0xf5, 255]) && !same(r.pausedShader[1], r.pausedShader[0]) && !same(r.pausedShader[2], r.pausedShader[1]),
  `a paused player shows its shader at once, and one whose context was lost goes on (${JSON.stringify(r.pausedShader)})`,
);
check(same(r.letGo, [true, false, true, false]), `a key let go of with Shift or Ctrl down is let go of in the scene (${r.letGo})`);
check(same(r.bare, [600, 300, 300, 1]), `a canvas with no CSS size stays the size it was on a dense screen, and it is said once (${r.bare})`);
check(r.refused[0].includes('nowhere') && r.refused[1].includes('is not a color') && r.refused[2] === 1, `a player that cannot be made says why and frees its file (${JSON.stringify(r.refused)})`);
check(same(r.elementLoads, [1, ['load', 'load']]), `<zuri-player> loads once for its attributes, and says nothing of a load it gave up (${JSON.stringify(r.elementLoads)})`);
check(same(r.atCaret, [true, true]), `the text box is at the caret, and follows it: ${JSON.stringify(r.atCaret)}`);
check(r.typed === 'hé日', `what is typed in it (and composed) is the field's: ${JSON.stringify(r.typed)}`);
check(same(r.tabbed, ['send', true]), `Tab from the field moves the scene's focus on, and it stays: ${JSON.stringify(r.tabbed)}`);
check(r.byCode === true, 'a TextInput focused from code has the text box focused at the next frame');
check(same(r.kept, [true, false, true]), `nor does it take the page's focus from a field of the page's own, then or later: ${JSON.stringify(r.kept)}`);
check(r.typedAway === true, 'a press off the field takes the focus from the text box');
check(r.cancelled === 0, `a sound stopped before it could start does not start: ${r.cancelled}`);
check(same(r.looped, [2, true, [true, false]]), `a sound played twice as fast, over and over, and stopped by its id (not by another's): ${JSON.stringify(r.looped)}`);
check(r.scripted?.[0] === '6', `a file with a script plays, the script run in the page's sandbox: ${JSON.stringify(r.scripted)}`);
check(
  // (Color burn divides by its color: a gradient under it undithered, a level off, was 7 off.)
  ['badge', 'card', 'hello', 'blends'].every((name) => r.gpu[name][0] && r.gpu[name][1] > 0 && r.gpu[name][2] <= 2) && r.gpu.pictures?.[0] && r.gpu.pictures[2] === 0,
  `a frame drawn by WebGL2 from its stream is as the CPU draws it, every blend mode and a dithered gradient, within 2 levels; an image stretched and seen through, exactly (${JSON.stringify(r.gpu)})`,
);
// (Measured 2026-12-10, Chrome on the M4: no pixel more than 24 apart, 2 at the most; an edge's
// pixels may round otherwise on another GPU: 0.5 % of them allowed.)
check(r.gpuModel?.[0] === 1 && r.gpuModel[1] <= r.gpuModel[3] / 200, `a WebGL2 player draws a 3D model on the GPU (a request of its triangles) as the CPU draws it (${JSON.stringify(r.gpuModel)}: requests, pixels more than 24 apart, the most apart, of how many)`);
check(r.gpuShader?.[0] === 0 && r.gpuShader[1] === 0 && r.gpuShader[2] === 1 && r.gpuShader[3] <= 2 && !same(r.gpuShader[4], [0x5b, 0x3d, 0xf5, 255]), `a WebGL2 player draws a shader paint in place, from its first frame, no frame of the CPU's and no pixels read back, as the CPU draws it read back (${JSON.stringify(r.gpuShader)})`);
check(same(r.gpuWide, [true, 20, [0x20, 0x20, 0x20, 255]]), `a WebGL2 player wider than its GPU draws is held to it, both sides alike, and draws (${JSON.stringify(r.gpuWide)})`);
check(
  r.gpuPlayer.badge[1] <= 2 && r.gpuPlayer.badge[2] === 0 && r.gpuPlayer.hello[1] <= 2 && r.gpuPlayer.hello[2] === 0 && r.gpuPlayer.restored <= 2
    && r.gpuPlayer.slices[0] && r.gpuPlayer.slices[1] <= 2 && r.gpuPlayer.slices[2] === 0
    && r.gpuPlayer.refused[0] && r.gpuPlayer.refused[1] === 0 && r.gpuPlayer.refused[2] === 1,
  `a player with renderer 'webgl2' draws frames with the GPU (the CPU drawing none), a nine-sliced image too, within 2 levels (and so after its context is lost and given back), and one the GPU refuses with the CPU, exactly (${JSON.stringify(r.gpuPlayer)})`,
);
check(r.elementBackground[3] === 255, '<zuri-player> loads and renders');
check(r.destroyed, 'pause() stops the loop and destroy() releases without error');
console.log('browser checks passed');
