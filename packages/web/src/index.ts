/**
 * Zuri web runtime.
 *
 * Two levels:
 *  - `ZuriPlayer.create(canvas, { src })` plays a `.zur` file on a canvas and handles
 *    sizing, the frame loop, pointer input and shader paints for you.
 *  - `loadRuntime()` -> `Runtime` -> `ZuriFile` -> `Instance` is the low-level API the
 *    player is built on; use it for custom render loops, workers or tooling.
 *
 * The runtime is the same Rust core that ships in the Unity and Unreal plugins, compiled
 * to WebAssembly and called through its C ABI. No JavaScript objects are allocated per
 * frame: pixels are read straight out of wasm memory.
 */

type Ptr = number;
// The wasm module's C ABI (see crates/zuri-ffi/include/zuri.h).
import { StreamCompositor } from './compositor.js';
import { ModelHost } from './models.js';

export { ModelHost, StreamCompositor };

type Exports = { memory: WebAssembly.Memory } & Record<string, (...args: number[]) => number>;

/** What `File.setScripts` takes, by its number in the C ABI (`ZURI_SCRIPTS_*`). */
const SCRIPTS = ['off', 'source', 'signed'] as const;

/**
 * A frame as a compositor takes it (`Instance.record`): fills in order, each over what is
 * there (premultiplied, its `blend` by the schema's `blendMode`), each a list of runs of
 * pixels of a row and how much of each it covers (the clip that was on is in it).
 */
export interface FrameStream {
  width: number;
  height: number;
  fills: StreamFill[];
  /**
   * Four numbers a run: its row, its first pixel, the pixel after its last, and its coverage:
   * with the top bit set, one value for all of it (the low byte); else where its bytes begin in `alpha`.
   */
  runs: Uint32Array;
  /** The coverage of runs that have it a pixel at a time, a byte each. */
  alpha: Uint8Array;
  /** Each gradient's 256 colors as it is painted (`ramp`), premultiplied RGBA, 8.8 fixed point, dithered as `Stream::encode` (raster.rs) says. */
  ramps: Uint16Array;
  /** Premultiplied RGBA8; of a shader paint the page draws on the GPU (`shader`, its id), no pixels. */
  images: { width: number; height: number; pixels: Uint8Array; shader?: number }[];
}

export interface StreamFill {
  /** Its runs: `runs` from `first * 4` up to `end * 4`. */
  first: number;
  end: number;
  paint:
    | { kind: 'solid'; color: number; /** As it is painted: RGBA8 premultiplied, the opacity in, r in the low byte. */ painted: number }
    | { kind: 'linear' | 'radial'; stops: [number, number][]; ramp: number; inv: number[]; p0: [number, number]; p1: [number, number]; radius: number; straight: boolean }
    | { kind: 'image'; image: number; inv: number[]; slice?: number[] };
  opacity: number;
  blend: number;
  /** The first pixel of the box it was covered in, where a paint's place along a row is stepped from. */
  from: number;
}

/** Premultiplied pixels of a whole frame as a stream: one image fill, each row a run all of it covers. */
function wholeFrame(pixels: Uint8ClampedArray, width: number, height: number): FrameStream {
  const runs = new Uint32Array(height * 4);
  for (let y = 0; y < height; y++) runs.set([y, 0, width, 0x800000ff], y * 4);
  return {
    width,
    height,
    fills: [{ first: 0, end: height, paint: { kind: 'image', image: 0, inv: [1, 0, 0, 1, 0, 0] }, opacity: 1, blend: 0, from: 0 }],
    runs,
    alpha: new Uint8Array(0),
    ramps: new Uint16Array(0),
    images: [{ width, height, pixels: new Uint8Array(pixels.buffer, pixels.byteOffset, pixels.length) }],
  };
}

/** A fit and an alignment as the C ABI takes them: a name the runtime does not know becomes a byte it does not know (contain, center). */
function fitOf(options: { fit?: Fit; align?: Alignment }): number {
  return (FITS.indexOf(options.fit ?? 'contain') & 0xff) | (ALIGNS.indexOf(options.align ?? 'center') << 8);
}

/** The bytes `zuri_instance_record` gives (`raster::Stream::encode` in zuri-core): a copy, whole words. */
function decodeStream(bytes: Uint8Array): FrameStream {
  const [u, f] = [new Uint32Array(bytes.buffer, bytes.byteOffset, bytes.length >> 2), new Float32Array(bytes.buffer, bytes.byteOffset, bytes.length >> 2)];
  const [width, height, fills, , runs, alpha, images] = u;
  const stops = 7 + fills * 28;
  let gradients = 0;
  const fillList: StreamFill[] = Array.from({ length: fills }, (_, k) => {
    const w = 7 + k * 28;
    const inv = Array.from(f.subarray(w + 8, w + 14));
    const kind = u[w];
    const paint: StreamFill['paint'] =
      kind === 0 ? { kind: 'solid', color: u[w + 6], painted: u[w + 7] }
      : kind === 3 ? { kind: 'image', image: u[w + 6], inv, slice: u[w + 26] ? Array.from(f.subarray(w + 20, w + 26)) : undefined }
      : {
          kind: kind === 2 ? 'radial' : 'linear',
          stops: Array.from({ length: u[w + 7] }, (_, s) => [f[stops + (u[w + 6] + s) * 2], u[stops + (u[w + 6] + s) * 2 + 1]] as [number, number]),
          ramp: gradients++,
          inv,
          p0: [f[w + 14], f[w + 15]],
          p1: [f[w + 16], f[w + 17]],
          radius: f[w + 18],
          straight: u[w + 19] === 1,
        };
    return { first: u[w + 1], end: u[w + 2], blend: u[w + 3], opacity: f[w + 4], from: u[w + 5] | 0, paint };
  });
  const ramps = (stops + u[3] * 2) * 4;
  const at = (ramps >> 2) + gradients * 512;
  let byte = (at + runs * 4) * 4;
  const alphaBytes = bytes.subarray(byte, byte + alpha);
  byte += Math.ceil(alpha / 4) * 4;
  const imageList = Array.from({ length: images }, () => {
    const [w, h, shader] = [u[byte >> 2], u[(byte >> 2) + 1], u[(byte >> 2) + 2]];
    // (A shader paint drawn on the GPU has no pixels here.)
    const size = shader ? 0 : w * h * 4;
    const pixels = bytes.subarray(byte + 12, byte + 12 + size);
    byte += 12 + size;
    return { width: w, height: h, pixels, shader: shader ? shader - 1 : undefined };
  });
  return { width, height, fills: fillList, runs: u.subarray(at, at + runs * 4), alpha: alphaBytes, ramps: new Uint16Array(bytes.buffer, bytes.byteOffset + ramps, gradients * 1024), images: imageList };
}

/** Numbers as the bytes of 32-bit floats, for the runtime. */
const floats = (v: number[]) => new Uint8Array(new Float32Array(v).buffer);

/** Raw bytes in any of the forms browsers and Node hand them out. */
export type Bytes = ArrayBufferLike | ArrayBufferView;
export type WasmSource = string | URL | Response | Promise<Response> | Bytes | WebAssembly.Module;
/**
 * How the artboard is scaled into the surface. `fitWidth` / `fitHeight` match that side and
 * keep the aspect ratio; `scaleDown` is `contain` when the artboard is larger than the
 * surface, and its own size otherwise.
 */
export type Fit = 'contain' | 'cover' | 'fill' | 'none' | 'fitWidth' | 'fitHeight' | 'scaleDown';
/** Where the artboard sits in the room left over, or which part shows when it overflows. */
export type Alignment = 'center' | 'topLeft' | 'topCenter' | 'topRight' | 'centerLeft' | 'centerRight' | 'bottomLeft' | 'bottomCenter' | 'bottomRight';
export type PointerKind = 'move' | 'down' | 'up' | 'exit';
export type PropertyType = 'number' | 'boolean' | 'trigger' | 'color' | 'string' | 'enum';
/** Artboard-to-pixel transform `[a, b, c, d, tx, ty]`: x' = a*x + c*y + tx, y' = b*x + d*y + ty. */
export type Matrix = [number, number, number, number, number, number];

export interface RenderOptions {
  fit?: Fit;
  /** Default `center`. */
  align?: Alignment;
  /** `#rrggbb` / `#rrggbbaa` or 0xAARRGGBB. Default transparent. */
  background?: string | number;
  /** Explicit transform (zoom / pan). Overrides `fit`. */
  view?: Matrix;
  /** The pixels premultiplied by their alpha, as the runtime draws them. Default false (straight, as a canvas's `ImageData` takes them). */
  premultiplied?: boolean;
}

export interface ShaderRequest {
  paint: number;
  asset: number;
  width: number;
  height: number;
  params: [number, number, number, number];
  time: number;
}

// Both in the order of ZURI_FIT_* / ZURI_ALIGN_* in zuri.h.
const FITS: Fit[] = ['contain', 'cover', 'fill', 'none', 'fitWidth', 'fitHeight', 'scaleDown'];
const ALIGNS: Alignment[] = ['center', 'topLeft', 'topCenter', 'topRight', 'centerLeft', 'centerRight', 'bottomLeft', 'bottomCenter', 'bottomRight'];
const POINTERS: PointerKind[] = ['move', 'down', 'up', 'exit'];
const TYPES: PropertyType[] = ['number', 'boolean', 'trigger', 'color', 'string', 'enum'];
const NONE = 0xffffffff;
const encoder = new TextEncoder();
const decoder = new TextDecoder();

/** `#rgb`, `#rrggbb`, `#rrggbbaa` or a 0xAARRGGBB number -> 0xAARRGGBB. */
export function parseColor(color: string | number): number {
  if (typeof color === 'number') return color >>> 0;
  let hex = color.replace('#', '');
  if (hex.length === 3 || hex.length === 4) hex = [...hex].map((c) => c + c).join('');
  if (!/^[0-9a-f]{6}([0-9a-f]{2})?$/i.test(hex)) throw new Error(`Zuri: "${color}" is not a color like #rrggbb`);
  const rgb = parseInt(hex.slice(0, 6), 16);
  const alpha = hex.length === 8 ? parseInt(hex.slice(6), 16) : 0xff;
  return ((alpha << 24) | rgb) >>> 0;
}

/** 0xAARRGGBB -> `#rrggbb` (or `#rrggbbaa` when not opaque). */
export function formatColor(argb: number): string {
  const rgb = (argb & 0xffffff).toString(16).padStart(6, '0');
  const alpha = argb >>> 24;
  return alpha === 0xff ? `#${rgb}` : `#${rgb}${alpha.toString(16).padStart(2, '0')}`;
}

function isBytes(value: unknown): value is Bytes {
  return ArrayBuffer.isView(value) || value instanceof ArrayBuffer || (typeof SharedArrayBuffer !== 'undefined' && value instanceof SharedArrayBuffer);
}
function view(bytes: Bytes): Uint8Array {
  return ArrayBuffer.isView(bytes) ? new Uint8Array(bytes.buffer, bytes.byteOffset, bytes.byteLength) : new Uint8Array(bytes);
}

/** A wasm module, from where `source` says. */
async function compile(source: WasmSource): Promise<WebAssembly.Module> {
  if (source instanceof WebAssembly.Module) return source;
  if (isBytes(source)) return WebAssembly.compile(view(source) as BufferSource);
  let pending: Response | Promise<Response>;
  if (typeof source === 'string' || source instanceof URL) {
    const url = new URL(source, typeof location === 'undefined' ? import.meta.url : location.href);
    if (url.protocol === 'file:') {
      // Node (tests, SSR tooling): fetch() cannot read file: URLs. The specifier is a
      // variable so bundlers targeting the browser do not try to resolve it.
      const fs = 'node:fs/promises';
      const { readFile } = await import(/* @vite-ignore */ /* webpackIgnore: true */ fs);
      return WebAssembly.compile(await readFile(url));
    }
    pending = fetch(url);
  } else {
    pending = source;
  }
  const response = await pending;
  if (!response.ok) throw new Error(`Zuri: could not fetch a wasm module (${response.status} ${response.url})`);
  try {
    return await WebAssembly.compileStreaming(response.clone());
  } catch {
    // Servers that do not send application/wasm cannot stream-compile.
    return WebAssembly.compile(await response.arrayBuffer());
  }
}

