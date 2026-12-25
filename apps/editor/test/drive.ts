// What test/browser.mjs loads: the editor, started by its own entry point, then driven
// through its buttons and its stage as a person would, with what happened written down
// for the checks. The document is read from the store, the picture from the canvas.
import { find, node, setProps, walk } from '../src/doc/model.ts';
import { newDocument, openBytes, saveDocument } from '../src/io/files.ts';
import { toArtboard } from '../src/stage/handles.ts';
import { preview } from '../src/stage/preview.ts';
import { store } from '../src/store.ts';

const out: Record<string, unknown> = {};
// Anything the page complains about fails the run: errors, rejections, React's warnings.
const problems: string[] = [];
addEventListener('error', (e) => problems.push(e.message));
addEventListener('unhandledrejection', (e) => problems.push(String(e.reason)));
for (const level of ['error', 'warn'] as const) console[level] = (...args: unknown[]) => void problems.push(args.map(String).join(' '));
// ponytail: the pointer events made here are not a real pointer, which is all that can be
// captured, so capturing does nothing and is not tested; send real ones through Chrome's
// debugging protocol (Input.dispatchMouseEvent) to cover it.
Element.prototype.setPointerCapture = () => {};
// The sounds that start: how long each is, and how loud it is played.
const started: number[][] = [];
const loudness = new WeakMap<AudioNode, AudioParam>();
const connect = AudioNode.prototype.connect as (this: AudioNode, to: AudioNode, ...rest: number[]) => AudioNode;
AudioNode.prototype.connect = function (this: AudioNode, to: AudioNode, ...rest: number[]) {
  if (to instanceof GainNode) loudness.set(this, to.gain);
  return connect.call(this, to, ...rest);
} as typeof AudioNode.prototype.connect;
const start = AudioBufferSourceNode.prototype.start;
AudioBufferSourceNode.prototype.start = function (...args) {
  started.push([Math.round(this.buffer!.duration * 1000), Math.round(loudness.get(this)!.value * 100) / 100]);
  return start.apply(this, args);
};

// A headless browser may have no display to drive requestAnimationFrame: the frames the
// editor asks for are called from here, a 60th of a second apart.
const asked: FrameRequestCallback[] = [];
let clock = 0;
window.requestAnimationFrame = (callback) => asked.push(callback);
const frames = async (count: number) => {
  for (; count > 0; count--) {
    clock += 1000 / 60;
    for (const callback of asked.splice(0)) callback(clock);
    await new Promise((done) => setTimeout(done, 0));
  }
};
/**
 * Real time until `met`, for what the browser does in its own time (drawing the page,
 * sizing the stage, decoding and starting a sound). This page's clock is virtual and
 * runs far ahead of that. A fetch moves it by 10 ms however long the answer takes
 * (measured in the web package's test), and the server takes 100 ms to answer /wait:
 * up to 5 s of real time, then a failure. A sound has 3 s of them before the player's
 * own rule (300 ms by the page's clock) drops it as too late. `each` runs after every wait.
 */
