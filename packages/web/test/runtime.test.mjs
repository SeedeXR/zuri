// Runs the built package against the wasm runtime in Node: the same scenarios as the
// native tests, plus a pixel comparison against the native goldens (wasm == native).
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { inflateSync } from 'node:zlib';
import { loadRuntime, parseColor, formatColor } from '../dist/index.js';

const repo = new URL('../../../', import.meta.url);
const read = (path) => readFileSync(new URL(path, repo));
const editor = await loadRuntime(new URL('../dist/zuri-editor.wasm', import.meta.url));

/** Minimal PNG reader (8-bit RGBA, non-interlaced), enough for our own goldens. */
function decodePng(bytes) {
  let offset = 8;
  let width = 0, height = 0;
  const idat = [];
  while (offset < bytes.length) {
    const len = bytes.readUInt32BE(offset);
    const type = bytes.toString('latin1', offset + 4, offset + 8);
    const data = bytes.subarray(offset + 8, offset + 8 + len);
    if (type === 'IHDR') {
      width = data.readUInt32BE(0);
      height = data.readUInt32BE(4);
      assert.deepEqual([data[8], data[9], data[12]], [8, 6, 0], 'golden must be 8-bit RGBA, non-interlaced');
    } else if (type === 'IDAT') idat.push(data);
    offset += 12 + len;
  }
  const raw = inflateSync(Buffer.concat(idat));
  const stride = width * 4;
  const out = new Uint8Array(stride * height);
  for (let y = 0; y < height; y++) {
    const filter = raw[y * (stride + 1)];
    for (let i = 0; i < stride; i++) {
      const x = raw[y * (stride + 1) + 1 + i];
      const a = i >= 4 ? out[y * stride + i - 4] : 0;
      const b = y > 0 ? out[(y - 1) * stride + i] : 0;
      const c = i >= 4 && y > 0 ? out[(y - 1) * stride + i - 4] : 0;
      const p = a + b - c;
      const paeth = Math.abs(p - a) <= Math.abs(p - b) && Math.abs(p - a) <= Math.abs(p - c) ? a : Math.abs(p - b) <= Math.abs(p - c) ? b : c;
      out[y * stride + i] = (x + [0, a, b, (a + b) >> 1, paeth][filter]) & 255;
    }
  }
  return { width, height, pixels: out };
}

function assertMatchesGolden(name, pixels, width, height) {
  const golden = decodePng(read(`crates/zuri-core/tests/golden/${name}.png`));
  assert.deepEqual([golden.width, golden.height], [width, height]);
  let off = 0;
  for (let i = 0; i < pixels.length; i++) if (Math.abs(pixels[i] - golden.pixels[i]) > 3) off++;
  assert.ok(off * 2000 < pixels.length, `${name}: ${off} channel values differ from the native golden`);
}

test('colors convert both ways', () => {
  assert.equal(parseColor('#f53'), 0xffff5533);
  assert.equal(parseColor('#11223344'), 0x44112233);
  assert.equal(formatColor(0xff112233), '#112233');
  assert.equal(formatColor(0x44112233), '#11223344');
  assert.throws(() => parseColor('red'), /not a color/);
});

test('compile, load, inspect', () => {
  assert.ok(editor.canCompile);
  const zur = editor.compile(read('examples/hello.json').toString());
  assert.equal(String.fromCharCode(...zur.subarray(0, 4)), 'ZURI');
  const file = editor.load(zur);
  assert.deepEqual(file.artboards, ['Hello']);
  const inst = file.instantiate('Hello');
  assert.deepEqual([inst.width, inst.height], [400, 300]);
  assert.deepEqual(inst.animations, ['bounce']);
  assert.throws(() => file.instantiate('Nope'), /no artboard "Nope"/);
  assert.throws(() => inst.play('nope'), /nothing to play/);
  // Source survives a round trip through the binary format.
  assert.deepEqual(editor.compile(editor.decompile(zur)), zur);
  inst.free();
  file.free();
});

