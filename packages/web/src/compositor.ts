// Draws a recorded frame (`Instance.record`) with WebGL2: the coverage is the runtime's, the
// paint is shaded on the GPU and laid over what is there, by the GPU's blending where it is
// over, else by the shader from a copy of the rows under it. The shader is the runtime's
// (crates/zuri-import/src/compositor.wgsl, every host's), as naga translates it.
import type { FrameStream } from './index.js';
// (Its textures, each on a texture unit of its own in their order: coverage, ramps, an image,
// what is under a blended fill, the runs; and its `Paint` block, a stage's each.)
import { BLOCKS, FRAGMENT, SAMPLERS, VERTEX } from './compositor-shaders.js';

/** A program of `vertex` and `fragment` (GLSL ES 3.00), linked, or null: a stage's errors said, as `what`'s. */
export function link(gl: WebGL2RenderingContext, vertex: string, fragment: string, what: string): WebGLProgram | null {
  const compile = (type: number, source: string) => {
    const shader = gl.createShader(type);
    if (!shader) return null;
    gl.shaderSource(shader, source);
    gl.compileShader(shader);
    if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) console.warn(`Zuri: ${what} did not compile:`, gl.getShaderInfoLog(shader));
    return shader;
  };
  const [program, v, f] = [gl.createProgram(), compile(gl.VERTEX_SHADER, vertex), compile(gl.FRAGMENT_SHADER, fragment)];
  if (!program || !v || !f) return null;
  gl.attachShader(program, v);
  gl.attachShader(program, f);
  gl.linkProgram(program);
  return gl.getProgramParameter(program, gl.LINK_STATUS) ? program : null;
}

/**
 * Draws frames recorded as streams (`Instance.record`) on a canvas with WebGL2: a fill's
 * coverage is the runtime's, its paint (a color, a gradient's colors, an image) shaded on the
 * GPU and laid over what is there (by a blend mode, as the runtime's). A frame it cannot draw
 * as the runtime would (more than the GPU holds, its context lost) it
 * leaves for the CPU: `draw` says so.
 */
export class StreamCompositor {
  readonly gl: WebGL2RenderingContext | null;
  private program: WebGLProgram | null = null;
  /** What a fill is painted with (the shader's nine vec4s, in `Paint`'s order, its whole numbers as float values): its bytes, and where they go. */
  private paint = new ArrayBuffer(144);
  private params: WebGLBuffer | null = null;
  private textures: WebGLTexture[] = [];
  /**
   * What a frame is drawn into (`textures[5]`), then put on the canvas, and of what size; a
   * blended fill reads a copy of its rows (`textures[3]`).
   * ponytail: drawn into a texture, not the canvas: a build that copied the rows from the
   * canvas's own framebuffer hung headless Chrome (SwiftShader) in 4 of about 8 runs, this one
   * in none of 10 (2026-12-09); draw to the canvas, blending from it, if that is seen to hold
   * on the browsers it is for.
   */
  private target: WebGLFramebuffer | null = null;
  private targetSize = [0, 0];
  private abort = new AbortController();

  constructor(readonly canvas: HTMLCanvasElement | OffscreenCanvas) {
    this.gl = canvas.getContext('webgl2', { antialias: false }) as WebGL2RenderingContext | null;
    // (A context lost is asked back, as a browser gives it only so; given back, it has none of
    // what was made in it: made again.)
    const signal = this.abort.signal;
    canvas.addEventListener('webglcontextlost', (e) => e.preventDefault(), { signal });
    canvas.addEventListener('webglcontextrestored', () => this.setup(), { signal });
    this.setup();
  }

  /** Whether it can draw at all: a WebGL2 context, and its shaders made. */
  get ready(): boolean {
    return !!this.program;
  }

  /**
   * Whether a compositor can draw on this browser and GPU: tried on a canvas of its own and let
   * go, so that a canvas a player would draw on keeps its 2D drawing where it cannot.
   */
  static supported(): boolean {
    const canvas = typeof OffscreenCanvas === 'undefined' ? document.createElement('canvas') : new OffscreenCanvas(1, 1);
    const tried = new StreamCompositor(canvas);
    const ready = tried.ready;
    tried.dispose();
    (tried.gl?.getExtension('WEBGL_lose_context') as { loseContext(): void } | null)?.loseContext();
    return ready;
  }