type GuestExports = { memory: WebAssembly.Memory; _initialize(): void; zuri_buffer(n: number): number; zuri_serve(): bigint };

/**
 * The scripts' sandbox, for a build that runs them (it imports `zuri.script_*`): Luau in
 * `luau-guest.wasm`, a module of its own, compiled the first time a file needs it; each
 * instance's scripts in a guest of their own, given the time, zeros for random bytes and
 * nothing else of the page (docs/dev/scripting.md, "On the web"). A page cannot stop a guest
 * mid-call: Luau's own time limit, in the guest, ends a script that runs on.
 */
class Sandbox {
  /** The runtime's memory, where requests are read from and answers written to. */
  memory?: WebAssembly.Memory;
  module?: WebAssembly.Module;
  private guests = new Map<number, { x: GuestExports; answer?: Uint8Array }>();
  private next = 1;
  private loading?: Promise<void>;
  constructor(private readonly source: WasmSource) {}

  /** Compiled, once (a failed fetch is tried again by the next file that needs it; a `Response` given, whose body is read once, is not). */
  ready(): Promise<void> {
    const loading = (this.loading ??= compile(this.source).then((module) => void (this.module = module)));
    loading.catch(() => {
      if (this.loading === loading) this.loading = undefined;
    });
    return loading;
  }

  imports(): WebAssembly.Imports {
    return {
      zuri: {
        script_guest: () => this.make(),
        script_ask: (guest: number, at: number, len: number) => this.ask(guest, at, len),
        script_answer: (guest: number, to: number) => this.answer(guest, to),
        script_drop: (guest: number) => void this.guests.delete(guest),
        script_clock: () => performance.now(),
      },
    };
  }

  /** A new guest's number; 0 where there is no module yet, -1 where one would not start. */
  private make(): number {
    if (!this.module) return 0;
    let memory: WebAssembly.Memory | undefined;
    const at = () => new DataView((memory as WebAssembly.Memory).buffer);
    // WASI's, as for a process given no files and no environment: anything else fails as for
    // a file that is not there (8); an exit throws.
    const imports: Record<string, Record<string, (...args: number[]) => number>> = {};
    for (const { module, name, kind } of WebAssembly.Module.imports(this.module)) {
      if (kind === 'function') (imports[module] ??= {})[name] = () => 8;
    }
    const wasi = (imports.wasi_snapshot_preview1 ??= {});
    const start = performance.now();
    Object.assign(wasi, {
      clock_time_get: (_clock: number, _precision: number, to: number) => (at().setBigUint64(to, BigInt(Math.round((performance.now() - start) * 1e6)), true), 0),
      environ_sizes_get: (count: number, size: number) => (at().setUint32(count, 0, true), at().setUint32(size, 0, true), 0),
      random_get: (to: number, len: number) => (new Uint8Array((memory as WebAssembly.Memory).buffer, to, len).fill(0), 0),
      proc_exit: (code: number) => {
        throw new Error(`the guest exited (${code})`);
      },
    });
    try {
      const x = new WebAssembly.Instance(this.module, imports).exports as unknown as GuestExports;
      memory = x.memory;
      x._initialize();
      const guest = this.next++;
      this.guests.set(guest, { x });
      return guest;
    } catch {
      return -1;
    }
  }

  /** Asks `guest` the `len` bytes at `at`: the answer's length, or -1 (it is done with) where it throws. */
  private ask(guest: number, at: number, len: number): number {
    const held = this.guests.get(guest);
    if (!held || !this.memory) return -1;
    try {
      const to = held.x.zuri_buffer(len) >>> 0;
      new Uint8Array(held.x.memory.buffer, to, len).set(new Uint8Array(this.memory.buffer, at >>> 0, len));
      const back = BigInt.asUintN(64, held.x.zuri_serve());
      const answer = new Uint8Array(held.x.memory.buffer, Number(back >> 32n), Number(back & 0xffffffffn)).slice();
      held.answer = answer;
      return answer.length;
    } catch {
      this.guests.delete(guest);
      return -1;
    }
  }

  private answer(guest: number, to: number): void {
    const held = this.guests.get(guest);
    if (held?.answer && this.memory) new Uint8Array(this.memory.buffer, to >>> 0, held.answer.length).set(held.answer);
    if (held) held.answer = undefined;
  }
}

let shared: Promise<Runtime> | undefined;

/**
 * Load the wasm runtime. With no argument the default player build next to this module is
 * loaded once and shared. Pass a URL, bytes, a `Response` or a compiled module to choose
 * another build (`zuri-lite.wasm`, `zuri-editor.wasm`, `zuri-shaped.wasm`) or to control hosting.
 * `sandbox` is where `luau-guest.wasm` is (default: beside this module); given, the runtime is
 * one of its own, not the shared one.
 */
export function loadRuntime(wasm?: WasmSource, sandbox?: WasmSource): Promise<Runtime> {
  const made = async (source: WasmSource) => {
    // (A sandbox for a build that runs scripts: the lite asks for none.)
    const module = await compile(source);
    const guest = sandbox ?? new URL('./luau-guest.wasm', import.meta.url);
    const scripts = WebAssembly.Module.imports(module).some((i) => i.module === 'zuri') ? new Sandbox(guest) : undefined;
    const x = (await WebAssembly.instantiate(module, scripts?.imports() ?? {})).exports as unknown as Exports;
    if (scripts) scripts.memory = x.memory;
    return new Runtime(x, scripts);
  };
  // (A sandbox of its own is a runtime of its own: the shared one has the default.)
  if (wasm !== undefined || sandbox !== undefined) return made(wasm ?? new URL('./zuri.wasm', import.meta.url));
  if (!shared) {
    const loading = (shared = made(new URL('./zuri.wasm', import.meta.url)));
    // A failed load (network blip) must not be what every later call gets.
    loading.catch(() => {
      if (shared === loading) shared = undefined;
    });
  }
  return shared;
}

export class Runtime {
  /** @internal */
  constructor(
    readonly x: Exports,
    private readonly sandbox?: Sandbox,
  ) {
    if (x.zuri_abi_version() !== 3) throw new Error('Zuri: the wasm runtime does not match this version of the package');
  }

  /** @internal */
  bytes(ptr: Ptr, len: number): Uint8Array {
    return new Uint8Array(this.x.memory.buffer, ptr, len);
  }
  /** @internal Copy data into wasm memory. The caller frees it with `zuri_free`. */
  put(data: Uint8Array): Ptr {
    const ptr = this.x.zuri_alloc(data.length);
    this.bytes(ptr, data.length).set(data);
    return ptr;
  }
  /** @internal Run `f` with data copied into wasm memory, then release it. */
  with<T>(data: Uint8Array | string, f: (ptr: Ptr, len: number) => T): T {
    const raw = typeof data === 'string' ? encoder.encode(data) : data;
    const ptr = this.put(raw);
    try {
      return f(ptr, raw.length);
    } finally {
      this.x.zuri_free(ptr, raw.length);
    }
  }
  /** @internal Read a "string out" C function: measure, then fill. */
  string(call: (buf: Ptr, cap: number) => number): string {
    const len = call(0, 0);
    if (!len) return '';
    const ptr = this.x.zuri_alloc(len);
    try {
      call(ptr, len);
      return decoder.decode(this.bytes(ptr, len));
    } finally {
      this.x.zuri_free(ptr, len);
    }
  }
  /** @internal */
  error(what: string): Error {
    return new Error(`Zuri: ${what}: ${this.string((b, c) => this.x.zuri_last_error(b, c)) || 'unknown error'}`);
  }
  /** @internal Take ownership of a buffer returned through an `out_len` pointer. */
  private take(call: (outLen: Ptr) => Ptr, what: string): Uint8Array {
    const outLen = this.x.zuri_alloc(4);
    try {
      const ptr = call(outLen);
      if (!ptr) throw this.error(what);
      const len = new Uint32Array(this.x.memory.buffer, outLen, 1)[0];
      const copy = this.bytes(ptr, len).slice();
      this.x.zuri_free(ptr, len);
      return copy;
    } finally {
      this.x.zuri_free(outLen, 4);
    }
  }

  /**
   * Ready the scripts' sandbox (`luau-guest.wasm`, fetched and compiled once), so that `load`
   * and `compile` take a file with scripts as they are: what `open` does where a file needs it.
   * A build that runs no scripts (the lite) has nothing to ready.
   */
  scripts(): Promise<void> {
    return this.sandbox?.ready() ?? Promise.resolve();
  }

  /**
   * Parse a `.zur` file, as `load` does, readying the scripts' sandbox first where the file
   * has scripts and the build runs them (`luau-guest.wasm`, fetched the first time).
   */
  async open(bytes: Bytes): Promise<ZuriFile> {
    try {
      return this.load(bytes);
    } catch (e) {
      if (!this.sandbox || this.sandbox.module || !String(e).includes('no script sandbox (yet)')) throw e;
      await this.sandbox.ready();
      return this.load(bytes);
    }
  }

  /** Parse a `.zur` file. Throws with the reason if it is not valid. */
  load(bytes: Bytes): ZuriFile {
    const handle = this.with(view(bytes), (ptr, len) => this.x.zuri_file_load(ptr, len));
    if (!handle) throw this.error('could not load the file');
    return new ZuriFile(this, handle);
  }

  /** True when this build can compile JSON source (the `zuri-editor.wasm` build). */
  get canCompile(): boolean {
    return 'zuri_json_to_zur' in this.x;
  }
  private authoring(): void {
    if (!this.canCompile) throw new Error('Zuri: this needs the editor build: pass the address of zuri-editor.wasm to loadRuntime (in Node, import.meta.resolve("@seedexr/zuri/zuri-editor.wasm"))');
  }
  /** Compile JSON source to `.zur` bytes. Errors name the JSON path and the fix. */
  compile(json: string): Uint8Array {
    this.authoring();
    return this.with(json, (ptr, len) => this.take((out) => this.x.zuri_json_to_zur(ptr, len, out), 'could not compile'));
  }
  /** Turn `.zur` bytes back into JSON source. */
  decompile(zur: Uint8Array): string {
    this.authoring();
    return decoder.decode(this.with(zur, (ptr, len) => this.take((out) => this.x.zuri_zur_to_json(ptr, len, out), 'could not decompile')));
  }
  /** Every object type and property, as parsed JSON. */
  schema(): unknown {
    this.authoring();
    return JSON.parse(decoder.decode(this.take((out) => this.x.zuri_schema_json(out), 'could not read the schema')));
  }
}

export class ZuriFile {
  private handle: Ptr;
  /** @internal */
  constructor(readonly runtime: Runtime, handle: Ptr) {
    this.handle = handle;
  }

  /** Artboard names, in file order. */
  get artboards(): string[] {
    const { x } = this.runtime;
    return Array.from({ length: x.zuri_file_artboard_count(this.handle) }, (_, i) => this.runtime.string((b, c) => x.zuri_file_artboard_name(this.handle, i, b, c)));
  }

  /** Encoded image assets (PNG / JPEG / WebP) that need decoding before they can draw. */
  get images(): { id: number; bytes: Uint8Array }[] {
    return this.assets('image');
  }

  /** Encoded audio assets: the sounds that events of this file play (see `Instance.reports`). */
  get sounds(): { id: number; bytes: Uint8Array }[] {
    return this.assets('sound');
  }

  private assets(kind: 'image' | 'sound'): { id: number; bytes: Uint8Array }[] {
    const { x } = this.runtime;
    const outLen = x.zuri_alloc(4);
    const list = Array.from({ length: x[`zuri_file_${kind}_count`](this.handle) }, (_, i) => {
      const id = x[`zuri_file_${kind}_id`](this.handle, i);
      const ptr = x[`zuri_file_${kind}_bytes`](this.handle, id, outLen);
      return { id, bytes: this.runtime.bytes(ptr, new Uint32Array(x.memory.buffer, outLen, 1)[0]).slice() };
    });
    x.zuri_free(outLen, 4);
    return list;
  }