test('enum properties, binds that write back, change listeners', () => {
  const zur = editor.compile(
    JSON.stringify({
      zuri: 1,
      children: [
        {
          type: 'Artboard',
          width: 10,
          height: 10,
          children: [
            {
              type: 'ViewModel',
              children: [
                { type: 'Property', name: 'mode', valueType: 'enum', value: 1, children: ['idle', 'busy', 'done'].map((name) => ({ type: 'Option', name })) },
                { type: 'Property', name: 'label', valueType: 'string' },
              ],
            },
            { type: 'Event', name: 'modeChanged' },
            { type: 'Text', children: [{ type: 'Bind', source: 'mode', property: 'text', format: 'now {}' }, { type: 'Bind', source: 'label', property: 'text', direction: 'toSource' }] },
            { type: 'StateMachine', children: [{ type: 'Listener', event: 'change', with: 'mode', emit: 'modeChanged' }, { type: 'Listener', event: 'keyDown', key: 'ArrowRight', input: 'mode', action: 'add', value: 1 }] },
          ],
        },
      ],
    }),
  );
  const inst = editor.load(zur).instantiate();
  inst.play();
  assert.deepEqual(inst.properties, [{ name: 'mode', type: 'enum', options: ['idle', 'busy', 'done'] }, { name: 'label', type: 'string' }]);
  assert.deepEqual([inst.getString('mode'), inst.getNumber('mode')], ['busy', 1]);
  inst.setString('mode', 'done');
  assert.throws(() => inst.setString('mode', 'nope'));
  inst.advance(0);
  assert.deepEqual([inst.getNumber('mode'), inst.getString('label'), inst.events()], [2, 'now done', ['modeChanged']]);
  // A key the scene listens for is handled (and the enum stays on its last Option); another is not.
  assert.deepEqual([inst.key('ArrowRight', true), inst.key('ArrowLeft', true), inst.getNumber('mode')], [true, false, 2]);
  inst.free();
});

test('a file says which scripts may run, as a native host does', () => {
  const file = editor.load(editor.compile(read('examples/hello.json').toString()));
  for (const choice of ['off', 'signed', 'source']) file.setScripts(choice);
  assert.throws(() => file.setScripts('some'), /no such choice of scripts/);
  file.trustScriptKey('ab'.repeat(32));
  assert.throws(() => file.trustScriptKey('abc'), /64 hex digits/);
  assert.throws(() => file.trustScriptKey('zz'.repeat(32)), /64 hex digits/);
  file.setScriptLimits({ callMs: 50, frameMs: 4, memoryMb: 32 });
  file.setScriptLimits({});
  file.setScriptLimits();
  assert.throws(() => file.setScriptLimits({ callMs: 0 }), /more than 0/);
  assert.throws(() => file.setScriptLimits({ memoryMb: 1.5 }), /whole numbers/);
  file.free();
});

test('the keyboard focus goes round by Tab and leaves at the end', () => {
  const zur = editor.compile(`{ "zuri": 1, "children": [ { "type": "Artboard", "width": 10, "height": 10, "children": [
    { "type": "ViewModel", "children": [ { "type": "Property", "name": "n", "valueType": "number" } ] },
    { "type": "Node", "name": "a", "children": [ { "type": "Focus" } ] },
    { "type": "Node", "name": "b", "children": [ { "type": "Focus" } ] },
    { "type": "StateMachine", "children": [ { "type": "Layer", "children": [ { "type": "State", "name": "idle" } ] },
      { "type": "Listener", "event": "keyDown", "key": "Enter", "target": "b", "input": "n", "action": "add", "value": 1 } ] } ] } ] }`);
  const file = editor.load(zur);
  const inst = file.instantiate();
  inst.play();
  assert.equal(inst.focused(), '');
  assert.deepEqual([inst.focusNext(), inst.focused(), inst.focusNext(), inst.focused()], [true, 'a', true, 'b']);
  assert.ok(inst.key('Enter', true) && inst.getNumber('n') === 1);
  assert.deepEqual([inst.focusNext(), inst.focused(), inst.focusNext(true), inst.focused()], [false, '', true, 'b']);
  assert.deepEqual([inst.focus('a'), inst.focused(), inst.focus('nope'), inst.focus(null), inst.focused()], [true, 'a', false, true, '']);
  // (Both at the origin: from a, nothing is to the right; from nothing, the first.)
  assert.deepEqual([inst.focusToward(1, 0), inst.focused(), inst.focusToward(1, 0), inst.focused()], [true, 'a', false, 'a']);
  inst.free();
  file.free();
});

test('errors carry the JSON path and the fix', () => {
  assert.throws(() => editor.compile('{"children":[{"type":"Artboard","colour":"red"}]}'), /children\[0\]\.colour.*no property/);
  assert.throws(() => editor.load(new Uint8Array([1, 2, 3])), /not a \.zur file/);
  const schema = editor.schema();
  assert.ok(schema.types.some((t) => t.type === 'StateMachine'));
});

