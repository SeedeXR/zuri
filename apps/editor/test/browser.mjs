// Runs the editor in headless Chrome (served by Vite) and checks what test/drive.ts saw
// while driving it: that it starts, edits, undoes, opens a file and previews it.
// Needs: built packages (pnpm --filter "@seedexr/*" build) and examples (scripts/build-examples.sh).
//   node apps/editor/test/browser.mjs
import { join } from 'node:path';
import { createServer } from 'vite';
import { checker, measure, same } from '../../../packages/web/test/chrome.mjs';

// The example scenes are the site's public files (/sound.zur); any free port, not the one
// Tauri expects; and nothing is watched (the folder holds the desktop shell's build).
// For the page to let real time pass: see `settle` in drive.ts.
const wait = { name: 'wait', configureServer: (server) => void server.middlewares.use('/wait', (_request, response) => setTimeout(() => response.writeHead(204).end(), 100)) };
const server = await createServer({ plugins: [wait], root: join(import.meta.dirname, '..'), publicDir: '../../examples/dist', appType: 'mpa', logLevel: 'error', server: { host: '127.0.0.1', port: 0, watch: null, hmr: false } });
await server.listen();
const r = await measure(`${server.resolvedUrls.local[0]}test/index.html`).finally(() => server.close());
const check = checker(r);
check(!r.failed, 'the page ran to its end');
check(r.booted.title === 'Untitled.json · Zuri' && same(r.booted.types, ['Artboard', 'Fill']), 'the editor starts with the default document');
check(same(r.booted.fill, [0x1b, 0x1d, 0x27, 255]) && r.booted.beside === 0, 'the stage draws the artboard, and nothing beside it');
check(same(r.layout.types, ['Artboard', 'Fill', 'Layout']) && same(r.layout.listed, ['gap', 'paddingLeft', 'wrap']), 'the Layout button adds a Layout, and the inspector lists its properties from the schema');
check(same(r.undone, ['Artboard', 'Fill']), 'Undo takes it out again');
check(r.lottie.startsWith('this is a Lottie animation') && r.rive.startsWith('this is a Rive file'), `a Lottie file is told from a document, and a Rive file by its name: ${r.lottie} / ${r.rive}`);
check(r.opened.title === 'sound.json · Zuri' && same(r.opened.pad, [0x4f, 0x7c, 0xff, 255]), 'a .zur file opens and is drawn');
check(same(r.previewed.events, ['tapped', 'tapped']), 'the preview plays the state machine: a tap on the pad reports its event, a tap beside it none');
check(same(r.previewed.started, [[60, 0.8], [60, 0.8]]), 'and starts the event\'s sound at its volume, once per tap');
check(r.muted.events === 3 && r.muted.started === 2, 'muted, a tap reports the event and starts no sound');
check(r.stopped.started === 3 && same(r.stopped.selected, ['pad']) && r.stopped.preview, 'unmuted it sounds again; stopped, a tap selects the pad and starts no sound');
check(r.workArea.from === 6 && r.workArea.to === 12 && r.workArea.kept && r.workArea.within && r.workArea.laps >= 3, 'a drag with Shift on the timeline\'s ruler sets a work area (a click with Shift on a lane leaves it), and Play goes round it');
check(r.workArea.start >= 6 && r.workArea.start < 9, `with the playhead outside it, Play starts at its first frame (frame ${r.workArea.start} after the first frames)`);
check(r.workArea.cleared && r.workArea.after.playing && r.workArea.after.frame < 13 && r.workArea.end === 18, `a click with Shift clears it, and the animation plays on from the playhead to its end (${JSON.stringify(r.workArea.after)}, then ${r.workArea.end})`);
check(JSON.stringify(r.wholeNumber) === JSON.stringify({ keys: [[0, 0], [9, 10]], shown: ['0', '10'] }), `a whole-number property is keyed by its diamond and by changing it, and the runtime steps between its keys (${JSON.stringify(r.wholeNumber)})`);
check(JSON.stringify(r.play) === JSON.stringify({ offered: ['The first', 'Nothing', 'logic', 'pop'], chosen: '', shown: 'Nothing' }), `a nested artboard plays the first, nothing, or one of its artboard's by name, chosen in the inspector (${JSON.stringify(r.play)})`);
check(JSON.stringify(r.enumStart) === JSON.stringify({ shown: ['idle', 'busy', 'busy'], written: 0 }), `a Start of an enum is one of its Options, shown by name and written by position (${JSON.stringify(r.enumStart)})`);
check(
  JSON.stringify(r.bones) === JSON.stringify({ count: 2, hand: [[120, 100], [160, 100]], selected: ['hand'], kept: ['hand'], through: ['skin'] }),
  `bones are drawn on the stage, each from its start to its far end; a press on one selects it, a double click keeps it, and Cmd reaches through it (${JSON.stringify(r.bones)})`,
);
check(
  JSON.stringify(r.joystick) === JSON.stringify({ start: [0, 0], corner: [1, -1], middle: [0.5, 0], free: [0, 0], steeredDraggable: false, draggable: [true, true] }),
  `a Joystick's handle is on the stage where it is (one of no size too), and dragged sets handleX and handleY, but not where a source sets it (${JSON.stringify(r.joystick)})`,
);
check(
  same(r.typed, { pressed: 61, selected: ['two'], saved: 62, clean: true }),
  `a value typed in the inspector is written before a press on the stage selects another object, and before saving (${JSON.stringify(r.typed)})`,
);
check(r.keyDrag.inPlace && r.keyDrag.dropped > 20 && r.keyDrag.dropped < 50 && same(r.keyDrag.kept, [r.keyDrag.dropped, 1]), `a key dragged past another keeps its place in the page, and losing the pointer ends the drag's undo step (${JSON.stringify(r.keyDrag)})`);
check(
  same(r.draft, { draft: '{ "draft": 1 }', marked: true, refused: 'typed.json', questions: 2, agreed: 'Untitled.json', left: null }),
  `JSON typed in the Source tab outlives the tab, is marked unsaved in the title, and a new document asks before letting it go, waiting for the answer (${JSON.stringify(r.draft)})`,
);
check(r.uncompiled.error && r.uncompiled.shown, `an artboard added while the document does not compile is shown without a picture (${JSON.stringify(r.uncompiled)})`);
check(same(r.problems, []), 'the page reported no error or warning');
console.log('editor browser checks passed');