  /**
   * Which of this file's scripts may run: none, those from source (the default), or only
   * those signed (`zuri sign`) by a key trusted with `trustScriptKey`. (The lite runs none.)
   */
  setScripts(scripts: 'off' | 'source' | 'signed'): void {
    if (!SCRIPTS.includes(scripts)) throw new Error(`no such choice of scripts: ${scripts}`);
    // (A build of the runtime from before 2026-12-03 has no such function.)
    this.runtime.x.zuri_file_set_scripts?.(this.handle, SCRIPTS.indexOf(scripts));
  }

  /**
   * How long one call of a script may run (`callMs`, 200 unless said), how long an
   * instance's scripts may run in all in one frame (`frameMs`, 0 for no such limit), and
   * how many megabytes all this file's instances' scripts may hold (`memoryMb`, 64).
   */
  setScriptLimits({ callMs = 200, frameMs = 0, memoryMb = 64 }: { callMs?: number; frameMs?: number; memoryMb?: number } = {}): void {
    const whole = (n: number) => Number.isInteger(n) && n >= 0 && n <= 0xffffffff;
    if (!whole(callMs) || !whole(frameMs) || !whole(memoryMb) || callMs === 0 || memoryMb === 0) throw new Error('script limits are whole numbers, and a call limit and a memory are more than 0');
    this.runtime.x.zuri_file_set_script_limits?.(this.handle, callMs, frameMs, memoryMb);
  }

  /** A public key (the 64 hex digits `zuri keygen` prints) whose signed scripts may run. */
  trustScriptKey(hex: string): void {
    if (!/^[0-9a-f]{64}$/i.test(hex)) throw new Error('a script key is 64 hex digits');
    const bytes = Uint8Array.from(hex.match(/../g) ?? [], (pair) => Number.parseInt(pair, 16));
    const x = this.runtime.x;
    if (x.zuri_file_trust_script_key) this.runtime.with(bytes, (ptr) => x.zuri_file_trust_script_key(this.handle, ptr));
  }

  /** Supply decoded pixels (straight-alpha RGBA) for an image asset. */
  setImage(id: number, width: number, height: number, rgba: Uint8Array | Uint8ClampedArray): void {
    const ok = this.runtime.with(new Uint8Array(rgba.buffer, rgba.byteOffset, rgba.byteLength), (ptr) => this.runtime.x.zuri_file_set_image(this.handle, id, width, height, ptr));
    if (!ok) throw this.runtime.error('could not set the image');
  }

  /** Decode every image asset with the browser's decoders. Resolves when all are ready. */
  async decodeImages(): Promise<void> {
    await Promise.all(
      this.images.map(async ({ id, bytes }) => {
        const bitmap = await createImageBitmap(new Blob([bytes as BlobPart]), { premultiplyAlpha: 'none' });
        const canvas = new OffscreenCanvas(bitmap.width, bitmap.height);
        const ctx = canvas.getContext('2d')!;
        ctx.drawImage(bitmap, 0, 0);
        this.setImage(id, bitmap.width, bitmap.height, ctx.getImageData(0, 0, bitmap.width, bitmap.height).data);
        bitmap.close();
      }),
    );
  }

  /** Source of a shader asset in the given language. Empty if the file does not carry it. */
  /**
   * A decoded image's pixels (premultiplied RGBA8, a copy), as `setImage` gave them, or null for
   * one not decoded. Every build but the lite.
   */
  imagePixels(id: number): { width: number; height: number; pixels: Uint8Array } | null {
    const { x } = this.runtime;
    if (!x.zuri_file_image_pixels) return null;
    const size = x.zuri_alloc(8);
    const ptr = x.zuri_file_image_pixels(this.handle, id, size, size + 4);
    const [width, height] = new Uint32Array(x.memory.buffer, size, 2);
    x.zuri_free(size, 8);
    return ptr ? { width, height, pixels: this.runtime.bytes(ptr, width * height * 4).slice() } : null;
  }

  shaderSource(asset: number, language: 'wgsl' | 'glsl' | 'hlsl'): string {
    const lang = ['wgsl', 'glsl', 'hlsl'].indexOf(language);
    return this.runtime.string((b, c) => this.runtime.x.zuri_file_shader_source(this.handle, asset, lang, b, c));
  }

  /** Create a playable instance of an artboard (by name or index; default the first). */
  instantiate(artboard: number | string = 0): Instance {
    const index = typeof artboard === 'number' ? artboard : this.artboards.indexOf(artboard);
    if (index < 0) throw new Error(`Zuri: no artboard "${artboard}". Artboards: ${this.artboards.join(', ')}`);
    const handle = this.runtime.x.zuri_instance_new(this.handle, index);
    if (!handle) throw this.runtime.error('could not create the instance');
    return new Instance(this.runtime, handle);
  }

  /** Release the file. Instances created from it stay valid. */
  free(): void {
    this.runtime.x.zuri_file_free(this.handle);
    this.handle = 0;
  }
}

export class Instance {
  private handle: Ptr;
  private names = new Map<string, [Ptr, number]>();
  private pixels: Ptr = 0;
  private pixelsLen = 0;
  private scratch: Ptr;

  /** @internal */
  constructor(private runtime: Runtime, handle: Ptr) {
    this.handle = handle;
    this.scratch = runtime.x.zuri_alloc(40);
  }

  private get x(): Exports {
    return this.runtime.x;
  }
  /** Names are encoded into wasm memory once, so per-frame property writes allocate nothing. */
  private name(name: string): [Ptr, number] {
    let entry = this.names.get(name);
    if (!entry) {
      const raw = encoder.encode(name);
      entry = [this.runtime.put(raw), raw.length];
      this.names.set(name, entry);
    }
    return entry;
  }
  private list(count: string, name: string): string[] {
    return Array.from({ length: this.x[count](this.handle) }, (_, i) => this.runtime.string((b, c) => this.x[name](this.handle, i, b, c)));
  }
  private f32(): Float32Array {
    return new Float32Array(this.x.memory.buffer, this.scratch, 10);
  }

  /** Artboard size in its own units. */
  get width(): number {
    return this.x.zuri_instance_width(this.handle);
  }
  get height(): number {
    return this.x.zuri_instance_height(this.handle);
  }
  get animations(): string[] {
    return this.list('zuri_instance_animation_count', 'zuri_instance_animation_name');
  }
  get stateMachines(): string[] {
    return this.list('zuri_instance_state_machine_count', 'zuri_instance_state_machine_name');
  }
  /**
   * The view-model properties: the data contract between this artboard and your app. An
   * `enum` lists its `options`: set it with `setString(name, option)` or, by position, with
   * `setNumber`.
   */
  get properties(): { name: string; type: PropertyType; options?: string[] }[] {
    return this.propertiesIn('');
  }
  /**
   * The view-model properties of a nested artboard, by its path: `'card'` is the artboard
   * nested under that name, `'rows'` what every copy of a list has (also while it has
   * none), `'rows/2'` its third copy. Empty where nothing is nested by that path, which a
   * copy that is not there is too. Each is set as `card/` + its name.
   */
  propertiesIn(artboard: string): { name: string; type: PropertyType; options?: string[] }[] {
    const { x, handle, runtime } = this;
    // (Not `this.name`, which keeps what it is given: the copies of a list come and go.)
    // Each with its kind by its place in the list, which the file says: so also for a list with no copy yet.
    // (A runtime built before 2026-11-29 has no such call: there the kind is asked by path, of a copy that is there.)
    const listed = runtime.with(artboard, (at, atLen) =>
      Array.from({ length: x.zuri_instance_property_count(handle, at, atLen) }, (_, i): [string, number | undefined] => [
        runtime.string((b, c) => x.zuri_instance_property_name(handle, at, atLen, i, b, c)),
        x.zuri_instance_property_type?.(handle, at, atLen, i),
      ]));
    return listed.map(([name, kind]) =>
      runtime.with(artboard ? `${artboard}/${name}` : name, (ptr, len) => {
        const type = TYPES[kind ?? x.zuri_instance_property_type_of(handle, ptr, len)];
        if (type !== 'enum') return { name, type };
        const options = Array.from({ length: x.zuri_instance_property_option_count(handle, ptr, len) }, (_, o) =>
          runtime.string((b, c) => x.zuri_instance_property_option_name(handle, ptr, len, o, b, c)));
        return { name, type, options };
      }));
  }

  /**
   * Start playback. With a name, plays that state machine or animation. With no name,
   * plays the first state machine, or the first animation if there is none.
   */
  play(name?: string): void {
    if (name === undefined) {
      this.x.zuri_instance_autoplay(this.handle);
      return;
    }
    if (this.stateMachines.includes(name)) this.playStateMachine(name);
    else if (this.animations.includes(name)) this.playAnimation(name);
    else throw new Error(`Zuri: nothing to play named "${name}". State machines: ${this.stateMachines.join(', ') || '(none)'}. Animations: ${this.animations.join(', ') || '(none)'}`);
  }

  /** Play a state machine by name (use this when an animation shares the name). */
  playStateMachine(name: string): void {
    const index = this.stateMachines.indexOf(name);
    if (index < 0) throw new Error(`Zuri: no state machine named "${name}". State machines: ${this.stateMachines.join(', ') || '(none)'}`);
    this.x.zuri_instance_play_state_machine(this.handle, index);
  }

  /** Play one animation directly, without a state machine. */
  playAnimation(name: string): void {
    const index = this.animations.indexOf(name);
    if (index < 0) throw new Error(`Zuri: no animation named "${name}". Animations: ${this.animations.join(', ') || '(none)'}`);
    this.x.zuri_instance_play_animation(this.handle, index);
  }

  /**
   * Jump the animation started with `playAnimation` to `seconds` on its timeline. The next
   * `advance` (0 is fine) shows it. Throws when no animation is playing directly.
   */
  seek(seconds: number): void {
    if (!this.x.zuri_instance_seek(this.handle, seconds)) throw new Error('Zuri: seek needs an animation started with playAnimation()');
  }

  /** Names of the events this artboard declares (what `events()` can report). */
  get declaredEvents(): string[] {
    return this.list('zuri_instance_declared_event_count', 'zuri_instance_declared_event_name');
  }

  /** Object ids of the State each layer of the playing state machine is in (null: none). */
  get layerStates(): (number | null)[] {
    return Array.from({ length: this.x.zuri_instance_layer_count(this.handle) }, (_, i) => {
      const id = this.x.zuri_instance_layer_state(this.handle, i) >>> 0;
      return id === NONE ? null : id;
    });
  }

  /** Advance by `seconds`. Returns false when nothing changed, so the draw can be skipped. */
  advance(seconds: number): boolean {
    return this.x.zuri_instance_advance(this.handle, seconds) !== 0;
  }

  /**
   * The type of the property a name refers to, or null if there is none to read and to
   * write (in a list: where the copy is not there). A name can be a path into a nested
   * artboard: `card/title` is the property `title` of the artboard nested under the name
   * `card` (every getter and setter here takes one); `properties` lists the outer
   * artboard's and `propertiesIn('card')` those of the one nested there.
   */
  propertyType(name: string): PropertyType | null {
    const [ptr, len] = this.name(name);
    return TYPES[this.x.zuri_instance_property_type_of(this.handle, ptr, len)] ?? null;
  }

