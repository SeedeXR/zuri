// Draws a recorded frame (`Instance.record`) with WebGL2: the coverage is the runtime's, the
// paint is shaded on the GPU and laid over what is there by the GPU's blending.
// ponytail: where a gradient and an image are along a fill is worked out here as
// `Raster::compose` (crates/zuri-core/src/raster.rs) works it out on the CPU, by the plan
// (the GPU shades): a change to one is a change to both; put the paint's place in the stream,
// as its colors are, if a third host would copy it.
import type { FrameStream } from './index.js';

const VERTEX = `#version 300 es
layout(location = 0) in uvec4 run; // its row, its first pixel, the pixel after its last, its coverage
uniform vec2 size;
flat out uvec4 v_run;
void main() {
  // Two triangles over the run's pixels, one row high.
  int k = gl_VertexID;
  float x = float((k == 1 || k == 4 || k == 5) ? run.z : run.y);
  float y = float(run.x) + ((k == 2 || k == 3 || k == 5) ? 1.0 : 0.0);
  v_run = run;
  gl_Position = vec4(x / size.x * 2.0 - 1.0, 1.0 - y / size.y * 2.0, 0.0, 1.0);
}`;

const FRAGMENT = `#version 300 es
precision highp float;
precision highp int;
uniform sampler2D alpha; // the bytes of coverage, 2048 a row (what every WebGL2 holds)
uniform sampler2D ramp;  // a gradient's 256 colors a row
uniform sampler2D image;
uniform vec2 size;
uniform int kind;        // 0 solid, 1 linear, 2 radial, 3 image
uniform vec4 color;
uniform float opacity;
uniform int row;
uniform vec3 inv0, inv1; // device pixels to the paint's: (a, c, tx), (b, d, ty)
uniform vec2 p0, p1, imageSize;
uniform float radius;
flat in uvec4 v_run;
out vec4 o;
void main() {
  // The centre of the pixel, rows from the top, as the runtime has it.
  vec2 at = vec2(gl_FragCoord.x, size.y - gl_FragCoord.y);
  float cover;
  if ((v_run.w & 0x80000000u) != 0u) {
    cover = float(v_run.w & 255u) / 255.0;
  } else {
    int i = int(v_run.w) + int(at.x) - int(v_run.y);
    cover = texelFetch(alpha, ivec2(i & 2047, i >> 11), 0).r;
  }
  vec2 q = vec2(dot(inv0, vec3(at, 1.0)), dot(inv1, vec3(at, 1.0)));
  vec4 c = color;
  if (kind == 3) {
    c = texture(image, q / imageSize) * opacity;
  } else if (kind != 0) {
    vec2 g = p1 - p0;
    float t = kind == 2 ? length(q - p0) / max(radius, 1e-6) : dot(q - p0, g) / max(dot(g, g), 1e-12);
    c = texelFetch(ramp, ivec2(int(clamp(t, 0.0, 1.0) * 255.0 + 0.5), row), 0);
  }
  o = c * cover;
}`;

const UNIFORMS = ['alpha', 'ramp', 'image', 'size', 'kind', 'color', 'opacity', 'row', 'inv0', 'inv1', 'p0', 'p1', 'imageSize', 'radius'] as const;

/**
 * Draws frames recorded as streams (`Instance.record`) on a canvas with WebGL2: a fill's
 * coverage is the runtime's, its paint (a color, a gradient's colors, an image) shaded on the
 * GPU and laid over what is there. A frame it cannot draw as the runtime would (a blend mode
 * other than over, a nine-sliced image, more than the GPU holds, its context lost) it leaves
 * for the CPU: `draw` says so.
 */
export class StreamCompositor {
  readonly gl: WebGL2RenderingContext | null;
  private program: WebGLProgram | null = null;
  private u = {} as Record<(typeof UNIFORMS)[number], WebGLUniformLocation | null>;
  private runs: WebGLBuffer | null = null;
  private textures: WebGLTexture[] = [];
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

  /** Let go of what it made on the GPU, and of its canvas's events. */
  dispose(): void {
    this.abort.abort();
    const gl = this.gl;
    if (!gl || gl.isContextLost()) return;
    gl.deleteProgram(this.program);
    gl.deleteBuffer(this.runs);
    this.textures.forEach((t) => gl.deleteTexture(t));
    this.program = null;
  }

  /** Whether it draws `stream`'s paints as the runtime does: over, and no nine-sliced image (the rest is the GPU's limits). */
  drawable(stream: FrameStream): boolean {
    return stream.fills.every((f) => f.blend === 0 && !(f.paint.kind === 'image' && f.paint.slice));
  }