test('wasm renders the same pixels as the native goldens', () => {
  const inst = editor.load(editor.compile(read('examples/hello.json').toString())).instantiate();
  inst.play('bounce');
  assert.equal(inst.advance(0), true);
  assertMatchesGolden('hello_t0', inst.render(400, 300), 400, 300);
  for (let i = 0; i < 64; i++) inst.advance(1 / 64);
  assertMatchesGolden('hello_t1', inst.render(400, 300), 400, 300);
});

test('seek, property read-back and layer states', () => {
  const hello = editor.load(editor.compile(read('examples/hello.json').toString())).instantiate();
  assert.throws(() => hello.seek(1), /playAnimation/);
  hello.playAnimation('bounce');
  hello.seek(1);
  hello.advance(0);
  assertMatchesGolden('hello_t1', hello.render(400, 300), 400, 300); // the same frame as 64 steps of 1/64 s
  assert.throws(() => hello.playStateMachine('bounce'), /no state machine named/);
  assert.throws(() => hello.playAnimation('nope'), /no animation named/);

  const button = editor.load(editor.compile(read('examples/button.json').toString())).instantiate();
  assert.deepEqual(button.layerStates, []);
  assert.deepEqual(button.declaredEvents, ['clicked']);
  button.playStateMachine('Button');
  button.advance(0);
  button.render(320, 160);
  assert.ok(button.layerStates.length > 0 && button.layerStates.every((id) => id !== null));
  const types = editor.schema().types;
  const key = (type, name) => types.find((t) => t.type === type).properties.find((p) => p.name === name).key;
  const [X, COLOR] = [key('Shape', 'x'), key('Fill', 'color')];
  assert.deepEqual([X, types.find((t) => t.type === 'Shape').scene, types.find((t) => t.type === 'Transition').properties.find((p) => p.name === 'to').target], [3, true, 'State']);
  const hit = button.hitTest(160, 80);
  assert.equal(typeof button.property(hit, X), 'number');
  assert.equal(button.propertyColor(hit, COLOR), null, 'a Shape has no color: its Fill does');
  assert.equal(button.propertyColor(hit, X), null, 'x is not a color');
  assert.equal(button.property(0xfffffff0, X), null);
});

test('state machine, pointer input, data binding and events', () => {
  // (The button, with an address on its event: what an event asks to have opened is in its report.)
  const linked = read('examples/button.json').toString().replace('"name": "clicked"', '"name": "clicked", "url": "https://example.org/a", "urlTarget": "top"');
  const inst = editor.load(editor.compile(linked)).instantiate();
  inst.play();
  assert.deepEqual(inst.stateMachines, ['Button']);
  assert.deepEqual(inst.properties.map((p) => p.type), ['boolean', 'boolean', 'number', 'color', 'trigger']);

  inst.advance(0);
  assertMatchesGolden('button_idle', inst.render(320, 160), 320, 160);
  let active = true;
  for (let i = 0; i < 30; i++) active = inst.advance(1 / 60);
  assert.equal(active, false, 'an idle scene settles, so hosts can skip rendering');

  inst.pointer('move', 160, 80);
  assert.equal(inst.getBoolean('hover'), true);
  inst.pointer('down', 160, 80);
  inst.pointer('up', 160, 80);
  assert.equal(inst.getNumber('clicks'), 1);
  for (let i = 0; i < 60; i++) inst.advance(1 / 60);
  assert.deepEqual(inst.reports(), [{ name: 'clicked', from: '', sound: null, volume: 1, pitch: 1, loop: false, stops: false, url: 'https://example.org/a', target: 'top' }]);
  assert.deepEqual(inst.events(), []);

  assertMatchesGolden('button_checked', inst.render(320, 160), 320, 160);

  inst.setColor('accent', '#ff3366');
  assert.equal(inst.getColor('accent'), '#ff3366');
  assert.equal(inst.advance(0), true);
  const px = inst.render(320, 160);
  assert.deepEqual([...px.subarray((80 * 320 + 100) * 4, (80 * 320 + 100) * 4 + 4)], [0xff, 0x33, 0x66, 0xff]);
  assert.throws(() => inst.setNumber('missing', 1), /no view-model property "missing". Properties: hover/);

  // Fit and alignment: at its own size in the bottom right corner, then centered.
  const at = (pixels, x, y) => [...pixels.subarray((y * 640 + x) * 4, (y * 640 + x) * 4 + 4)];
  const corner = inst.render(640, 320, { fit: 'none', align: 'bottomRight' });
  assert.deepEqual([at(corner, 420, 240), at(corner, 100, 80)], [[0xff, 0x33, 0x66, 0xff], [0, 0, 0, 0]]);
  assert.deepEqual(at(inst.render(640, 320, { fit: 'scaleDown' }), 260, 160), [0xff, 0x33, 0x66, 0xff]);

  // Editor helpers.
  inst.render(640, 320, { view: [2, 0, 0, 2, 0, 0] });
  const hit = inst.hitTest(320, 160);
  assert.notEqual(hit, null);
  const box = inst.bounds(hit);
  assert.ok(box[0] < 160 && box[2] > 160);
  assert.equal(inst.hitTest(2, 2), null);
  inst.free();
});