  /** `setting`: a setter was refused (a property that is there can still not be the host's to set). */
  private missing(name: string, setting = false): Error {
    // For a path, the list is of where it starts: the part before the first "/" names a nested artboard.
    const hint = name.includes('/') ? ' (a path: the part before each "/" is the name of a NestedArtboard)' : '';
    const type = setting && name.includes('/') && this.propertyType(name);
    if (type) {
      return new Error(`Zuri: "${name}" (${type}) was not set: the value is not one it takes, or the artboard around it writes this property (a Bind with \`into\`), and then the outer property is the one to set`);
    }
    return new Error(`Zuri: no view-model property "${name}"${hint}. Properties: ${this.properties.map((p) => p.name).join(', ') || '(none)'}`);
  }
  setNumber(name: string, value: number): void {
    const [ptr, len] = this.name(name);
    if (!this.x.zuri_instance_set_number(this.handle, ptr, len, value)) throw this.missing(name, true);
  }
  getNumber(name: string): number {
    const [ptr, len] = this.name(name);
    if (!this.x.zuri_instance_get_number(this.handle, ptr, len, this.scratch)) throw this.missing(name);
    return this.f32()[0];
  }
  setBoolean(name: string, value: boolean): void {
    this.setNumber(name, value ? 1 : 0);
  }
  getBoolean(name: string): boolean {
    return this.getNumber(name) !== 0;
  }
  setColor(name: string, color: string | number): void {
    const [ptr, len] = this.name(name);
    if (!this.x.zuri_instance_set_color(this.handle, ptr, len, parseColor(color))) throw this.missing(name, true);
  }
  getColor(name: string): string {
    const [ptr, len] = this.name(name);
    if (!this.x.zuri_instance_get_color(this.handle, ptr, len, this.scratch)) throw this.missing(name);
    return formatColor(new Uint32Array(this.x.memory.buffer, this.scratch, 1)[0]);
  }
  setString(name: string, value: string): void {
    const [ptr, len] = this.name(name);
    if (!this.runtime.with(value, (v, vlen) => this.x.zuri_instance_set_string(this.handle, ptr, len, v, vlen))) throw this.missing(name, true);
  }
  getString(name: string): string {
    // The C call gives "" for a missing property as for an empty string: ask first.
    if (this.propertyType(name) === null) throw this.missing(name);
    const [ptr, len] = this.name(name);
    return this.runtime.string((b, c) => this.x.zuri_instance_get_string(this.handle, ptr, len, b, c));
  }
  /** Fire a trigger property. */
  fire(name: string): void {
    const [ptr, len] = this.name(name);
    if (!this.x.zuri_instance_fire(this.handle, ptr, len)) throw this.missing(name);
  }

  /**
   * Report a key going down or up to the scene's `keyDown` / `keyUp` Listeners. `key` is
   * `KeyboardEvent.key`. True when a Listener reacted.
   */
  key(key: string, down: boolean): boolean {
    const [ptr, len] = this.name(key);
    return this.x.zuri_instance_key(this.handle, ptr, len, down ? 1 : 0) !== 0;
  }

  /**
   * A key's press for the TextInput that has the focus, with the keys held: `mods` as Rive's
   * KeyModifiers (Shift 1, Ctrl 2, Alt 4, Meta 8), `system` the one that is the system's (Meta 8
   * on Apple's systems, Ctrl 2 elsewhere). True where it took it (the arrows, Home, End,
   * Backspace, Delete, Shift to select, the system key's A); the Listeners are not told: give a
   * key it did not take to `key` (Tab to `focusNext`).
   */
  editKey(key: string, mods: number, system: number): boolean {
    // (The lite build has no text input.)
    if (!this.x.zuri_instance_edit_key) return false;
    const [ptr, len] = this.name(key);
    return this.x.zuri_instance_edit_key(this.handle, ptr, len, mods, system) !== 0;
  }

  /** Whether a TextInput has the focus: what is typed is its (`typeText`). */
  typing(): boolean {
    return !!this.x.zuri_instance_typing && this.x.zuri_instance_typing(this.handle) !== 0;
  }

  /** Text typed or pasted into the TextInput that has the focus, in place of what is selected. False where none has it, or none of it fits. */
  typeText(text: string): boolean {
    return !!this.x.zuri_instance_type_text && this.runtime.with(text, (ptr, len) => this.x.zuri_instance_type_text(this.handle, ptr, len) !== 0);
  }

  /** What is selected in the TextInput that has the focus, for a copy: '' for none (or one that is `obscured`). */
  selectedText(): string {
    if (!this.x.zuri_instance_selected_text) return '';
    return this.runtime.string((b, c) => this.x.zuri_instance_selected_text(this.handle, b, c));
  }

  /** Where the caret of the TextInput that has the focus is on the canvas, as last drawn: its top's x and y and its height, in the canvas's pixels; null where none has the focus. */
  caret(): [number, number, number] | null {
    const [x, s] = [this.x, this.scratch];
    if (!x.zuri_instance_caret?.(this.handle, s, s + 4, s + 8)) return null;
    return [...this.f32().slice(0, 3)] as [number, number, number];
  }

  /**
   * A gamepad came, for the scene's `gamepad` Listeners: your number for it, whether it is the
   * standard gamepad (the Gamepad API's `mapping === 'standard'`), its buttons' values (0 to 1)
   * and its axes' (-1 to 1). The player reports the page's gamepads itself.
   */
  gamepadConnected(id: number, standard: boolean, buttons: number[], axes: number[]): void {
    // (A runtime from before gamepads has none.)
    if (!this.x.zuri_instance_gamepad_connected) return;
    this.runtime.with(floats(buttons), (b) =>
      this.runtime.with(floats(axes), (a) => this.x.zuri_instance_gamepad_connected(this.handle, id, standard ? 1 : 0, b, buttons.length, a, axes.length)),
    );
  }

  /** What changed on gamepad `id` (changes only: a button at half or more is a press each time, as Rive's). True where a `gamepad` Listener hears one of those buttons (down or up) or axes (as `key`'s); false too where it never came, or a change names what it has not. */
  gamepadUpdate(id: number, changes: { axis: boolean; index: number; value: number }[]): boolean {
    if (!this.x.zuri_instance_gamepad_update) return false;
    const axis = new Uint8Array(changes.map((c) => (c.axis ? 1 : 0)));
    const index = new Uint8Array(new Uint32Array(changes.map((c) => c.index)).buffer);
    const value = floats(changes.map((c) => c.value));
    return this.runtime.with(axis, (a) =>
      this.runtime.with(index, (i) => this.runtime.with(value, (v) => this.x.zuri_instance_gamepad_update(this.handle, id, a, i, v, changes.length) !== 0)),
    );
  }

  /** Gamepad `id` went. */
  gamepadDisconnected(id: number): void {
    this.x.zuri_instance_gamepad_disconnected?.(this.handle, id);
  }

  /**
   * Tab (with `back`, Shift-Tab): the keyboard's focus goes on to the next object with a
   * Focus that Tab stops at. True while the focus is in the scene after it (a scope's `stop`
   * edge may keep it where it is); false where it left the scene, past the last (nothing has
   * focus): the page should move its own focus on.
   */
  focusNext(back = false): boolean {
    return this.x.zuri_instance_focus_next(this.handle, back ? 1 : 0) !== 0;
  }

  /** An arrow key: the focus goes to the nearest object Tab stops at the way (`dx`, `dy`) points (y down; with nothing focused, the first). False where none is that way. */
  focusToward(dx: number, dy: number): boolean {
    return this.x.zuri_instance_focus_toward(this.handle, dx, dy) !== 0;
  }

  /** Give the focus to the object named `name` (one with a Focus), or with `null` take it off everything. False where none can have it. */
  focus(name: string | null): boolean {
    const [ptr, len] = name === null ? [0, 0] : this.name(name);
    return this.x.zuri_instance_focus(this.handle, ptr, len) !== 0;
  }

  /** The name of the object that has the keyboard's focus: '' for none (or for one without a name). */
  focused(): string {
    return this.runtime.string((b, c) => this.x.zuri_instance_focused(this.handle, b, c));
  }

  /**
   * Pointer input in the pixel space of the last `render`. A press that moves a Layout
   * that scrolls is a scroll: until it is let go the scene's Listeners hear only that
   * the pointer has left. Report `up` or `exit` for every `down`: until then the press is
   * open and the Layouts it holds follow every `move`.
   *
   * The scene has one pointer and one button, and the runtime keeps to them. Pass every
   * pointer's events with its `pointer` (`PointerEvent.pointerId`) and, for `down` and
   * `up`, the `button` that went down or up (0 is the primary one): a press begins when
   * a primary button goes down and ends when it goes up or its pointer leaves, and
   * meanwhile no other pointer is the scene's. True when the event was the scene's.
   * (A browser's `pointerup` is of the last button let go, whichever it is: see what
   * `ZuriPlayer` passes.)
   */
  pointer(kind: PointerKind, x: number, y: number, pointer = 0, button = 0): boolean {
    return this.x.zuri_instance_pointer(this.handle, POINTERS.indexOf(kind), x, y, pointer, button) !== 0;
  }

  /**
   * How far, in pixels of the last `render`, a press may go along a Layout that scrolls
   * before the Layout goes with it and the press is a scroll, no longer a tap (8 until
   * set; a negative number, an infinite one or NaN is not taken). `ZuriPlayer` sets it
   * at every press, to `dragThreshold` of the pointer and the canvas; a host that feeds
   * `pointer` itself sets its own.
   */
  setDragThreshold(pixels: number): void {
    this.x.zuri_instance_set_drag_threshold(this.handle, pixels);
  }

  /**
   * The wheel was turned, or two fingers went over a trackpad, with the pointer at
   * (`x`, `y`): `dx` and `dy` are how far to scroll, in pixels of the last `render`, down
   * and to the right being further into the content. The innermost Layout there that
   * scrolls along it and has further to go that way goes by it. True when one moved:
   * where none did, leave the event to the page. `ZuriPlayer` does this for its canvas.
   */
  wheel(x: number, y: number, dx: number, dy: number): boolean {
    return this.x.zuri_instance_wheel(this.handle, x, y, dx, dy) !== 0;
  }
  /** Whether the wheel could ever scroll something: the scene has a Layout that scrolls, at some level. */
  get canScroll(): boolean {
    return this.x.zuri_instance_can_scroll(this.handle) !== 0;
  }

  /** Names of the events emitted since the last call. */
  events(): string[] {
    return this.reports().map((event) => event.name);
  }

  /** The events emitted since the last call (this or `events`), each with what it asks of the host. */
  reports(): Report[] {
    const { x } = this;
    const count = x.zuri_instance_poll_events(this.handle);
    const out = x.zuri_alloc(4);
    const list = Array.from({ length: count }, (_, i) => {
      const sound = x.zuri_instance_event_sound(this.handle, i, out) >>> 0;
      const volume = sound === 0xffffffff ? 1 : new Float32Array(x.memory.buffer, out, 1)[0];
      // (Nor, in one from before 2026-12-08, how it plays its sound.)
      const [how, pitch] = x.zuri_instance_event_sound_how ? [x.zuri_instance_event_sound_how(this.handle, i, out), new Float32Array(x.memory.buffer, out, 1)[0]] : [0, 1];
      // (A build of the runtime from before events had addresses has no such function.)
      const url = x.zuri_instance_event_url ? this.runtime.string((b, c) => x.zuri_instance_event_url(this.handle, i, b, c, out)) : '';
      return {
        name: this.runtime.string((b, c) => x.zuri_instance_event_name(this.handle, i, b, c)),
        // (Nor, in one from before 2026-11-29, a function that says where an event came from.)
        from: x.zuri_instance_event_from ? this.runtime.string((b, c) => x.zuri_instance_event_from(this.handle, i, b, c)) : '',
        sound: sound === 0xffffffff ? null : sound,
        volume,
        pitch,
        loop: (how & 1) !== 0,
        stops: (how & 2) !== 0,
        url: url || null,
        target: URL_TARGETS[url ? new Uint32Array(x.memory.buffer, out, 1)[0] : 0] ?? 'blank',
      };
    });
    x.zuri_free(out, 4);
    return list;
  }

  /**
   * What the instance's scripts said since the last call (an error, a call past its time
   * limit, what one printed), oldest first. (The lite runs none: none.)
   */
  scriptMessages(): string[] {
    const { x } = this;
    // (A build of the runtime from before 2026-12-02 has no such function.)
    const count = x.zuri_instance_poll_script_messages ? x.zuri_instance_poll_script_messages(this.handle) : 0;
    return Array.from({ length: count }, (_, i) => this.runtime.string((b, c) => x.zuri_instance_script_message(this.handle, i, b, c)));
  }