  /** The most pixels a side it draws: its GPU's textures and viewport (16384, the runtime's, where it cannot tell). */
  get largest(): number {
    const gl = this.gl;
    if (!gl || gl.isContextLost()) return 16384;
    return Math.min(16384, gl.getParameter(gl.MAX_TEXTURE_SIZE) as number, ...(gl.getParameter(gl.MAX_VIEWPORT_DIMS) as Int32Array));
  }

  /** Let go of what it made on the GPU, and of its canvas's events. */
  dispose(): void {
    this.abort.abort();
    const gl = this.gl;
    if (!gl || gl.isContextLost()) return;
    gl.deleteProgram(this.program);
    gl.deleteBuffer(this.params);
    gl.deleteFramebuffer(this.target);
    this.textures.forEach((t) => gl.deleteTexture(t));
    this.program = null;
  }

  private setup(): void {
    const gl = this.gl;
    this.program = null;
    // (A context lost already makes nothing: it is made when it is given back.)
    if (!gl || gl.isContextLost()) return;
    const program = link(gl, VERTEX, FRAGMENT, 'the compositor');
    if (!program) return;
    this.program = program;
    gl.useProgram(program);
    SAMPLERS.forEach((name, unit) => gl.uniform1i(gl.getUniformLocation(program, name), unit));
    // (One block of a stage's own name each, both of the same bytes.)
    for (const block of BLOCKS) gl.uniformBlockBinding(program, gl.getUniformBlockIndex(program, block), 0);
    this.params = gl.createBuffer();
    // (Coverage, ramps, an image, what is under a blended fill, the runs, and the frame.)
    this.textures = [0, 1, 2, 3, 4, 5].map(() => gl.createTexture()!);
    this.target = gl.createFramebuffer();
    this.targetSize = [0, 0];
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
  }

  /** Put `pixels` (RGBA8, or one byte each; none: room for them) in texture `unit`, `width` across. */
  private texture(unit: number, width: number, height: number, pixels: Uint8Array | null, single: boolean): void {
    const gl = this.gl!;
    gl.activeTexture(gl.TEXTURE0 + unit);
    gl.bindTexture(gl.TEXTURE_2D, this.textures[unit]);
    gl.texImage2D(gl.TEXTURE_2D, 0, single ? gl.R8 : gl.RGBA8, width, height, 0, single ? gl.RED : gl.RGBA, gl.UNSIGNED_BYTE, pixels);
    // (Each read a pixel at a time, the shader sampling as the CPU does.)
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
  }