  private setup(): void {
    const gl = this.gl;
    this.program = null;
    if (!gl) return;
    const compile = (type: number, source: string) => {
      const shader = gl.createShader(type)!;
      gl.shaderSource(shader, source);
      gl.compileShader(shader);
      if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) console.warn('Zuri: the compositor did not compile:', gl.getShaderInfoLog(shader));
      return shader;
    };
    const program = gl.createProgram()!;
    gl.attachShader(program, compile(gl.VERTEX_SHADER, VERTEX));
    gl.attachShader(program, compile(gl.FRAGMENT_SHADER, FRAGMENT));
    gl.linkProgram(program);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) return;
    this.program = program;
    for (const name of UNIFORMS) this.u[name] = gl.getUniformLocation(program, name);
    this.runs = gl.createBuffer();
    this.textures = [0, 1, 2].map(() => gl.createTexture()!);
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
  }

  /** Put `pixels` (RGBA8, or one byte each) in texture `unit`, `width` across. */
  private texture(unit: number, width: number, height: number, pixels: Uint8Array, single: boolean, smooth: boolean): void {
    const gl = this.gl!;
    gl.activeTexture(gl.TEXTURE0 + unit);
    gl.bindTexture(gl.TEXTURE_2D, this.textures[unit]);
    const format = single ? gl.RED : gl.RGBA;
    gl.texImage2D(gl.TEXTURE_2D, 0, single ? gl.R8 : gl.RGBA8, width, height, 0, format, gl.UNSIGNED_BYTE, pixels);
    const filter = smooth ? gl.LINEAR : gl.NEAREST;
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, filter);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, filter);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
  }

  /**
   * Draw `stream` on the canvas (sized to it), over `background` (premultiplied RGBA, 0 to 1);
   * false, and nothing drawn, where it cannot draw it as the runtime would.
   */
  draw(stream: FrameStream, background: [number, number, number, number] = [0, 0, 0, 0]): boolean {
    const gl = this.gl;
    if (!gl || !this.program || gl.isContextLost()) return false;
    if (!this.drawable(stream)) return false;
    // (No more than the GPU holds: a texture's side, and the canvas it gives.)
    const most = gl.getParameter(gl.MAX_TEXTURE_SIZE) as number;
    const rows = Math.max(1, Math.ceil(stream.alpha.length / 2048));
    const ramps = Math.max(1, stream.ramps.length / 1024);
    if (rows > most || ramps > most || stream.images.some((i) => i.width > most || i.height > most)) return false;
    const { width, height } = stream;
    if (this.canvas.width !== width) this.canvas.width = width;
    if (this.canvas.height !== height) this.canvas.height = height;
    if (gl.drawingBufferWidth !== width || gl.drawingBufferHeight !== height) return false;
    gl.viewport(0, 0, width, height);
    gl.clearColor(...background);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.useProgram(this.program);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
    // (The coverage bytes 2048 a row; the ramps a gradient's a row.)
    const alpha = new Uint8Array(rows * 2048);
    alpha.set(stream.alpha);
    this.texture(0, 2048, rows, alpha, true, false);
    this.texture(1, 256, ramps, stream.ramps.length ? stream.ramps : new Uint8Array(1024), false, false);
    const u = this.u;
    gl.uniform1i(u.alpha, 0);
    gl.uniform1i(u.ramp, 1);
    gl.uniform1i(u.image, 2);
    gl.uniform2f(u.size, width, height);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.runs);
    gl.bufferData(gl.ARRAY_BUFFER, stream.runs, gl.STREAM_DRAW);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribDivisor(0, 1);
    for (const fill of stream.fills) {
      const paint = fill.paint;
      // (An image of no pixels, as on the CPU, paints nothing.)
      if (paint.kind === 'image') {
        const image = stream.images[paint.image];
        if (!image || image.width * image.height === 0 || image.pixels.length < image.width * image.height * 4) continue;
      }
      const kind = { solid: 0, linear: 1, radial: 2, image: 3 }[paint.kind];
      gl.uniform1i(u.kind, kind);
      gl.uniform1f(u.opacity, Math.min(Math.max(fill.opacity, 0), 1));
      if (paint.kind === 'solid') {
        const p = paint.painted;
        gl.uniform4f(u.color, (p & 255) / 255, ((p >>> 8) & 255) / 255, ((p >>> 16) & 255) / 255, (p >>> 24) / 255);
      } else {
        const [a, b, c, d, tx, ty] = paint.inv;
        gl.uniform3f(u.inv0, a, c, tx);
        gl.uniform3f(u.inv1, b, d, ty);
        if (paint.kind === 'image') {
          const image = stream.images[paint.image];
          this.texture(2, image.width, image.height, image.pixels, false, true);
          gl.uniform2f(u.imageSize, image.width, image.height);
        } else {
          gl.uniform1i(u.row, paint.ramp);
          gl.uniform2f(u.p0, ...paint.p0);
          gl.uniform2f(u.p1, ...paint.p1);
          gl.uniform1f(u.radius, paint.radius);
        }
      }
      gl.vertexAttribIPointer(0, 4, gl.UNSIGNED_INT, 16, fill.first * 16);
      gl.drawArraysInstanced(gl.TRIANGLES, 0, 6, fill.end - fill.first);
    }
    return true;
  }
}