  /**
   * Render a frame. Returns straight-alpha RGBA pixels that live in wasm memory: use them
   * (for example `new ImageData(pixels, width, height)`) before the next call into Zuri.
   */
  render(width: number, height: number, options: RenderOptions = {}): Uint8ClampedArray {
    const len = width * height * 4;
    if (len !== this.pixelsLen) {
      if (this.pixels) this.x.zuri_free(this.pixels, this.pixelsLen);
      this.pixels = this.x.zuri_alloc(len);
      this.pixelsLen = len;
    }
    const background = options.background === undefined ? 0 : parseColor(options.background);
    let ok: number;
    if (options.view) {
      this.f32().set(options.view);
      ok = this.x.zuri_instance_render_view(this.handle, this.pixels, width, height, this.scratch, background, options.premultiplied ? 1 : 0);
    } else {
      ok = this.x.zuri_instance_render(this.handle, this.pixels, width, height, fitOf(options), background, options.premultiplied ? 1 : 0);
    }
    if (!ok) throw this.runtime.error('could not render');
    return new Uint8ClampedArray(this.x.memory.buffer, this.pixels, len);
  }

  /**
   * A frame as a stream of rows and paints, for a compositor of the page's own: what
   * `render` would draw, not drawn (see `FrameStream`). The arrays are copies. Every build
   * but the lite records one.
   */
  record(width: number, height: number, options: Pick<RenderOptions, 'fit' | 'align'> = {}): FrameStream {
    if (!this.x.zuri_instance_record) throw new Error('this build records no stream (the lite)');
    const at = this.x.zuri_instance_record(this.handle, width, height, fitOf(options), this.scratch);
    if (!at) throw this.runtime.error('could not record');
    const len = new Uint32Array(this.x.memory.buffer, this.scratch, 1)[0];
    return decodeStream(new Uint8Array(this.x.memory.buffer, at, len).slice());
  }

  /** Whether this build records frames as streams (`record`): every one but the lite. */
  get records(): boolean {
    return !!this.x.zuri_instance_record;
  }

  /** Shader paints the last render needs pixels for (see `ShaderHost`). */
  shaderRequests(): ShaderRequest[] {
    return Array.from({ length: this.x.zuri_instance_shader_request_count(this.handle) }, (_, i) => {
      this.x.zuri_instance_shader_request(this.handle, i, this.scratch);
      const u = new Uint32Array(this.x.memory.buffer, this.scratch, 4);
      const f = new Float32Array(this.x.memory.buffer, this.scratch + 16, 5);
      return { paint: u[0], asset: u[1], width: u[2], height: u[3], params: [f[0], f[1], f[2], f[3]], time: f[4] };
    });
  }
  /** Supply the pixels of a shader paint (straight-alpha RGBA, rows top to bottom). */
  setShaderTexture(paint: number, width: number, height: number, rgba: Uint8Array): void {
    this.runtime.with(rgba, (ptr) => this.x.zuri_instance_set_shader_texture(this.handle, paint, width, height, ptr));
  }
  /**
   * Say the page draws a shader paint itself on the GPU, `width` by `height` (as its request
   * asked), in place of `setShaderTexture`: a recorded frame has it as an image of no pixels,
   * with `shader`, the paint's id; `render` paints the paint's own color. Every build but the lite.
   */
  setShaderDrawn(paint: number, width: number, height: number): void {
    this.x.zuri_instance_set_shader_drawn?.(this.handle, paint, width, height);
  }

  /**
   * Say the page draws 3D Models on the GPU (`ModelHost`), in textures of at most `most` pixels a
   * side (its GPU's: `StreamCompositor.largest`; 0: not): a recorded frame then has each as an
   * image of no pixels, keyed as a request of its triangles (`modelRequests`); one past `most`
   * the CPU draws. A render draws them on the CPU either way. Every build but the lite.
   */
  setModelsDrawn(most: number): void {
    this.x.zuri_instance_set_models_drawn?.(this.handle, most);
  }

  /** The Models the last record has drawn on the GPU (see `setModelsDrawn`), each's corners a copy. */
  modelRequests(): ModelRequest[] {
    const x = this.x;
    if (!x.zuri_instance_model_request_count) return [];
    return Array.from({ length: x.zuri_instance_model_request_count(this.handle) }, (_, i) => {
      x.zuri_instance_model_request(this.handle, i, this.scratch);
      const [key, width, height, texture, corners] = new Uint32Array(x.memory.buffer, this.scratch, 5);
      const at = x.zuri_instance_model_corners(this.handle, i);
      return { key, width, height, texture: texture === NONE ? null : texture, corners: new Float32Array(x.memory.buffer, at, corners * 12).slice() };
    });
  }

  /** Id of the top-most object under a pixel of the last render, or null. For editors. */
  hitTest(x: number, y: number): number | null {
    const id = this.x.zuri_instance_hit_test(this.handle, x, y) >>> 0;
    return id === NONE ? null : id;
  }
  /**
   * The value an object currently draws with, after animation and data binding, for a
   * schema property key (see `zuri schema`). Numbers, booleans and enums come back as a
   * number; null if the object has no such number property (colors: `propertyColor`).
   */
  property(object: number, key: number): number | null {
    return this.x.zuri_instance_get_property(this.handle, object, key, this.scratch) ? this.f32()[0] : null;
  }
  /** Like `property`, for color properties: 0xAARRGGBB, or null. */
  propertyColor(object: number, key: number): number | null {
    return this.x.zuri_instance_get_property_color(this.handle, object, key, this.scratch) ? new Uint32Array(this.x.memory.buffer, this.scratch, 1)[0] : null;
  }

  /** Artboard-space bounding box `[x0, y0, x1, y1]` of an object and its contents. */
  bounds(object: number): [number, number, number, number] | null {
    if (!this.x.zuri_instance_bounds(this.handle, object, this.scratch)) return null;
    const f = this.f32();
    return [f[0], f[1], f[2], f[3]];
  }
  /** Object-to-artboard transform. */
  worldMatrix(object: number): Matrix | null {
    if (!this.x.zuri_instance_world_matrix(this.handle, object, this.scratch)) return null;
    const f = this.f32();
    return [f[0], f[1], f[2], f[3], f[4], f[5]];
  }

  free(): void {
    if (!this.handle) return;
    for (const [ptr, len] of this.names.values()) this.x.zuri_free(ptr, len);
    if (this.pixels) this.x.zuri_free(this.pixels, this.pixelsLen);
    this.x.zuri_free(this.scratch, 40);
    this.x.zuri_instance_free(this.handle);
    this.handle = 0;
  }
}

/**
 * Draws shader paints with WebGL2 and hands the pixels back to an instance; or, given a
 * compositor's context (`StreamCompositor.gl`), draws each into a texture of that context
 * (`textures`, by paint), and tells the instance so (`setShaderDrawn`): no pixels read back.
 * The GLSL comes from the file (`zuri build` translates each shader's WGSL).
 */
export class ShaderHost {
  /** The context the hosts without a compositor's share: a browser keeps few (16 in Chrome), and takes the oldest away. */
  // ponytail: kept once made, as large as the largest paint; let it go with its last host if a page minds.
  private static shared?: { canvas: OffscreenCanvas | HTMLCanvasElement; gl: WebGL2RenderingContext | null };
  private canvas?: OffscreenCanvas | HTMLCanvasElement;
  private gl: WebGL2RenderingContext | null;
  private programs = new Map<number, WebGLProgram | null>();
  private uniforms: WebGLBuffer | null = null;
  /** Each paint drawn on the GPU (with a compositor's context): its texture (premultiplied, its rows from the top) and its size. */
  readonly textures = new Map<number, { texture: WebGLTexture; width: number; height: number }>();
  private target: WebGLFramebuffer | null = null;

  constructor(
    private file: ZuriFile,
    gl?: WebGL2RenderingContext,
  ) {
    if (gl) {
      this.gl = gl;
      return;
    }
    // (One the browser refused is asked for again.)
    if (!ShaderHost.shared?.gl || ShaderHost.shared.gl.isContextLost()) {
      const canvas = typeof OffscreenCanvas === 'undefined' ? document.createElement('canvas') : new OffscreenCanvas(1, 1);
      ShaderHost.shared = { canvas, gl: canvas.getContext('webgl2', { premultipliedAlpha: false, alpha: true, antialias: false }) as WebGL2RenderingContext | null };
    }
    ({ canvas: this.canvas, gl: this.gl } = ShaderHost.shared);
  }

  /** Whether the context is gone, and with it all that was made in it: a new host draws again. */
  get lost(): boolean {
    return !!this.gl?.isContextLost();
  }

  private program(asset: number): WebGLProgram | null {
    const gl = this.gl!;
    if (this.programs.has(asset)) return this.programs.get(asset)!;
    const compile = (type: number, source: string) => {
      const shader = gl.createShader(type)!;
      gl.shaderSource(shader, source);
      gl.compileShader(shader);
      if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) console.warn('Zuri: shader failed to compile:', gl.getShaderInfoLog(shader));
      return shader;
    };
    // One triangle that covers the viewport.
    const vertex = '#version 300 es\nvoid main(){vec2 p=vec2(float((gl_VertexID<<1)&2),float(gl_VertexID&2));gl_Position=vec4(p*2.0-1.0,0.0,1.0);}';
    const program = gl.createProgram()!;
    gl.attachShader(program, compile(gl.VERTEX_SHADER, vertex));
    gl.attachShader(program, compile(gl.FRAGMENT_SHADER, this.file.shaderSource(asset, 'glsl')));
    gl.linkProgram(program);
    const ok = gl.getProgramParameter(program, gl.LINK_STATUS) as boolean;
    if (ok && gl.getProgramParameter(program, gl.ACTIVE_UNIFORM_BLOCKS) > 0) gl.uniformBlockBinding(program, 0, 0);
    this.programs.set(asset, ok ? program : null);
    return ok ? program : null;
  }

  /**
   * Fulfil every pending shader request of `instance`. True where a paint's texture is made
   * anew on the GPU (its first, or at another size): a frame recorded before has it in its own
   * color, or of its old size, so record it again.
   */
  update(instance: Instance): boolean {
    const gl = this.gl;
    // (A context lost makes nothing: drawn again once it is given back, by a host made anew.)
    if (!gl || gl.isContextLost()) return false;
    const requests = instance.shaderRequests();
    const canvas = this.canvas;
    let first = false;
    if (!canvas) {
      // (A paint not asked for, out of sight, lets its texture go.)
      for (const [paint, { texture }] of this.textures) {
        if (requests.some((r) => r.paint === paint)) continue;
        gl.deleteTexture(texture);
        this.textures.delete(paint);
      }
    }
    for (const request of requests) {
      const program = this.program(request.asset);
      if (!program) continue;
      const { width, height } = request;
      if (!canvas) {
        // (Into a texture of the paint's own, of the size asked, premultiplied as it is written,
        // as the runtime premultiplies what is read back: the compositor samples it as the CPU.)
        const had = this.textures.get(request.paint);
        const texture = had?.texture ?? gl.createTexture()!;
        if (had?.width !== width || had.height !== height) {
          first = true;
          gl.activeTexture(gl.TEXTURE0);
          gl.bindTexture(gl.TEXTURE_2D, texture);
          gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, width, height, 0, gl.RGBA, gl.UNSIGNED_BYTE, null);
          for (const [key, value] of [[gl.TEXTURE_MIN_FILTER, gl.NEAREST], [gl.TEXTURE_MAG_FILTER, gl.NEAREST], [gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE], [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE]]) gl.texParameteri(gl.TEXTURE_2D, key, value);
          this.textures.set(request.paint, { texture, width, height });
        }
        this.target ??= gl.createFramebuffer();
        gl.bindFramebuffer(gl.FRAMEBUFFER, this.target);
        gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, texture, 0);
        gl.enable(gl.BLEND);
        gl.blendFuncSeparate(gl.SRC_ALPHA, gl.ZERO, gl.ONE, gl.ZERO);
      } else if (canvas.width < width || canvas.height < height) {
        canvas.width = Math.max(canvas.width, width);
        canvas.height = Math.max(canvas.height, height);
      }
      // (What the shader discards is clear, not what was drawn here before.)
      gl.clearColor(0, 0, 0, 0);
      gl.clear(gl.COLOR_BUFFER_BIT);
      gl.viewport(0, 0, width, height);
      gl.useProgram(program);
      // struct Zuri { resolution: vec2f, time: f32, _pad: f32, params: vec4f } in std140.
      this.uniforms ??= gl.createBuffer();
      gl.bindBuffer(gl.UNIFORM_BUFFER, this.uniforms);
      gl.bufferData(gl.UNIFORM_BUFFER, new Float32Array([width, height, request.time, 0, ...request.params]), gl.DYNAMIC_DRAW);
      gl.bindBufferBase(gl.UNIFORM_BUFFER, 0, this.uniforms);
      gl.drawArrays(gl.TRIANGLES, 0, 3);
      if (!canvas) {
        // (Its rows from the top as the readback's: the row at gl_FragCoord.y = 0.5 first.)
        gl.bindFramebuffer(gl.FRAMEBUFFER, null);
        instance.setShaderDrawn(request.paint, width, height);
        continue;
      }
      // WGSL's position has y = 0 at the top; readPixels returns the row with
      // gl_FragCoord.y = 0.5 first. Treating that row as the top row matches WGSL exactly.
      const pixels = new Uint8Array(width * height * 4);
      gl.readPixels(0, 0, width, height, gl.RGBA, gl.UNSIGNED_BYTE, pixels);
      instance.setShaderTexture(request.paint, width, height, pixels);
    }
    return first;
  }

  /** Let go of what it made on the GPU (in a compositor's context, which outlives it). */
  dispose(): void {
    const gl = this.gl;
    if (!gl || gl.isContextLost()) return;
    this.textures.forEach(({ texture }) => gl.deleteTexture(texture));
    this.programs.forEach((program) => gl.deleteProgram(program));
    gl.deleteFramebuffer(this.target);
    gl.deleteBuffer(this.uniforms);
    this.textures.clear();
    this.programs.clear();
  }
}