const settle = async (what: string, met: () => boolean, each = async () => {}) => {
  for (let turn = 0; !met(); turn++) {
    if (turn === 50) throw new Error(`waited in vain for ${what}`);
    await fetch('/wait');
    await each();
  }
};
/** The same, with a frame of the editor after every wait: for what it has to draw. */
const until = (what: string, met: () => boolean) => settle(what, met, () => frames(1));
const named = (button: Element) => (button.getAttribute('aria-label') ?? button.textContent ?? '').trim();
const buttons = () => [...document.querySelectorAll('button')].map(named);
const press = async (name: string) => {
  const button = [...document.querySelectorAll('button')].find((b) => named(b) === name);
  if (!button) throw new Error(`there is no button called "${name}" among: ${buttons().join(', ')}`);
  button.click();
  await frames(3);
};
const types = () => [...walk(store.get().doc)].map((node) => node.type);
const stage = () => document.querySelector('canvas')!.parentElement!;
/** Where a point of the artboard is on the page. */
const onPage = (x: number, y: number) => {
  const [{ view }, box] = [store.get(), stage().getBoundingClientRect()];
  return { clientX: box.left + view.x + x * view.zoom, clientY: box.top + view.y + y * view.zoom };
};
/** The color the stage shows at a point of the artboard. */
const pixel = (x: number, y: number) => {
  const canvas = document.querySelector('canvas')!;
  const [at, box] = [onPage(x, y), canvas.getBoundingClientRect()];
  const scale = canvas.width / box.width;
  return [...canvas.getContext('2d')!.getImageData(Math.round((at.clientX - box.left) * scale), Math.round((at.clientY - box.top) * scale), 1, 1).data];
};
/** A tap on the stage, a wait for the sounds that should have started by then, and frames enough for the pad's pulse to end. */
const tap = async (x: number, y: number, sounds: number) => {
  for (const type of ['pointerdown', 'pointerup']) stage().dispatchEvent(new PointerEvent(type, { ...onPage(x, y), bubbles: true }));
  await frames(2);
  await settle(`sound ${sounds}`, () => started.length >= sounds);
  await frames(28);
};