test('a nested artboard\'s view model is reached by path', () => {
  // examples/components.json: two Meters nested in a Dashboard as cpuMeter and memoryMeter.
  const file = editor.load(editor.compile(read('examples/components.json').toString()));
  const inst = file.instantiate();
  inst.play();
  inst.advance(0);
  // The Dashboard binds its `cpu` (0.35) into the first Meter's `level`: read there.
  assert.ok(Math.abs(inst.getNumber('cpuMeter/level') - 0.35) < 1e-6);
  assert.deepEqual([inst.propertyType('cpuMeter/level'), inst.propertyType('cpuMeter/tint'), inst.propertyType('cpu'), inst.propertyType('nobody/level')], ['number', 'color', 'number', null]);
  assert.throws(() => inst.getNumber('nobody/level'), /no view-model property "nobody\/level" \(a path/);
  // A trigger fired in a Meter is heard there (it plays `pop`, whose Cue at the end,
  // 0.3 s on, reports `bumped`), and the event comes up to the host.
  inst.events();
  inst.fire('cpuMeter/bump');
  inst.advance(0);
  inst.advance(0.2);
  inst.advance(0.2);
  assert.deepEqual(inst.events(), ['bumped']);
  inst.free();

  // Written: a property that nothing binds into keeps what the host gave it, in that copy only.
  const scene = `{ "zuri": 1, "children": [
    { "type": "Artboard", "name": "Main", "children": [
      { "type": "NestedArtboard", "name": "card", "artboard": "Card" }, { "type": "NestedArtboard", "name": "other", "artboard": "Card" } ] },
    { "type": "Artboard", "name": "Card", "children": [ { "type": "ViewModel", "name": "vm", "children": [
      { "type": "Property", "name": "title", "valueType": "string", "value": "one" },
      { "type": "Property", "name": "size", "valueType": "enum", "children": [ { "type": "Option", "name": "small" }, { "type": "Option", "name": "large" } ] } ] } ] } ] }`;
  const cards = editor.load(editor.compile(scene)).instantiate();
  cards.play();
  cards.setString('card/title', 'two');
  cards.advance(0);
  cards.advance(1 / 60);
  assert.deepEqual([cards.getString('card/title'), cards.getString('other/title')], ['two', 'one']);
  // An empty string is a string; a name that is not there is an error, as for the other getters.
  cards.setString('card/title', '');
  assert.equal(cards.getString('card/title'), '');
  assert.throws(() => cards.getString('card/titel'), /no view-model property "card\/titel"/);
  assert.throws(() => cards.getString('titel'), /no view-model property "titel"\. Properties/);
  // What a nested artboard has to set is listed by its path; the outer one here has nothing.
  assert.deepEqual(cards.propertiesIn('card'), [{ name: 'title', type: 'string' }, { name: 'size', type: 'enum', options: ['small', 'large'] }]);
  assert.deepEqual([cards.properties, cards.propertiesIn('nobody'), cards.propertiesIn('card/title')], [[], [], []]);
  cards.free();
});

test('the host says how far a press may go before it scrolls', () => {
  // The engines' fixture: a Layout 50 tall that holds 200, whose `scrolled` says how far it has gone.
  const inst = editor.load(editor.compile(read('integrations/unreal/fixtures/scroll.json').toString())).instantiate();
  inst.play();
  inst.advance(0);
  // No render yet: a pixel is a unit of the artboard. A press that goes 6 pixels up.
  const drag = () => {
    inst.pointer('down', 40, 40);
    inst.pointer('move', 40, 34);
    inst.advance(0);
    inst.pointer('up', 40, 34);
    inst.advance(0);
    return inst.getNumber('scrolled');
  };
  assert.equal(drag(), 0, 'within the 8 pixels it starts with: a tap');
  inst.setDragThreshold(2);
  assert.equal(drag(), 4, 'with 2, a scroll by the 4 beyond');
  // The wheel over the list scrolls it and says so; beside the list it moves nothing.
  // A scene with a Layout can scroll, which is how the player knows to listen for the wheel.
  assert.deepEqual([inst.canScroll, inst.wheel(40, 40, 0, 10), inst.wheel(5, 5, 0, 10)], [true, true, false]);
  inst.advance(0);
  assert.equal(inst.getNumber('scrolled'), 14);
  const plain = editor.load(editor.compile('{ "zuri": 1, "children": [ { "type": "Artboard" } ] }')).instantiate();
  assert.equal(plain.canScroll, false, 'nothing to scroll without a Layout');
  plain.free();
  // The scene has one pointer and one button: a host with several says which each event is of.
  assert.deepEqual(
    [inst.pointer('down', 40, 40, 7), inst.pointer('down', 40, 40, 8), inst.pointer('down', 40, 40, 7, 2), inst.pointer('exit', 0, 0, 7), inst.pointer('down', 40, 40, 8)],
    [true, false, false, true, true],
    'a press, another pointer beside it, another button, the pressing pointer leaving, the other pointer pressing',
  );
  inst.free();
});

test('a list is as long as its count says, and each copy has a view model', () => {
  // As examples/rows.json: a Row repeated `items` (3) times as `rows`.
  const scene = `{ "zuri": 1, "children": [
    { "type": "Artboard", "name": "Main", "children": [
      { "type": "ViewModel", "name": "vm", "children": [ { "type": "Property", "name": "items", "valueType": "number", "value": 3 } ] },
      { "type": "NestedArtboard", "name": "rows", "artboard": "Row", "children": [ { "type": "Bind", "source": "items", "property": "count" },
        { "type": "Bind", "into": "at", "index": true } ] } ] },
    { "type": "Artboard", "name": "Row", "children": [ { "type": "ViewModel", "name": "vm", "children": [
      { "type": "Property", "name": "title", "valueType": "string", "value": "Item" }, { "type": "Property", "name": "at", "valueType": "number" },
      { "type": "Property", "name": "go", "valueType": "trigger" } ] }, { "type": "Event", "name": "went" },
      { "type": "StateMachine", "children": [ { "type": "Layer", "children": [
        { "type": "State", "name": "idle", "children": [ { "type": "Transition", "to": "idle", "emit": "went", "children": [ { "type": "Condition", "input": "go" } ] } ] } ] } ] } ] } ] }`;
  const inst = editor.load(editor.compile(scene)).instantiate();
  // The list is there before anything plays, and follows `items` as soon as it is set.
  assert.equal(inst.getString('rows/2/title'), 'Item');
  assert.throws(() => inst.getString('rows/3/title'), /no view-model property "rows\/3\/title"/);
  inst.setNumber('items', 6);
  inst.setString('rows/5/title', 'Sixth');
  inst.play();
  inst.advance(0);
  assert.deepEqual([inst.getString('rows/5/title'), inst.getString('rows/0/title'), inst.getString('rows/title')], ['Sixth', 'Item', 'Item']);
  // An event comes with which copy reported it, as a path to answer it by.
  inst.reports();
  inst.fire('rows/4/go');
  inst.advance(0);
  inst.advance(0);
  const [went] = inst.reports();
  assert.deepEqual([went.name, went.from], ['went', 'rows/4']);
  inst.setString(`${went.from}/title`, 'Fifth');
  assert.equal(inst.getString('rows/4/title'), 'Fifth');
  // What the list writes into each copy (its place) is not the host's to set there.
  assert.equal(inst.getNumber('rows/4/at'), 4);
  assert.throws(() => inst.setNumber('rows/4/at', 9), /"rows\/4\/at" \(number\) was not set: .* the artboard around it writes this property/);
  // An empty list's rows can still be listed, with what kind each property is; there is no copy to read.
  inst.setNumber('items', 0);
  const row = [['title', 'string'], ['at', 'number'], ['go', 'trigger']];
  assert.deepEqual([inst.propertiesIn('rows').map((p) => [p.name, p.type]), inst.propertiesIn('rows/0'), inst.propertyType('rows/0/title')], [row, [], null]);
  assert.throws(() => inst.getString('rows/title'), /no view-model property "rows\/title"/);
  inst.free();
});

test('the player builds are smaller than the editor build and cannot compile', async () => {
  const lite = await loadRuntime(new URL('../dist/zuri-lite.wasm', import.meta.url));
  assert.equal(lite.canCompile, false);
  assert.throws(() => lite.compile('{}'), /editor build/);
  const zur = editor.compile(read('examples/button.json').toString());
  const inst = lite.load(zur).instantiate();
  inst.play();
  inst.advance(0);
  assertMatchesGolden('button_idle', inst.render(320, 160), 320, 160);
});

test('the deepest file the runtime loads plays in each wasm build, on its small stack', async () => {
  // Nine artboards, each a chain of groups (or Layouts, or groups each clipped to a filled
  // and stroked square) 26 deep holding the next one nested: about 250 levels, counted
  // through them, near the 256 the runtime allows.
  const scene = (kind) => {
    const boards = [];
    for (let i = 0; i < 9; i++) {
      // (The deepest group of each is a Listener's target: a press is hit-tested all the way down.)
      let node = i < 8 ? { type: 'NestedArtboard', artboard: `A${i + 1}` } : { type: 'Shape', children: [{ type: 'Rectangle', width: 9, height: 9 }, { type: 'Fill' }] };
      node = { type: 'Node', name: 'deepest', children: [node] };
      for (let k = 0; k < 25; k++) {
        if (kind === 'Clip') {
          const square = { type: 'Shape', name: `s${k}`, children: [{ type: 'Rectangle', width: 9, height: 9 }, { type: 'Fill', color: '#ff000010' }, { type: 'Stroke' }] };
          node = { type: 'Node', children: [square, { type: 'Clip', source: `s${k}` }, node] };
        } else node = { type: kind, ...(kind === 'Layout' ? { width: 10, height: 10 } : {}), children: [node] };
      }
      const machine = { type: 'StateMachine', children: [{ type: 'Layer', children: [{ type: 'State', name: 'idle' }] }, { type: 'Listener', target: 'deepest', event: 'down' }] };
      boards.push({ type: 'Artboard', name: `A${i}`, width: 10, height: 10, children: [node, machine] });
    }
    return editor.compile(JSON.stringify({ zuri: 1, children: boards }));
  };
  for (const wasm of ['zuri-lite.wasm', 'zuri.wasm', 'zuri-editor.wasm', 'zuri-shaped.wasm']) {
    const runtime = await loadRuntime(new URL(`../dist/${wasm}`, import.meta.url));
    // (A player starts small: its stack is 256 KB, not Rust's 1 MB.)
    assert.ok(runtime.x.memory.buffer.byteLength < 1 << 20, `${wasm} starts at ${runtime.x.memory.buffer.byteLength} bytes`);
    for (const kind of ['Node', 'Layout', 'Clip']) {
      const zur = scene(kind);
      const inst = runtime.load(zur).instantiate();
      inst.advance(0);
      inst.render(10, 10);
      for (const press of ['move', 'down', 'move', 'up']) inst.pointer(press, 5, 5);
      inst.advance(0);
      // (The editor's build turns it back into JSON too.)
      if (wasm === 'zuri-editor.wasm') assert.ok(runtime.decompile(zur).includes('deepest'));
    }
  }
});

test('zuri-shaped.wasm shapes text: Arabic joined and right to left, where zuri.wasm sets letters alone', async () => {
  const font = read('examples/assets/NotoSansArabic-subset.ttf').toString('base64');
  const zur = editor.compile(JSON.stringify({ zuri: 1, children: [
    { type: 'FontAsset', name: 'Arabic', bytes: font },
    { type: 'Artboard', width: 120, height: 60, children: [
      { type: 'Text', asset: 'Arabic', text: 'بسم', size: 32, x: 10, y: 10, children: [{ type: 'Fill', color: '#ffffff' }] }] }] }));
  const drawn = async (wasm) => {
    const inst = (await loadRuntime(new URL(`../dist/${wasm}`, import.meta.url))).load(zur).instantiate();
    inst.advance(0);
    return [...inst.render(120, 60)];
  };
  const [plain, shaped] = [await drawn('zuri.wasm'), await drawn('zuri-shaped.wasm')];
  assert.ok(plain.some((v) => v > 0) && shaped.some((v) => v > 0));
  assert.notDeepEqual(shaped, plain);
});

test('text is typed into a TextInput: typeText, editKey, selectedText', async () => {
  const font = read('examples/assets/Outfit.ttf').toString('base64');
  const zur = editor.compile(JSON.stringify({ zuri: 1, children: [
    { type: 'FontAsset', name: 'Outfit', bytes: font },
    { type: 'Artboard', width: 100, height: 40, children: [
      { type: 'TextInput', name: 'field', asset: 'Outfit', size: 20, width: 90, x: 5, y: 5, children: [
        { type: 'Fill', color: '#ffffff' }, { type: 'Focus' }] }] }] }));
  for (const wasm of ['zuri.wasm', 'zuri-shaped.wasm']) {
    const inst = (await loadRuntime(new URL(`../dist/${wasm}`, import.meta.url))).load(zur).instantiate();
    inst.advance(0);
    assert.equal(inst.typing(), false);
    inst.pointer('down', 10, 15);
    inst.pointer('up', 10, 15);
    assert.equal(inst.typing(), true, wasm);
    assert.ok(inst.typeText('héllo'));
    assert.ok(inst.editKey('ArrowLeft', 1, 8) && inst.editKey('ArrowLeft', 1, 8) && !inst.editKey('Tab', 0, 8));
    assert.equal(inst.selectedText(), 'lo');
  }
});

test('a gamepad is heard by gamepad Listeners: gamepadConnected, gamepadUpdate, gamepadDisconnected', async () => {
  const zur = editor.compile(JSON.stringify({ zuri: 1, children: [
    { type: 'Artboard', width: 10, height: 10, children: [
      { type: 'ViewModel', children: [{ type: 'Property', name: 'x', valueType: 'number' }] },
      { type: 'Node', name: 'pad', children: [{ type: 'Focus' }] },
      { type: 'StateMachine', children: [{ type: 'Layer', children: [{ type: 'State', name: 'idle' }] },
        { type: 'Listener', event: 'gamepad', target: 'pad', input: 'x', action: 'set', padValue: 'axis', padIndex: 0, children: [
          { type: 'GamepadInput', gamepad: 'axis', slot: 0 }] }] }] }] }));
  for (const wasm of ['zuri-lite.wasm', 'zuri.wasm']) {
    const inst = (await loadRuntime(new URL(`../dist/${wasm}`, import.meta.url))).load(zur).instantiate();
    inst.play();
    inst.advance(0);
    assert.ok(inst.focus('pad'));
    assert.equal(inst.gamepadUpdate(3, [{ axis: true, index: 0, value: 0.5 }]), false, 'a gamepad that never came');
    inst.gamepadConnected(3, true, new Array(17).fill(0), [0, 0, 0, 0]);
    assert.ok(inst.gamepadUpdate(3, [{ axis: true, index: 0, value: -0.5 }]));
    inst.advance(0);
    assert.equal(inst.getNumber('x'), -0.5, wasm);
    inst.gamepadDisconnected(3);
    assert.equal(inst.gamepadUpdate(3, [{ axis: true, index: 0, value: 0.5 }]), false);
  }
});

test('a script runs in the page\'s sandbox, fetched when a file first has one', async () => {
  // A converter doubles `n` (3) on its way to a text, which `out` reads back; its input `k` adds.
  const code = JSON.stringify('return function(context) return { convert = function(self, n) print("hi") return n * 2 + self.k end } end');
  // (The editor's build checks what it compiles: its sandbox readied first.)
  await editor.scripts();
  const zur = editor.compile(`{ "zuri": 1, "children": [ { "type": "ScriptAsset", "name": "twice", "code": ${code} },
    { "type": "Artboard", "width": 10, "height": 10, "children": [
      { "type": "ViewModel", "children": [ { "type": "Property", "name": "n", "valueType": "number", "value": 3 },
        { "type": "Property", "name": "out", "valueType": "string" } ] },
      { "type": "Text", "name": "t", "children": [
        { "type": "Bind", "source": "n", "property": "text", "script": "twice", "children": [ { "type": "ScriptInput", "name": "k", "value": 1 } ] },
        { "type": "Bind", "source": "out", "property": "text", "direction": "toSource" } ] } ] } ] }`);
  const runtime = await loadRuntime(new URL('../dist/zuri.wasm', import.meta.url));
  // (Loaded as it is, before the sandbox: refused, saying so.)
  assert.throws(() => runtime.load(zur), /no script sandbox/);
  const instance = (await runtime.open(zur)).instantiate();
  instance.advance(0);
  assert.equal(instance.getString('out'), '7');
  assert.deepEqual(instance.scriptMessages(), ['print: hi']);
  // A ScriptedNode draws there too: a red square from (10, 10), 20 across.
  const art = JSON.stringify('return function(context) return { draw = function(self, renderer) local p = Path.new() p:moveTo(Vector.xy(10, 10)) p:lineTo(Vector.xy(30, 10)) p:lineTo(Vector.xy(30, 30)) p:lineTo(Vector.xy(10, 30)) p:close() renderer:drawPath(p, Paint.with({ color = 0xffff0000 })) end } end');
  const drawn = (await runtime.open(editor.compile(`{ "zuri": 1, "children": [ { "type": "ScriptAsset", "name": "art", "code": ${art} },
    { "type": "Artboard", "width": 40, "height": 40, "children": [ { "type": "ScriptedNode", "script": "art" } ] } ] }`))).instantiate();
  drawn.advance(0);
  const px = drawn.render(40, 40);
  assert.deepEqual([...px.subarray((20 * 40 + 20) * 4, (20 * 40 + 20) * 4 + 4)], [255, 0, 0, 255]);
  assert.equal(px[(5 * 40 + 5) * 4 + 3], 0);
  // The lite runs none: it refuses such a file, and has no sandbox to ready (none is fetched).
  const lite = await loadRuntime(new URL('../dist/zuri-lite.wasm', import.meta.url), new URL('./nowhere.wasm', import.meta.url));
  await lite.scripts();
  await assert.rejects(lite.open(zur));
  // A sandbox given is a runtime's own: not the shared one, which keeps the default.
  const shared = await loadRuntime();
  const own = await loadRuntime(undefined, new URL('../dist/luau-guest.wasm', import.meta.url));
  assert.ok(own !== shared && (await loadRuntime()) === shared);
  await own.scripts();
});

test('a frame recorded as a stream: solid fills laid over in order are what render draws', async () => {
  // Two squares, one half seen through, and one under a clip by a circle: composited from the
  // stream as the runtime does (premultiplied, over), the pixels `render` gives.
  const zur = editor.compile(`{ "zuri": 1, "children": [ { "type": "Artboard", "width": 60, "height": 40, "children": [
    { "type": "Shape", "x": 20, "y": 20, "children": [ { "type": "Rectangle", "width": 30, "height": 30 }, { "type": "Fill", "color": "#3366cc" } ] },
    { "type": "Shape", "x": 35, "y": 22, "opacity": 0.5, "children": [ { "type": "Rectangle", "width": 30.5, "height": 21.25 }, { "type": "Fill", "color": "#ff8800" } ] },
    { "type": "Shape", "name": "round", "x": 45, "y": 20, "children": [ { "type": "Ellipse", "width": 24, "height": 24 } ] },
    { "type": "Node", "children": [ { "type": "Clip", "source": "round" },
      { "type": "Shape", "x": 45, "y": 20, "children": [ { "type": "Rectangle", "width": 40, "height": 12 }, { "type": "Fill", "color": "#22aa44" } ] } ] } ] } ] }`);
  const inst = editor.load(zur).instantiate();
  inst.advance(0);
  const [w, h] = [120, 80];
  const stream = inst.record(w, h);
  assert.equal(stream.fills.length, 3);
  assert.ok(stream.fills.every((f) => f.paint.kind === 'solid' && f.blend === 0));
  const div255 = (x) => (x + 128 + ((x + 128) >> 8)) >> 8;
  const px = new Uint8Array(w * h * 4);
  for (const fill of stream.fills) {
    const argb = fill.paint.color >>> 0;
    const a = Math.trunc((argb >>> 24) * Math.min(Math.max(fill.opacity, 0), 1) + 0.5);
    const src = [div255(((argb >>> 16) & 255) * a), div255(((argb >>> 8) & 255) * a), div255((argb & 255) * a), a];
    for (let r = fill.first; r < fill.end; r++) {
      const [y, x0, x1, word] = stream.runs.subarray(r * 4, r * 4 + 4);
      for (let x = x0; x < x1; x++) {
        const m = word & 0x80000000 ? word & 0xff : stream.alpha[word + x - x0];
        if (m === 0) continue;
        const d = (y * w + x) * 4;
        if (m === 255 && src[3] === 255) {
          px.set(src, d);
          continue;
        }
        const s = src.map((c) => div255(c * m));
        for (let c = 0; c < 4; c++) px[d + c] = s[c] + div255(px[d + c] * (255 - s[3]));
      }
    }
  }
  for (let i = 0; i < px.length; i += 4) {
    const a = px[i + 3];
    if (a !== 0 && a !== 255) for (let c = 0; c < 3; c++) px[i + c] = Math.min(255, Math.floor((px[i + c] * 255 + Math.floor(a / 2)) / a));
  }
  assert.deepEqual(px, new Uint8Array(inst.render(w, h)));
  // The lite records none.
  const lite = await loadRuntime(new URL('../dist/zuri-lite.wasm', import.meta.url));
  assert.throws(() => lite.load(zur).instantiate().record(w, h), /records no stream/);
});