const URL_TARGETS = ['blank', 'self', 'parent', 'top'] as const;

/**
 * A 3D Model the page draws on the GPU (see `Instance.setModelsDrawn`, `ModelHost`): its texture's
 * size (twice its box), the image asset it is painted with, and its triangles, three RGBA texels
 * a corner (clip position; lit color; texture coordinates). The recorded frame's image keyed
 * `key` is it.
 */
export interface ModelRequest {
  key: number;
  width: number;
  height: number;
  texture: number | null;
  corners: Float32Array;
}

/** An event the scene reported, with what it asks of the host. */
export interface Report {
  name: string;
  /**
   * Which nested artboard reported it, as a path the getters and setters take, always with
   * the copy's number: `rows/2` is the third copy of the list `rows`; `''` the artboard's own.
   * So what a row reports can be answered in that row: `inst.setString(from + '/title', ...)`
   * (a path may begin with `/`: the same line serves the artboard's own events).
   */
  from: string;
  /** The sound it plays: the id of an audio asset (see `ZuriFile.sounds`), or null. */
  sound: number | null;
  /** How loud, 0..1. */
  volume: number;
  /** How fast (0.25 to 4), which raises its pitch as much. */
  pitch: number;
  /** Played over and over, until an event `stops` it. */
  loop: boolean;
  /** It stops the sound wherever it plays, instead of starting it. */
  stops: boolean;
  /** The address it asks to have opened, or null. The runtime opens nothing. */
  url: string | null;
  /** Where a browser opens it: a new tab (`blank`), this one, the frame around, or the whole window. */
  target: (typeof URL_TARGETS)[number];
}

export interface PlayerOptions {
  /** URL of a `.zur` file, or its bytes. */
  src: string | URL | Bytes;
  /** Artboard name or index. Default: the first. */
  artboard?: number | string;
  /** Name of the state machine or animation to play. Default: first state machine, else first animation. */
  play?: string;
  /** Start playing immediately. Default true. */
  autoplay?: boolean;
  fit?: Fit;
  /** Default `center`. */
  align?: Alignment;
  /** Color behind the artboard. Default transparent. */
  background?: string;
  /** Cap on devicePixelRatio, to bound the pixel count on very dense screens. Default 2. */
  maxPixelRatio?: number;
  /**
   * Who draws: `cpu` (the default), the runtime's pixels put on a 2D canvas; or `webgl2`, the
   * runtime's coverage and the GPU's shading (`StreamCompositor`), a frame it cannot draw as
   * the runtime would drawn by the CPU and shown the same way. Where WebGL2 or the stream is
   * missing (the lite records none), `cpu`.
   */
  renderer?: 'cpu' | 'webgl2';
  /** Custom wasm build or location. */
  wasm?: WasmSource;
  /** Where the script sandbox (`luau-guest.wasm`) is, with a `wasm` of a build that runs scripts. Default: beside this module. */
  sandbox?: WasmSource;
  /** Called for each event the artboard emits, with its name and what it asks for (a sound, an address). */
  onEvent?: (name: string, event: Report) => void;
  /**
   * Open the address of an event that has one, where the event says (a new tab unless it
   * says otherwise). Only `http:` and `https:` addresses. Default false.
   */
  openUrls?: boolean;
  /** Give up loading: `create` rejects with the signal's reason, and draws nothing on the canvas. (Once there is a player, `destroy` it.) */
  signal?: AbortSignal;
}

// Sound goes out through one AudioContext for the page, shared by every player and
// never closed (so a sound outlives the player that started it). Browsers hold audio
// back until the person has touched the page: the output is opened at the first touch
// or key anywhere on it, and woken again at later ones (a browser may put it to sleep).
let speaker: AudioContext | undefined;
/** The page's audio output: none until the person has touched the page, also when that was before anything here listened for it. */
function output(): AudioContext | undefined {
  try {
    if (!speaker && navigator.userActivation?.hasBeenActive) speaker = new AudioContext();
  } catch {
    // No audio output to be had: the page stays silent.
  }
  return speaker;
}
let listening = false;
function listenForTouch(): void {
  if (listening || typeof AudioContext === 'undefined') return;
  listening = true;
  const wake = () => {
    try {
      speaker ??= new AudioContext();
      // A touch counts when the finger lifts, a mouse press when it goes down.
      if (speaker.state !== 'running') speaker.resume().catch(() => {});
    } catch {
      // No audio output to be had: the page stays silent.
    }
  };
  for (const type of ['pointerdown', 'pointerup', 'keydown']) addEventListener(type, wake, { capture: true, passive: true });
}

/**
 * How far a press may go, in pixels of the render, before it scrolls a Layout: 4 CSS
 * pixels for a mouse and 10 for a finger, a pen or anything else (this project's choice:
 * a hand wobbles more than a mouse), times the render's pixels per CSS pixel. What
 * `ZuriPlayer` sets at every press, and for a host that feeds `Instance.pointer` itself
 * to give `Instance.setDragThreshold`.
 */
export const dragThreshold = (pointerType: string, pixelsPerCssPixel: number): number => (pointerType === 'mouse' ? 4 : 10) * pixelsPerCssPixel;

/**
 * How far a wheel event asks to scroll, in CSS pixels across and down: as it says, or
 * with a line taken as 16 pixels, or a page as the `width` and `height` given (of what
 * the wheel is over). What `ZuriPlayer` gives `Instance.wheel`, times the render's
 * pixels per CSS pixel.
 */
export const wheelPixels = (e: WheelEvent, width: number, height: number): [number, number] => {
  const [across, down] = [[1, 1], [16, 16], [width, height]][e.deltaMode] ?? [1, 1];
  return [e.deltaX * across, e.deltaY * down];
};

/**
 * A file's sounds, decoded by the browser, and the playing of them. `ZuriPlayer` has one
 * for the sounds of its events; a frame loop of your own makes one and calls `play` for
 * each of `instance.reports()` that has a sound.
 */
export class Sounds {
  /** Each sound by audio asset id, decoded or on its way; nothing for one the browser cannot decode. */
  private decoded = new Map<number, Promise<AudioBuffer | void>>();
  /** What is playing, each with its sound's id; and what is still to start (decoding, or the
   * output waking), each with its id and whether it plays over and over: a stop takes it out. */
  private playing = new Map<AudioBufferSourceNode, number>();
  private pending = new Set<{ id: number; loop: boolean }>();

  /** Decoding starts here, in the background: nothing waits for it. */
  constructor(file: ZuriFile) {
    const sounds = file.sounds;
    if (!sounds.length || typeof OfflineAudioContext === 'undefined') return;
    listenForTouch();
    // Decoding needs no audio output, so none is opened for it.
    const decoder = new OfflineAudioContext(1, 1, 44100);
    for (const { id, bytes } of sounds) {
      const decoding = decoder.decodeAudioData(bytes.buffer as ArrayBuffer);
      this.decoded.set(id, decoding.catch(() => console.warn(`Zuri: the browser cannot decode sound ${id} of this file; it will not play`)));
    }
  }

  /** Play the sound with this audio asset id, if the page may make sound now (or within a moment): `pitch` times as fast, and over and over with `loop`. */
  play(id: number, volume: number, pitch = 1, loop = false): void {
    const [decoding, out, asked, ticket] = [this.decoded.get(id), output(), performance.now(), { id, loop }];
    if (!decoding || !out) return;
    this.pending.add(ticket);
    // The sound may still be decoding, and the output still waking from the touch that
    // caused it. A sound that would only start much later is dropped.
    Promise.all([decoding, out.resume()]).then(
      ([buffer]) => {
        // (A sound that plays over and over is started however late: once, it is let go.)
        if (!this.pending.delete(ticket) || !buffer || (!loop && performance.now() - asked > 300)) return;
        const source = out.createBufferSource();
        const gain = out.createGain();
        source.buffer = buffer;
        source.playbackRate.value = pitch;
        source.loop = loop;
        gain.gain.value = volume;
        source.connect(gain).connect(out.destination);
        source.onended = () => this.playing.delete(source);
        this.playing.set(source, id);
        source.start();
      },
      () => this.pending.delete(ticket),
    );
  }

  /** Cut off what plays over and over (what plays once ends by itself). */
  stopLoops(): void {
    for (const source of this.playing.keys()) if (source.loop) this.cut(source);
    for (const ticket of this.pending) if (ticket.loop) this.pending.delete(ticket);
  }

  /** Cut off what is playing: all of it, or each playing of the sound with this id. */
  stop(id?: number): void {
    for (const [source, of] of this.playing) if (id === undefined || of === id) this.cut(source);
    for (const ticket of this.pending) if (id === undefined || ticket.id === id) this.pending.delete(ticket);
  }

  /** (Out of the list at once: what is cut off is not cut off again before it has ended.) */
  private cut(source: AudioBufferSourceNode): void {
    this.playing.delete(source);
    source.stop();
  }
}

/** Plays a `.zur` file on a canvas: sizing, frame loop, pointer input, shader paints, sounds. */
export class ZuriPlayer {
  private frame = 0;
  private last = 0;
  private stale = true;
  private visible = true;
  private observers: { disconnect(): void }[] = [];
  private abort = new AbortController();
  private shaders?: ShaderHost;
  /** What draws the frame's 3D Models on the GPU, with the compositor. */
  private models?: ModelHost;
  private ctx: CanvasRenderingContext2D | null = null;
  private gpu: StreamCompositor | null = null;
  /** The background, premultiplied, 0 to 1, for the GPU. */
  private behind: [number, number, number, number] = [0, 0, 0, 0];
  /** Whether a frame could not be drawn at all (said once). */
  private unshown = false;
  private running = false;
  private sounds: Sounds;
  private quiet = false;
  /** The sounds the scene has asked to play over and over (until an event stops one), by id: what plays
   * while the player plays and is not muted; and whether a pause or muting has stopped them. */
  private loops = new Map<number, { volume: number; pitch: number }>();
  private silenced = false;
  private paused = false;
  /** The page's focus follows the scene's, and the hidden text box the caret, at each frame drawn. */
  private atCaret?: () => void;
  /** Keep the sounds of the file's events quiet (what plays over and over stops, and plays again when unmuted). */
  get muted(): boolean {
    return this.quiet;
  }
  set muted(on: boolean) {
    this.quiet = on;
    if (on) this.hush();
    else if (!this.paused) this.resound();
  }
  /** What the scene plays over and over stops, to sound again. */
  private hush(): void {
    this.sounds.stopLoops();
    this.silenced = true;
  }
  /** What a pause or muting stopped sounds again. */
  private resound(): void {
    if (!this.silenced) return;
    this.silenced = false;
    for (const [id, { volume, pitch }] of this.loops) this.sounds.play(id, volume, pitch, true);
  }