try {
  await import('../src/main.tsx');
  // React draws the editor a moment later. A start that failed is reported in the page instead: pass it on.
  const root = document.getElementById('root')!;
  await until('the editor to appear', () => root.childNodes.length > 0);
  if (!document.querySelector('canvas')) throw new Error(root.textContent ?? '');
  await until('the stage to be sized', () => preview.width > 0);
  await frames(3);
  // The default document: one artboard, 400 x 300, filled #1b1d27.
  out.booted = { title: document.title, types: types(), fill: pixel(200, 150), beside: pixel(-20, 150)[3] };

  // The Layout button puts a Layout in the artboard and selects it; the inspector lists
  // its properties from the runtime's schema, the newest among them; Undo takes it out.
  await press('Layout');
  const inspector = document.querySelector('[aria-label="Inspector"]')!.textContent ?? '';
  out.layout = { types: types(), listed: ['gap', 'paddingLeft', 'wrap'].filter((property) => inspector.includes(property)) };
  await press('Undo');
  out.undone = types();

  // A file with a sound, opened as File > Open does once the dialog has given it the
  // bytes. The preview plays its state machine: a tap on the pad (at the middle of the
  // artboard, 110 across) reports the event and starts its sound; a tap beside it does neither.
  const response = await fetch('/sound.zur');
  if (!response.ok) throw new Error(`sound.zur: ${response.status}; build the examples first (scripts/build-examples.sh)`);
  // (A Lottie animation is told from a document, and in a browser the reason it is not opened is said.)
  const lottie = new TextEncoder().encode('{ "w": 10, "h": 10, "layers": [] }');
  out.lottie = await openBytes('wave.json', lottie, null).then(() => 'opened', (why: Error) => why.message);
  out.rive = await openBytes('hero.RIV', new Uint8Array(), null).then(() => 'opened', (why: Error) => why.message);
  await openBytes('sound.zur', new Uint8Array(await response.arrayBuffer()), null);
  await frames(5);
  out.opened = { title: document.title, pad: pixel(100, 100) };
  await press('Preview the state machine');
  await tap(100, 100, 1);
  await tap(20, 20, 1);
  await tap(100, 100, 2);
  out.previewed = { events: preview.events.map((event) => event.name), started: [...started] };
  // Muted, a tap on the pad still reports its event and starts no sound; unmuted, it does again.
  await press('Mute the preview');
  await tap(100, 100, 2);
  out.muted = { events: preview.events.length, started: started.length };
  await press('Mute the preview');
  await tap(100, 100, 3);
  // Stopped, the stage is for editing again: a tap selects the pad and nothing sounds.
  await press('Stop');
  await tap(100, 100, 3);
  const selected = store.get().selection.map((id) => find(store.get().doc, id)?.props.name);
  out.stopped = { started: started.length, selected, preview: buttons().includes('Preview the state machine') };

  // The timeline's work area: a drag with Shift along the ruler, from a third of the way
  // to two thirds, takes frames 6 to 12 of `pulse` (18 frames, which ends when it has
  // played), and Play goes round those. A click with Shift clears it.
  store.set({ mode: 'animate', bottomTab: 'timeline', bottomOpen: true });
  await frames(3);
  const ruler = document.querySelector('[aria-label="Playhead"]')!;
  // The timeline measures itself when the browser tells it its size: its last tick is then well along.
  await until('the timeline to be sized', () => parseFloat((ruler.lastElementChild as HTMLElement).style.left) > 100);
  const lanes = ruler.parentElement!.getBoundingClientRect();
  // (The lanes have 14 pixels of padding at each end.)
  const on = (type: string, part: number, where: Element = ruler) => where.dispatchEvent(new PointerEvent(type, { clientX: lanes.left + 14 + (lanes.width - 28) * part, clientY: lanes.top + 4, shiftKey: true, bubbles: true }));
  on('pointerdown', 1 / 3);
  on('pointermove', 2 / 3);
  on('pointerup', 2 / 3);
  const area = store.get().workArea;
  // A click with Shift on a track's lane, where it is for selecting keys, leaves it alone.
  const lane = ruler.nextElementSibling!;
  on('pointerdown', 1 / 2, lane);
  on('pointerup', 1 / 2, lane);
  const kept = store.get().workArea !== null;
  // With the playhead outside it (frame 15), Play starts at its first frame.
  store.set({ frame: 15 });
  await press('Play');
  const played = [store.get().frame];
  for (let i = 0; i < 30; i++) {
    await frames(1);
    played.push(store.get().frame);
  }
  // Cleared in the middle of playing (a click with Shift), the animation plays on from
  // where the playhead is, to its end; it does not jump there.
  on('pointerdown', 1 / 2);
  on('pointerup', 1 / 2);
  await frames(1);
  const after = { playing: store.get().playing, frame: store.get().frame };
  await until('the animation to end', () => !store.get().playing);
  out.workArea = { from: area?.from, to: area?.to, kept, start: played[0], within: played.every((f) => f >= 6 && f < 12), laps: played.filter((f, i) => f < played[i - 1]!).length, cleared: store.get().workArea === null, after, end: store.get().frame };

  // A whole-number property is keyed like any other, and steps where a number would
  // glide: a group's `solo`, keyed 0 at frame 0 by the diamond beside it and 10 at frame
  // 9 by changing it there. Where no key is, the inspector shows what the runtime plays:
  // still 0 between the two (a glide would be at 5 or 6), and 10 after the second.
  store.set({ frame: 0 });
  await press('Group');
  await press('Add a solo key at the playhead');
  store.set({ frame: 9 });
  await frames(2);
  const solo = () => document.querySelector<HTMLInputElement>('input[aria-label="solo"]')!;
  solo().dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowUp', shiftKey: true, bubbles: true }));
  await frames(2);
  const track = [...walk(store.get().doc)].find((node) => node.type === 'Track' && node.props.property === 'solo');
  const shown: string[] = [];
  for (const frame of [5, 12]) {
    store.set({ frame });
    await frames(2);
    shown.push(solo().value);
  }
  out.wholeNumber = { keys: track?.children.map((key) => [key.props.frame, key.props.value]), shown };

  // What a nested artboard plays is chosen from its artboard's state machines and
  // animations, or is the first (no `play`), or nothing (`""`, which a text field, emptied,
  // would take for no `play`).
  await openBytes('components.zur', new Uint8Array(await (await fetch('/components.zur')).arrayBuffer()), null);
  const meter = [...walk(store.get().doc)].find((node) => node.props.name === 'cpuMeter')!;
  store.set({ selection: [meter.id] });
  await frames(2);
  const play = () => document.querySelector<HTMLSelectElement>('select[aria-label="play"]')!;
  const offered = [...play().options].map((option) => option.textContent);
  play().value = play().options[1]!.value;
  play().dispatchEvent(new Event('change', { bubbles: true }));
  await frames(2);
  out.play = { offered, chosen: find(store.get().doc, meter.id)?.props.play, shown: play().selectedOptions[0]?.textContent };

  // A Start of an enum Property is one of its Options, shown by name (it says one by name
  // or by position), and chosen is written by position.
  const start = node('Start', { into: 'mode', value: 'busy' });
  const options = [node('Option', { name: 'idle' }), node('Option', { name: 'busy' })];
  const row = node('Artboard', { name: 'Row' }, [node('ViewModel', { name: 'vm' }, [node('Property', { name: 'mode', valueType: 'enum' }, options)])]);
  store.open([node('Artboard', { name: 'Main' }, [node('NestedArtboard', { artboard: 'Row' }, [start])]), row], 'enum.json', null);
  store.set({ selection: [start.id] });
  await frames(2);
  const mode = () => document.querySelector<HTMLSelectElement>('select[aria-label="value"]')!;
  const listed = [...mode().options].map((option) => option.textContent).concat(mode().value);
  mode().value = 'idle';
  mode().dispatchEvent(new Event('change', { bubbles: true }));
  await frames(2);
  out.enumStart = { shown: listed, written: find(store.get().doc, start.id)?.props.value };

  // A selected Joystick shows its box (80 by 40 about (100, 100): 60 to 140 across, 80 to
  // 120 down) and its handle, in the middle; dragged to the box's top right corner the
  // handle is (1, -1), and three quarters across its middle (0.5, 0).
  const stick = node('Joystick', { name: 'stick', x: 100, y: 100, width: 80, height: 40 });
  store.open([node('Artboard', { name: 'Main', width: 200, height: 200 }, [stick])], 'stick.json', null);
  store.set({ selection: [stick.id], mode: 'design', tool: 'select' });
  await frames(3);
  const knob = document.querySelector('[data-handle="joystick"]');
  if (!knob) throw new Error('no joystick handle on the stage');
  const box = stage().getBoundingClientRect();
  const at = { x: Number(knob.getAttribute('cx')) + box.left, y: Number(knob.getAttribute('cy')) + box.top };
  const middle = onPage(100, 100);
  const drag = (type: string, where: { clientX: number; clientY: number }) => (type === 'pointerdown' ? knob : stage()).dispatchEvent(new PointerEvent(type, { ...where, pointerId: 1, bubbles: true }));
  const handle = () => ['handleX', 'handleY'].map((p) => find(store.get().doc, stick.id)?.props[p]);
  drag('pointerdown', { clientX: at.x, clientY: at.y });
  drag('pointermove', onPage(140, 80));
  await frames(2);
  const corner = handle();
  drag('pointermove', onPage(120, 100));
  drag('pointerup', onPage(120, 100));
  await frames(2);
  const across = handle();
  // (One of no size has a box of 100 about its place, its handle at it; one whose handle a
  // source sets shows it, not to be dragged.)
  const free = node('Joystick', { name: 'free', x: 50, y: 60 });
  const steered = node('Joystick', { name: 'led', x: 150, y: 150, width: 40, height: 40, handleSource: 'dot' });
  // (Nor one whose source the runtime cannot read in a box of no size, nor one whose Bind
  // only reads its handle out: those it does not set.)
  const unsized = node('Joystick', { name: 'unsized', x: 20, y: 20, handleSource: 'dot' });
  const read = node('Joystick', { name: 'read', x: 20, y: 180 }, [node('Bind', { property: 'handleX', source: 'x', direction: 'toSource' })]);
  const model = node('ViewModel', {}, [node('Property', { name: 'x', valueType: 'number' })]);
  const sticks = [model, free, steered, unsized, read, node('Node', { name: 'dot', x: 150, y: 150 })];
  store.open([node('Artboard', { name: 'Main', width: 200, height: 200 }, sticks)], 'sticks.json', null);
  store.set({ selection: [free.id] });
  await frames(3);
  const freeKnob = document.querySelector('[data-handle="joystick"]');
  const place = onPage(50, 60);
  const freeAt = freeKnob ? [Math.round(Number(freeKnob.getAttribute('cx')) + box.left - place.clientX), Math.round(Number(freeKnob.getAttribute('cy')) + box.top - place.clientY)] : null;
  store.set({ selection: [steered.id] });
  await frames(3);
  const steeredDraggable = document.querySelector('[data-handle="joystick"]') !== null;
  const draggable: boolean[] = [];
  for (const one of [unsized, read]) {
    store.set({ selection: [one.id] });
    await frames(3);
    draggable.push(document.querySelector('[data-handle="joystick"]') !== null);
  }
  // Bones, which draw nothing, are drawn on the stage: a bone of 80 from (40, 100) and one
  // of 40 on it (from its far end, 120); a press on the second's outline selects it.
  const upper = node('Bone', { name: 'arm', x: 40, y: 100, length: 80 }, [node('Bone', { name: 'hand', length: 40 })]);
  // (A shape under the second, `skin`.)
  const skin = node('Shape', { name: 'skin', x: 130, y: 100 }, [node('Rectangle', { width: 40, height: 20 }), node('Fill', { color: '#ff0000' })]);
  store.open([node('Artboard', { name: 'Main', width: 200, height: 200 }, [skin, upper])], 'bones.json', null);
  store.set({ selection: [] });
  await frames(3);
  const outlines = [...document.querySelectorAll('[data-bone]')];
  const tip = (outlines[1]?.getAttribute('points') ?? '').split(' ').map((p) => p.split(',').map(Number));
  const toArt = (p: number[]) => toArtboard(store.get().view, [p[0]!, p[1]!]).map(Math.round);
  outlines[1]?.dispatchEvent(new PointerEvent('pointerdown', { ...onPage(130, 100), pointerId: 2, bubbles: true }));
  stage().dispatchEvent(new PointerEvent('pointerup', { ...onPage(130, 100), pointerId: 2, bubbles: true }));
  await frames(2);
  const selectedNow = () => store.get().selection.map((id) => find(store.get().doc, id)?.props.name);
  const pressed = selectedNow();
  // (A double click on it keeps it; with Cmd a press reaches through it, to the shape under it.)
  outlines[1]?.dispatchEvent(new MouseEvent('dblclick', { ...onPage(130, 100), bubbles: true }));
  await frames(2);
  const keptBone = selectedNow();
  outlines[1]?.dispatchEvent(new PointerEvent('pointerdown', { ...onPage(130, 100), pointerId: 3, metaKey: true, bubbles: true }));
  stage().dispatchEvent(new PointerEvent('pointerup', { ...onPage(130, 100), pointerId: 3, bubbles: true }));
  await frames(2);
  out.bones = { count: outlines.length, hand: [toArt(tip[0] ?? []), toArt(tip[2] ?? [])], selected: pressed, kept: keptBone, through: selectedNow() };
  // What is typed in the inspector and not entered is not lost: a press on the stage selects
  // another object after it is written, and saving writes it first.
  const [one, two] = ['one', 'two'].map((name, i) => node('Shape', { name, x: 50 + i * 100, y: 50 }, [node('Rectangle', { width: 40, height: 40 }), node('Fill', { color: '#ff0000' })]));
  const keys = [10, 20, 50].map((frame) => node('Key', { frame, value: frame }));
  const spin = node('Animation', { name: 'spin', duration: 60 }, [node('Track', { target: 'one', property: 'y' }, keys)]);
  store.open([node('Artboard', { name: 'Main', width: 200, height: 200 }, [one, two, spin])], 'typed.json', null);
  store.set({ selection: [one.id], mode: 'design', tool: 'select' });
  await frames(3);
  const field = () => document.querySelector<HTMLInputElement>('input[aria-label="x"]')!;
  const type = async (value: string) => {
    field().focus();
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(field(), value);
    field().dispatchEvent(new Event('input', { bubbles: true }));
    await frames(1);
  };
  const xOf = () => find(store.get().doc, one.id)?.props.x;
  await type('61');
  for (const kind of ['pointerdown', 'pointerup']) stage().dispatchEvent(new PointerEvent(kind, { ...onPage(150, 50), pointerId: 4, bubbles: true }));
  await frames(2);
  const typed = { pressed: xOf(), selected: selectedNow() };
  store.set({ selection: [one.id] });
  await frames(2);
  await type('62');
  const click = HTMLAnchorElement.prototype.click;
  HTMLAnchorElement.prototype.click = () => {}; // (Nothing is downloaded.)
  await saveDocument();
  HTMLAnchorElement.prototype.click = click;
  out.typed = { ...typed, saved: xOf(), clean: store.get().doc === store.get().saved };

  // A key dragged past its neighbours is the same button in the same place of the page (one that
  // moves loses the pointer), and a pointer lost ends the drag: an edit after it is a step of its own.
  store.set({ mode: 'animate', bottomTab: 'timeline', bottomOpen: true });
  await frames(3);
  const keyButtons = () => [...document.querySelectorAll<HTMLElement>('button[aria-label^="Key at frame"]')];
  const first = keyButtons()[0]!;
  const from = first.getBoundingClientRect().left;
  const to = from + ((keyButtons()[2]!.getBoundingClientRect().left - from) * 3) / 4;
  const move = (kind: string, clientX: number) => first.dispatchEvent(new PointerEvent(kind, { clientX, pointerId: 5, bubbles: true }));
  move('pointerdown', from);
  move('pointermove', to);
  await frames(2);
  const inPlace = keyButtons()[0] === first;
  move('lostpointercapture', to);
  const frameOf = () => find(store.get().doc, keys[0]!.id)?.props.frame;
  const dropped = frameOf();
  for (const y of [1, 2]) store.edit((doc) => setProps(doc, two.id, { y }));
  store.undo();
  out.keyDrag = { inPlace, dropped, kept: [frameOf(), find(store.get().doc, two.id)?.props.y] };

  // JSON typed in the Source tab is there when the tab is shown again, and is unsaved: a new
  // document asks first (as the desktop app does, whose `confirm` answers with a promise).
  store.set({ mode: 'design', bottomTab: 'source', saved: store.get().doc });
  await frames(2);
  const source = () => document.querySelector<HTMLTextAreaElement>('textarea[aria-label="Document JSON source"]')!;
  Object.getOwnPropertyDescriptor(HTMLTextAreaElement.prototype, 'value')!.set!.call(source(), '{ "draft": 1 }');
  source().dispatchEvent(new Event('input', { bubbles: true }));
  await frames(2);
  const marked = document.title.startsWith('• ');
  store.set({ bottomTab: 'machine' });
  await frames(2);
  store.set({ bottomTab: 'source' });
  await frames(2);
  const draft = source().value;
  let questions = 0;
  let answer = false;
  window.confirm = (async () => (questions++, answer)) as unknown as typeof window.confirm;
  await newDocument();
  const refused = store.get().fileName;
  answer = true;
  await newDocument();
  out.draft = { draft, marked, refused, questions, agreed: store.get().fileName, left: store.get().sourceDraft };

  // An artboard added while the document does not compile (a name twice, referred to) has no
  // picture yet: the stage says why, and nothing throws.
  store.open([node('Artboard', { name: 'Main', width: 200, height: 200 }, [node('Shape', { name: 'one' })])], 'odd.json', null);
  await frames(2);
  const extra = node('Artboard', { name: 'Second', width: 100, height: 100 }, [node('Clip', { source: 'nothing' })]);
  store.edit((doc) => [...doc, extra], { artboardId: extra.id });
  await frames(3);
  out.uncompiled = { error: store.get().error !== null, shown: store.get().artboardId === extra.id };

  out.joystick = { start: [Math.round(at.x - middle.clientX), Math.round(at.y - middle.clientY)], corner, middle: across, free: freeAt, steeredDraggable, draggable };
} catch (e) {
  out.failed = e instanceof Error ? `${e.message}\n${e.stack}` : String(e);
}
out.problems = problems;
document.getElementById('result')!.textContent = JSON.stringify(out);