  /**
   * Draw `stream` on the canvas (sized to it), over `background` (premultiplied RGBA, 0 to 1);
   * false, and nothing drawn, where it cannot draw it as the runtime would. `shaders`: the
   * textures of the shader paints drawn in its context (`ShaderHost.textures`), by paint.
   */
  draw(stream: FrameStream, background: [number, number, number, number] = [0, 0, 0, 0], shaders?: ReadonlyMap<number, { texture: WebGLTexture }>): boolean {
    const gl = this.gl;
    if (!gl || !this.program || gl.isContextLost()) return false;
    // (A shader paint drawn on the GPU without its texture here: the CPU's frame paints its color.)
    if (stream.images.some((image) => image.shader !== undefined && !shaders?.has(image.shader))) return false;
    // (No more than the GPU holds: a texture's side, and the canvas it gives.)
    const most = this.largest;
    const rows = Math.max(1, Math.ceil(stream.alpha.length / 2048));
    const ramps = Math.max(1, stream.ramps.length / 1024);
    const lines = Math.max(1, Math.ceil(stream.runs.length / 4 / 512));
    if (rows > most || ramps > most || lines > most || stream.images.some((i) => i.width > most || i.height > most)) return false;
    const { width, height } = stream;
    if (this.canvas.width !== width) this.canvas.width = width;
    if (this.canvas.height !== height) this.canvas.height = height;
    if (gl.drawingBufferWidth !== width || gl.drawingBufferHeight !== height) return false;
    // (The frame, and a copy of what is under a blended fill, in textures of the canvas's size,
    // put on a canvas that is not multisampled: a blit into one is refused.)
    if (width > most || height > most || (gl.getParameter(gl.SAMPLES) as number) > 0) return false;
    gl.bindFramebuffer(gl.FRAMEBUFFER, this.target);
    if (this.targetSize[0] !== width || this.targetSize[1] !== height) {
      this.texture(3, width, height, null, false);
      this.texture(5, width, height, null, false);
      gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, this.textures[5], 0);
      if (gl.checkFramebufferStatus(gl.FRAMEBUFFER) !== gl.FRAMEBUFFER_COMPLETE) {
        gl.bindFramebuffer(gl.FRAMEBUFFER, null);
        return false;
      }
      this.targetSize = [width, height];
    }
    gl.viewport(0, 0, width, height);
    gl.clearColor(...background);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.useProgram(this.program);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
    // (The coverage bytes 2048 a row; the ramps a gradient's a row, its 16-bit words as bytes;
    // the runs 512 a row, their words as bytes: the shader puts the bytes together.)
    const alpha = new Uint8Array(rows * 2048);
    alpha.set(stream.alpha);
    this.texture(0, 2048, rows, alpha, true);
    const ramp = stream.ramps.length ? new Uint8Array(stream.ramps.buffer, stream.ramps.byteOffset, stream.ramps.byteLength) : new Uint8Array(2048);
    this.texture(1, 512, ramps, ramp, false);
    const runs = new Uint32Array(lines * 512 * 4);
    runs.set(stream.runs);
    this.texture(4, 2048, lines, new Uint8Array(runs.buffer), false);
    // (Its place: the shader's Paint. The frame's size, its rows from the bottom as GL's, its
    // top at clip space's.)
    const f = new Float32Array(this.paint);
    f.set([width, height, 0]);
    f[35] = 1;
    gl.bindBufferBase(gl.UNIFORM_BUFFER, 0, this.params);
    for (const fill of stream.fills) {
      const paint = fill.paint;
      if (fill.end <= fill.first) continue;
      // (An image of no pixels, as on the CPU, paints nothing; a shader paint's is its texture.)
      if (paint.kind === 'image') {
        const image = stream.images[paint.image];
        if (!image || image.width * image.height === 0) continue;
        if (image.shader === undefined && image.pixels.length < image.width * image.height * 4) continue;
      }
      f[3] = { solid: 0, linear: 1, radial: 2, image: 3 }[paint.kind];
      f[23] = Math.min(Math.max(fill.opacity, 0), 1);
      f[33] = fill.blend;
      f[34] = fill.first;
      if (paint.kind === 'solid') {
        const p = paint.painted;
        f.set([(p & 255) / 255, ((p >>> 8) & 255) / 255, ((p >>> 16) & 255) / 255, (p >>> 24) / 255], 4);
      } else {
        const [a, b, c, d, tx, ty] = paint.inv;
        f.set([a, c, tx, 0, b, d, ty, 0], 8);
        if (paint.kind === 'image') {
          const image = stream.images[paint.image];
          const shaded = image.shader === undefined ? undefined : shaders!.get(image.shader)!.texture;
          if (!shaded) this.texture(2, image.width, image.height, image.pixels, false);
          else {
            gl.activeTexture(gl.TEXTURE2);
            gl.bindTexture(gl.TEXTURE_2D, shaded);
          }
          f.set([image.width, image.height], 20);
          const slice = paint.slice ?? [0, 0, 0, 0, 0, 0];
          f.set([slice[0], slice[1], slice[2], 0, slice[3], slice[4], slice[5], 0], 24);
        } else {
          f[32] = paint.ramp;
          f.set([...paint.p0, ...paint.p1], 16);
          f[22] = paint.radius;
        }
      }
      gl.bufferData(gl.UNIFORM_BUFFER, this.paint, gl.STREAM_DRAW);
      // A blend mode reads what is there: the rows it is over, copied (the GPU's own blending is over alone).
      if (fill.blend !== 0) {
        // (A fill's runs go down its rows in order: the band is from its first to its last.)
        const [top, bottom] = [stream.runs[fill.first * 4], stream.runs[(fill.end - 1) * 4] + 1];
        gl.activeTexture(gl.TEXTURE3);
        gl.bindTexture(gl.TEXTURE_2D, this.textures[3]);
        gl.copyTexSubImage2D(gl.TEXTURE_2D, 0, 0, height - bottom, 0, height - bottom, width, bottom - top);
        gl.disable(gl.BLEND);
      } else {
        gl.enable(gl.BLEND);
      }
      gl.drawArraysInstanced(gl.TRIANGLES, 0, 6, fill.end - fill.first);
    }
    // The frame onto the canvas.
    gl.bindFramebuffer(gl.READ_FRAMEBUFFER, this.target);
    gl.bindFramebuffer(gl.DRAW_FRAMEBUFFER, null);
    gl.blitFramebuffer(0, 0, width, height, 0, 0, width, height, gl.COLOR_BUFFER_BIT, gl.NEAREST);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    return true;
  }
}