  private constructor(readonly canvas: HTMLCanvasElement, readonly file: ZuriFile, readonly instance: Instance, private options: PlayerOptions) {
    // (Tried on a canvas of its own first: a canvas with a WebGL2 context has no 2D one.)
    if (options.renderer === 'webgl2' && instance.records && StreamCompositor.supported()) {
      const gpu = new StreamCompositor(canvas);
      if (gpu.ready) this.gpu = gpu;
      else gpu.dispose();
      // (Its 3D Models drawn on the GPU too, in the compositor's context, within its GPU's textures.)
      if (this.gpu) {
        instance.setModelsDrawn(this.gpu.largest);
        this.models = new ModelHost(file, this.gpu.gl!);
      }
      // (Its context given back: what was drawn is gone, so a frame is drawn whatever changed, at
      // once where the player is paused.)
      canvas.addEventListener(
        'webglcontextrestored',
        () => {
          // (What a shader host or the models' made there is gone with it.)
          this.shaders = undefined;
          if (this.gpu) this.models = new ModelHost(file, this.gpu.gl!);
          this.stale = true;
          if (!this.playing) this.tick(0);
        },
        { signal: this.abort.signal },
      );
      const argb = options.background === undefined ? 0 : parseColor(options.background);
      const a = (argb >>> 24) / 255;
      this.behind = [((argb >>> 16) & 255) / 255 * a, ((argb >>> 8) & 255) / 255 * a, (argb & 255) / 255 * a, a];
    }
    // (A canvas that has a WebGL2 context, its shaders not made, has no 2D one: nothing is drawn.)
    if (!this.gpu) this.ctx = canvas.getContext('2d');
    this.sounds = new Sounds(file);
  }

  static async create(canvas: HTMLCanvasElement, options: PlayerOptions): Promise<ZuriPlayer> {
    const runtime = loadRuntime(options.wasm, options.sandbox);
    const { src, signal } = options;
    // (Said now, not at the first frame drawn.)
    if (options.background !== undefined) parseColor(options.background);
    const bytes = typeof src === 'string' || src instanceof URL
      ? fetch(src, { signal }).then((r) => {
          if (!r.ok) throw new Error(`Zuri: could not fetch ${r.url} (${r.status})`);
          return r.arrayBuffer();
        })
      : src;
    // (Together: one that fails while the other is awaited would be an unhandled rejection.)
    const [ready, data] = await Promise.all([runtime, bytes]);
    const file = await ready.open(data);
    let player: ZuriPlayer;
    let instance: Instance | undefined;
    try {
      await file.decodeImages();
      signal?.throwIfAborted();
      instance = file.instantiate(options.artboard);
      instance.play(options.play);
      player = new ZuriPlayer(canvas, file, instance, options);
    } catch (error) {
      instance?.free();
      file.free();
      throw error;
    }
    player.attach();
    if (options.autoplay !== false) player.play();
    else player.tick(0);
    return player;
  }

  private attach(): void {
    const { canvas, instance } = this;
    const signal = this.abort.signal;
    const at = (e: MouseEvent): [number, number] => {
      const r = canvas.getBoundingClientRect();
      return [(e.clientX - r.left) * (canvas.width / r.width), (e.clientY - r.top) * (canvas.height / r.height)];
    };
    // The runtime follows one pointer, the one that pressed with its primary button: it
    // is told which pointer and which button each event is of, and says whether it took
    // it. A browser tells of the first button to go down and of the last to go up, which
    // may be another: the release is told as of the button that went down.
    const began = new Map<number, number>();
    const send = (kind: PointerKind) => (e: PointerEvent) => {
      if (kind === 'down') began.set(e.pointerId, e.button);
      const button = kind === 'up' ? (began.get(e.pointerId) ?? e.button) : e.button;
      if (kind === 'up' || kind === 'exit') began.delete(e.pointerId);
      if (instance.pointer(kind, ...at(e), e.pointerId, button) && kind === 'down') {
        instance.setDragThreshold(dragThreshold(e.pointerType, canvas.width / canvas.getBoundingClientRect().width));
        // A press holds the pointer: a drag that leaves the canvas (a list being scrolled)
        // goes on, and its release is heard here.
        try {
          canvas.setPointerCapture(e.pointerId);
        } catch {
          // Not a pointer that can be held (an event made by a script).
        }
      }
      this.stale = true;
      // (A press or its release moves the scene's focus; a move does not.)
      if (kind !== 'move') sync();
    };
    canvas.addEventListener('pointermove', send('move'), { signal });
    canvas.addEventListener('pointerdown', send('down'), { signal });
    canvas.addEventListener('pointerup', send('up'), { signal });
    canvas.addEventListener('pointerleave', send('exit'), { signal });
    // The browser took the touch for itself (to pan the page): for the scene it has left.
    canvas.addEventListener('pointercancel', send('exit'), { signal });
    // The browser also says when a capture ends. After a release that is nothing new; in
    // the middle of a press, the press was taken away: for the scene the pointer has left.
    canvas.addEventListener('lostpointercapture', (e) => began.has(e.pointerId) && send('exit')(e), { signal });
    // The wheel scrolls the Layout under the pointer, and the page where there is none
    // to move. (With Ctrl it is the browser's zoom, and a pinch on a trackpad; one that
    // cannot be cancelled is already scrolling the page.) A scene with no Layout that
    // scrolls gets no handler, and the page's scrolling is not made to wait for one.
    if (instance.canScroll) canvas.addEventListener(
      'wheel',
      (e) => {
        const r = canvas.getBoundingClientRect();
        const [dx, dy] = wheelPixels(e, r.width, r.height);
        if (!e.ctrlKey && e.cancelable && instance.wheel(...at(e), dx * (canvas.width / r.width), dy * (canvas.height / r.height))) {
          e.preventDefault();
          this.stale = true;
        }
      },
      { signal, passive: false },
    );
    // Keys reach an element that has focus (give it `tabindex="0"`); inside <zuri-player>
    // that is the element itself, not the canvas in its shadow root.
    const root = canvas.getRootNode();
    const focused = root instanceof ShadowRoot && root.host.localName === 'zuri-player' ? root.host : canvas;
    // The keys the scene reacted to and that are still down. Those are the scene's: they
    // do not also scroll the page. Tab moves the focus on (the scene's first, see below),
    // and keys held with Ctrl / Cmd / Alt stay the browser's shortcuts.
    // (By the key on the keyboard: let go of with Shift down, `d` is released as `D`.)
    const held = new Map<string, string>();
    // (The system's key: Cmd on Apple's, Ctrl elsewhere.)
    const system = /Mac|iPhone|iPad/.test(navigator.platform) ? 8 : 2;
    // A TextInput that has the scene's focus has the page's in a hidden text box over the canvas,
    // so that a phone shows its keyboard and an input method composes in it: what is typed in it
    // is typed into the TextInput (`input`, and what a composition ends with); keys go on as below.
    const typist = document.createElement('textarea');
    typist.setAttribute('aria-label', 'Text');
    typist.setAttribute('autocorrect', 'off');
    Object.assign(typist, { autocapitalize: 'off', autocomplete: 'off', spellcheck: false });
    // (Of 16px: Safari on a phone zooms the page to a field of a smaller font as it is focused.)
    Object.assign(typist.style, { position: 'fixed', width: '1px', height: '1px', opacity: '0', fontSize: '16px', pointerEvents: 'none' });
    typist.tabIndex = -1; // (not Tab's: the scene's focus is)
    // (Nor a screen reader's, but while a TextInput has the focus.)
    typist.ariaHidden = 'true';
    typist.addEventListener('blur', () => (typist.ariaHidden = 'true'));
    canvas.after(typist);
    // (A tap on a phone ends in a mouse press, which would take the page's focus from the box and
    // close the keyboard.)
    canvas.addEventListener('mousedown', (e) => instance.typing() && e.preventDefault(), { signal });
    signal.addEventListener('abort', () => typist.remove());
    // The page's focus follows the scene's: into the box for a TextInput, back to the element
    // when it has gone (a press elsewhere, Tab).
    let leaving = false;
    // (At the caret, as tall as its line: where an input method shows what it composes. At the
    // canvas's corner where the caret's place is not known yet.)
    let placed = '';
    const place = () => {
      const [r, at] = [canvas.getBoundingClientRect(), instance.caret() ?? [0, 0, 0]];
      const [kx, ky] = [r.width / canvas.width, r.height / canvas.height];
      const now = `${r.left + at[0] * kx} ${r.top + at[1] * ky} ${Math.max(1, at[2] * ky)}`;
      // (Written only where it moved: each write lays the page out again.)
      if (now === placed) return;
      placed = now;
      const [left, top, height] = now.split(' ');
      Object.assign(typist.style, { left: `${left}px`, top: `${top}px`, height: `${height}px` });
    };
    // (At each frame drawn the page's focus follows the scene's too: one that code, a Listener or
    // the machine moved; and the box, the caret. Into the box only from the player, or from
    // nothing; from a field of the page's own the person is typing in, the scene's is let go,
    // what is typed going to that field; from anything else (a frame, a button) it waits.)
    this.atCaret = () => {
      // (The element the page's focus is on, inside shadow roots too.)
      let active = document.activeElement;
      while (active?.shadowRoot?.activeElement) active = active.shadowRoot.activeElement;
      if (active && active !== typist && active.matches(':read-write, select')) {
        if (instance.typing()) instance.focus(null);
      } else sync(!active || active === document.body || active === focused || active === typist);
      if (typist.matches(':focus')) place();
    };
    // (And as the page scrolls or its view changes size, as a phone's does for its keyboard.)
    const follow = () => typist.matches(':focus') && place();
    for (const at of [window, window.visualViewport]) for (const type of ['scroll', 'resize']) at?.addEventListener(type, follow, { signal, capture: true, passive: true });
    const sync = (into = true) => {
      const [on, here] = [instance.typing(), typist.matches(':focus')];
      if (on && !here && into) {
        place();
        typist.ariaHidden = null;
        typist.focus({ preventScroll: true });
      } else if (!on && here) {
        // (Back to the element, where it can have the page's focus: from one without `tabindex`,
        // which cannot, the box lets it go, which is no blur of the scene's.)
        (focused as HTMLElement).focus({ preventScroll: true });
        if (typist.matches(':focus')) {
          leaving = true;
          typist.blur();
          leaving = false;
        }
      }
    };
    // (What a composition ends with is typed then: a browser that also reports it as typed after
    // the composition, as Safari does, has it left out.)
    let composed: string | null = null;
    typist.addEventListener('compositionstart', () => (composed = null), { signal });
    typist.addEventListener(
      'compositionend',
      (e) => {
        const { data } = e as CompositionEvent;
        if (data && instance.typeText(data)) this.stale = true;
        [composed, typist.value] = [data, ''];
      },
      { signal },
    );
    typist.addEventListener(
      'input',
      (e) => {
        const { isComposing, inputType, data } = e as InputEvent;
        if (isComposing) return;
        const again = data !== null && data === composed;
        composed = null;
        if (inputType === 'insertLineBreak') instance.editKey('Enter', 0, system);
        else if (inputType === 'deleteContentBackward') instance.editKey('Backspace', 0, system);
        else if (inputType === 'deleteContentForward') instance.editKey('Delete', 0, system);
        else if (data && !again) instance.typeText(data);
        typist.value = '';
        this.stale = true;
      },
      { signal },
    );
    const keys = (e: Event) => {
      const { key, type, repeat, ctrlKey, metaKey, altKey, shiftKey } = e as KeyboardEvent;
      const code = (e as KeyboardEvent).code || key;
      // (What an input method is composing is its own, until the composition ends. Inside
      // <zuri-player> the box is in the element: the element's own hears its keys after it.)
      if ((e as KeyboardEvent).isComposing || key === 'Process') return;
      if (e.currentTarget === focused && e.composedPath()[0] === typist) return;
      if (type === 'keydown') composed = null;
      // A TextInput that has the focus: a letter is typed into it (not with Ctrl / Cmd: those
      // are shortcuts, and copy and paste below; but with AltGr, which Windows reports as Ctrl
      // and Alt), and its key goes on to the key Listeners too, as Rive's; the keys it edits
      // with are its, held down they repeat, as typing does. What it does not take goes on as
      // any key does (Tab to the focus, a shortcut to the page).
      if (type === 'keydown' && instance.typing()) {
        const letter = [...key].length === 1 && ((!ctrlKey && !metaKey) || (e as KeyboardEvent).getModifierState('AltGraph'));
        if (letter ? instance.typeText(key) : instance.editKey(key, (shiftKey ? 1 : 0) | (ctrlKey ? 2 : 0) | (altKey ? 4 : 0) | (metaKey ? 8 : 0), system)) {
          if (letter && !repeat && instance.key(key, true)) held.set(code, key);
          e.preventDefault();
          return;
        }
      }
      // A key the scene has down is let go of as it went down, whatever is held with it by now.
      const down = held.get(code);
      if (type === 'keyup' && down !== undefined) {
        held.delete(code);
        instance.key(down, false);
        return sync();
      }
      if (ctrlKey || metaKey || altKey) return;
      // A key that is held down repeats; the scene hears it once. (No redraw to ask for:
      // a key the scene reacts to makes its next advance report a change.)
      if (!repeat && instance.key(key, type === 'keydown') && type === 'keydown') held.set(code, key);
      if (held.has(code) && key !== 'Tab') e.preventDefault();
      // Tab moves the scene's focus while it has somewhere to go (objects with a Focus); past
      // the last (or with Shift the first) it leaves the scene, and the page's focus moves on.
      if (key === 'Tab' && type === 'keydown' && instance.focusNext(shiftKey)) e.preventDefault();
      sync();
    };
    for (const to of [focused, typist]) {
      to.addEventListener('keydown', keys, { signal });
      to.addEventListener('keyup', keys, { signal });
    }
    // Copy, cut and paste, while a TextInput in the scene has the focus and the page's is here.
    const clip = (e: Event) => {
      const { type, clipboardData } = e as ClipboardEvent;
      if (!clipboardData || !instance.typing() || !(focused.matches(':focus') || typist.matches(':focus'))) return;
      if (type === 'paste') instance.typeText(clipboardData.getData('text/plain'));
      else {
        const text = instance.selectedText();
        if (!text) return;
        clipboardData.setData('text/plain', text);
        if (type === 'cut') instance.editKey('Backspace', 0, system);
      }
      e.preventDefault();
    };
    for (const type of ['copy', 'cut', 'paste']) document.addEventListener(type, clip, { signal });
    // A key still down when the focus leaves would never be released.
    // (Nor does the scene keep its focus when the page's has gone to another element; it
    // does when the window has only gone to the back.)
    // (From the element to its text box and back the focus is still the scene's.)
    const release = (e: Event) => {
      for (const key of held.values()) instance.key(key, false);
      held.clear();
      const to = (e as FocusEvent).relatedTarget;
      if (document.hasFocus() && to !== typist && to !== focused && !leaving) instance.focus(null);
    };
    for (const from of [focused, typist]) from.addEventListener('blur', release, { signal });
    // Tab from the page into the element goes on to the scene's first object, and Shift-Tab
    // (from what follows the element) to its last. Not a press (the browser's `:focus-visible`
    // tells the keyboard from it): Listeners give focus then.
    const enter = (e: Event) => {
      const from = (e as FocusEvent).relatedTarget;
      // (Not from its own text box: Tab out of the scene from a TextInput leaves it.)
      if (from instanceof Node && from !== typist && focused.matches(':focus-visible') && !instance.focused()) {
        instance.focusNext(!!(focused.compareDocumentPosition(from) & Node.DOCUMENT_POSITION_FOLLOWING));
      }
    };
    focused.addEventListener('focus', enter, { signal });

    // (A canvas is blank once its size is set: a player that is paused draws its frame again.)
    const resize = new ResizeObserver(() => {
      this.resize();
      if (!this.running) this.tick(0);
    });
    resize.observe(canvas);
    // Off-screen players stop ticking entirely.
    const seen = new IntersectionObserver(([entry]) => (this.visible = entry.isIntersecting));
    seen.observe(canvas);
    this.observers.push(resize, seen);
    this.resize();
  }

  /** Match the canvas backing store to its CSS size and the device pixel ratio. */
  resize(): void {
    const ratio = Math.min(globalThis.devicePixelRatio || 1, this.options.maxPixelRatio ?? 2);
    const rect = this.canvas.getBoundingClientRect();
    // (No more a side than the runtime draws, 16384, nor the GPU where it draws: the page
    // stretches the rest, both sides alike.)
    const k = ratio * Math.min(1, (this.gpu?.largest ?? 16384) / Math.max(rect.width * ratio, rect.height * ratio, 1));
    const width = Math.max(1, Math.round(rect.width * k));
    const height = Math.max(1, Math.round(rect.height * k));
    if (this.canvas.width !== width || this.canvas.height !== height) {
      const css = getComputedStyle(this.canvas);
      const size = [css.width, css.height];
      this.canvas.width = width;
      this.canvas.height = height;
      // A canvas with no size in CSS is as large on the page as its pixels: on a dense screen each
      // resize would ask for the next, larger. It keeps the size it had.
      if (Math.abs(this.canvas.getBoundingClientRect().width - rect.width) > 1 + rect.width / 100) {
        [this.canvas.style.width, this.canvas.style.height] = size;
        console.warn('Zuri: the canvas has no size in CSS; it is kept as large as it was');
      }
    }
    this.stale = true;
  }

  /**
   * Advance by `seconds` and draw if anything changed. The player calls this on every
   * animation frame while playing; call it yourself to drive time from your own clock
   * (a game loop, a video export, a test).
   */
  tick(seconds = 0): void {
    const { instance, canvas, options } = this;
    this.pollGamepads();
    // advance() returning false means the picture is unchanged: skip the render and upload.
    if (!instance.advance(seconds) && !this.stale) return;
    this.stale = false;
    const view = { fit: options.fit, align: options.align };
    const { width, height } = canvas;
    if (this.gpu) {
      // (What the GPU cannot draw as the runtime would, the CPU draws: an image the size of the canvas.)
      // (A shader paint is drawn in the compositor's context, for this frame's requests, before the
      // frame: no pixels read back.)
      let stream = instance.record(width, height, view);
      // (Asked once more when none is: the textures of paints gone from sight let go.)
      if (this.shaders || instance.shaderRequests().length) {
        this.shaders ??= new ShaderHost(this.file, this.gpu.gl!);
        if (this.shaders.update(instance)) stream = instance.record(width, height, view);
      }
      // (Its 3D Models, as the last record has them, into textures of their own: the same map.)
      this.models?.update(instance);
      const textures = new Map([...(this.shaders?.textures ?? []), ...(this.models?.textures ?? [])]);
      const drawn = this.gpu.draw(stream, this.behind, textures) || this.gpu.draw(wholeFrame(instance.render(width, height, { ...view, background: options.background, premultiplied: true }), width, height));
      if (!drawn && !this.unshown) {
        this.unshown = true;
        console.warn('Zuri: a frame could not be drawn with WebGL2 (its context lost, or the canvas past what the GPU holds)');
      }
    } else {
      const paint = () => {
        const pixels = instance.render(width, height, { ...view, background: options.background });
        this.ctx?.putImageData(new ImageData(pixels as Uint8ClampedArray<ArrayBuffer>, width, height), 0, 0);
      };
      paint();
      if (instance.shaderRequests().length) {
        if (this.shaders?.lost) this.shaders = undefined;
        this.shaders ??= new ShaderHost(this.file);
        this.shaders.update(instance);
        // (What a shader draws is in the next frame: with no loop to draw one, in this one.)
        if (!this.running) paint();
      }
    }
    // (The hidden text box follows the caret as it is drawn.)
    this.atCaret?.();
    // Always drain, so events do not pile up in the runtime when nobody listens.
    for (const event of instance.reports()) {
      if (event.sound !== null) {
        if (event.stops) this.loops.delete(event.sound);
        else if (event.loop) this.loops.set(event.sound, { volume: event.volume, pitch: event.pitch });
        if (event.stops) this.sounds.stop(event.sound);
        else if (!this.muted) this.sounds.play(event.sound, event.volume, event.pitch, event.loop);
      }
      if (options.openUrls && event.url && /^https?:\/\//i.test(event.url)) window.open(event.url, `_${event.target}`, 'noopener');
      options.onEvent?.(event.name, event);
    }
  }

  /** The page's gamepads as last seen, by their index: which device, its mapping, its buttons' values and axes'. */
  private pads = new Map<number, { id: string; mapping: string; buttons: number[]; axes: number[] }>();

  /**
   * The page's gamepads to the scene (every playing player hears them): one that came, what
   * changed on each since the last frame, one that went. One the browser shows first with a
   * button down (it shows none till one is pressed) comes at rest and then has that press.
   */
  private pollGamepads(): void {
    let pads: (Gamepad | null)[];
    try {
      pads = navigator.getGamepads?.() ?? [];
    } catch {
      return; // (Not this document's to read: a frame the `gamepad` policy leaves out.)
    }
    const seen = new Set<number>();
    for (const pad of pads) {
      if (!pad?.connected) continue;
      seen.add(pad.index);
      const now = { id: pad.id, mapping: pad.mapping, buttons: pad.buttons.map((b) => b.value), axes: [...pad.axes] };
      let last = this.pads.get(pad.index);
      // (Another device at that index, or the same laid out anew: it goes and comes again.)
      if (last && (last.id !== now.id || last.mapping !== now.mapping || last.buttons.length !== now.buttons.length || last.axes.length !== now.axes.length)) {
        this.instance.gamepadDisconnected(pad.index);
        last = undefined;
      }
      if (!last) {
        last = { ...now, buttons: now.buttons.map(() => 0), axes: now.axes.map(() => 0) };
        this.instance.gamepadConnected(pad.index, now.mapping === 'standard', last.buttons, last.axes);
      }
      const changes = [
        ...now.buttons.flatMap((value, index) => (value !== last.buttons[index] ? [{ axis: false, index, value }] : [])),
        ...now.axes.flatMap((value, index) => (value !== last.axes[index] ? [{ axis: true, index, value }] : [])),
      ];
      if (changes.length) this.instance.gamepadUpdate(pad.index, changes);
      this.pads.set(pad.index, now);
    }
    for (const index of this.pads.keys()) {
      if (seen.has(index)) continue;
      this.instance.gamepadDisconnected(index);
      this.pads.delete(index);
    }
  }

  get playing(): boolean {
    return this.running;
  }

  play(): void {
    if (this.running) return;
    this.running = true;
    this.last = 0;
    this.paused = false;
    if (!this.quiet) this.resound();
    const tick = (now: number) => {
      // Clamp so a background tab does not resume with one enormous step.
      const seconds = this.last ? Math.min((now - this.last) / 1000, 0.1) : 0;
      this.last = now;
      // (Asked for first: what `onEvent` does in a tick, `pause` or `destroy`, takes it back.)
      this.frame = requestAnimationFrame(tick);
      if (this.visible) this.tick(seconds);
    };
    this.frame = requestAnimationFrame(tick);
  }

  /** Stop the frame loop (a sound that plays over and over stops too, and plays again on `play`; one that plays once ends by itself). */
  pause(): void {
    this.running = false;
    cancelAnimationFrame(this.frame);
    this.paused = true;
    this.hush();
  }

  /** Stop, detach every listener and release the wasm memory. */
  destroy(): void {
    this.pause();
    this.abort.abort();
    for (const o of this.observers) o.disconnect();
    this.shaders?.dispose();
    this.models?.dispose();
    this.gpu?.dispose();
    this.instance.free();
    this.file.free();
  }
}

