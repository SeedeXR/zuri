// Draws a recorded frame (`Instance.record`) with WebGL2: the coverage is the runtime's, the
// paint is shaded on the GPU and laid over what is there, by the GPU's blending where it is
// over, else by the shader from a copy of the rows under it.
// ponytail: where a gradient and an image are along a fill (a nine-sliced one too), and the blend
// modes, are worked out here as `Raster::compose`, `stretch`, `blend_px` and `blend_hsl`
// (crates/zuri-core/src/raster.rs) work them out on the CPU, by the plan (the GPU shades): a change to one is a change to both
// (`browser.mjs` checks every blend mode against the CPU); put the paint's place in the stream,
// as its colors are, and the blend in a shader the runtime gives, if a third host would copy them.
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
uniform highp usampler2D ramp; // a gradient's 256 colors a row, 8.8 fixed point
uniform sampler2D image;
uniform vec2 size;
uniform int kind;        // 0 solid, 1 linear, 2 radial, 3 image
uniform vec4 color;
uniform float opacity;
uniform int row;
uniform vec3 inv0, inv1; // device pixels to the paint's: (a, c, tx), (b, d, ty)
uniform vec2 p0, p1, imageSize;
uniform float radius;
uniform vec3 sliceX, sliceY; // an image nine-sliced: its ends (start, end) and its box's size along x and y (none: 0)
uniform int blend;       // 0 over, else the schema's blendMode, by what is there:
uniform sampler2D under; // a copy of the rows it is over
flat in uvec4 v_run;
out vec4 o;

// The runtime's blend modes (blend_px, blend_hsl in raster.rs), on premultiplied colors.
float lum(vec3 c) { return dot(c, vec3(0.3, 0.59, 0.11)); }
float lowest(vec3 c) { return min(min(c.r, c.g), c.b); }
float highest(vec3 c) { return max(max(c.r, c.g), c.b); }
vec3 setLum(vec3 c, float l) {
  c += l - lum(c);
  float lo = lowest(c), hi = highest(c);
  if (lo < 0.0) c = l + (c - l) * l / (l - lo);
  if (hi > 1.0) c = l + (c - l) * (1.0 - l) / (hi - l);
  return c;
}
vec3 setSat(vec3 c, float s) {
  float lo = lowest(c), hi = highest(c);
  return hi > lo ? (c - lo) * s / (hi - lo) : vec3(0.0);
}
float hardLight(float cb, float cs) { return cs <= 0.5 ? cb * 2.0 * cs : cb + (2.0 * cs - 1.0) - cb * (2.0 * cs - 1.0); }
float mixed(float cb, float cs) {
  if (blend == 1) return cb * cs;
  if (blend == 2) return cb + cs - cb * cs;
  if (blend == 3) return hardLight(cs, cb);
  if (blend == 4) return min(cb, cs);
  if (blend == 5) return max(cb, cs);
  if (blend == 6) return cb == 0.0 ? 0.0 : cs >= 1.0 ? 1.0 : min(cb / (1.0 - cs), 1.0);
  if (blend == 7) return cb >= 1.0 ? 1.0 : cs <= 0.0 ? 0.0 : 1.0 - min((1.0 - cb) / cs, 1.0);
  if (blend == 8) return hardLight(cb, cs);
  if (blend == 9) {
    if (cs <= 0.5) return cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb);
    float g = cb <= 0.25 ? ((16.0 * cb - 12.0) * cb + 4.0) * cb : sqrt(cb);
    return cb + (2.0 * cs - 1.0) * (g - cb);
  }
  if (blend == 10) return abs(cb - cs);
  if (blend == 11) return cb + cs - 2.0 * cb * cs;
  return cs;
}
// Nine-slice along one axis (stretch in raster.rs): where v in a box s.z long falls in an image
// img long whose ends, s.x and s.y, keep their size (squeezed where the box is short). Where a
// part ends on a pixel's very centre, float rounding (the CPU steps along a row, this does not)
// may give that column the image's pixel beside: a seam a column over.
float stretch(float v, vec3 s, float img) {
  float fit = min(img / max(s.x + s.y, 1e-6), 1.0);
  float a = s.x * fit, b = s.y * fit, size = s.z;
  float k = min(size / max(a + b, 1e-6), 1.0);
  float da = a * k, db = b * k;
  if (v < da) return min(v / k, a - 0.5);
  if (v > size - db) return max(img - (size - v) / k, img - b + 0.5);
  return min(max(a + (v - da) * (img - a - b) / max(size - da - db, 1e-6), a + 0.5), img - b - 0.5);
}
vec4 blended(vec4 s, vec4 d) {
  vec3 cs = s.a > 0.0 ? min(s.rgb / s.a, 1.0) : vec3(0.0);
  vec3 cb = d.a > 0.0 ? min(d.rgb / d.a, 1.0) : vec3(0.0);
  vec3 b = vec3(mixed(cb.r, cs.r), mixed(cb.g, cs.g), mixed(cb.b, cs.b));
  if (blend == 12) b = setLum(setSat(cs, highest(cb) - lowest(cb)), lum(cb));
  else if (blend == 13) b = setLum(setSat(cb, highest(cs) - lowest(cs)), lum(cb));
  else if (blend == 14) b = setLum(cs, lum(cb));
  else if (blend == 15) b = setLum(cb, lum(cs));
  return vec4(clamp((1.0 - d.a) * s.rgb + (1.0 - s.a) * d.rgb + s.a * d.a * b, 0.0, 1.0), clamp(s.a + d.a - s.a * d.a, 0.0, 1.0));
}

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
    if (sliceX.z > 0.0) q = vec2(stretch(q.x, sliceX, imageSize.x), stretch(q.y, sliceY, imageSize.y));
    c = texture(image, q / imageSize) * opacity;
  } else if (kind != 0) {
    vec2 g = p1 - p0;
    float t = kind == 2 ? length(q - p0) / max(radius, 1e-6) : dot(q - p0, g) / max(dot(g, g), 1e-12);
    // (Dithered as the runtime's: its 8 fractional bits rounded by where the pixel is.)
    uvec4 r = texelFetch(ramp, ivec2(int(clamp(t, 0.0, 1.0) * 255.0 + 0.5), row), 0);
    c = vec4((r + (uint(int(at.x) * 143 + int(at.y) * 79) & 255u)) >> 8u) / 255.0;
  }
  o = c * cover;
  if (blend != 0) {
    // (Blended from bytes, as the runtime blends: its color covered in whole numbers with
    // div255's rounding (exact in floats: whole numbers under 2^24, halved by powers of two),
    // then straightened; color burn, which divides by it, shows a byte's difference.)
    vec4 x = floor(c * 255.0 + 0.5) * floor(cover * 255.0 + 0.5) + 128.0;
    o = blended(floor((x + floor(x / 256.0)) / 256.0) / 255.0, texelFetch(under, ivec2(gl_FragCoord.xy), 0));
  }
}`;

const UNIFORMS = ['alpha', 'ramp', 'image', 'size', 'kind', 'color', 'opacity', 'row', 'inv0', 'inv1', 'p0', 'p1', 'imageSize', 'radius', 'blend', 'under', 'sliceX', 'sliceY'] as const;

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
  private u = {} as Record<(typeof UNIFORMS)[number], WebGLUniformLocation | null>;
  private runs: WebGLBuffer | null = null;
  private textures: WebGLTexture[] = [];
  /**
   * What a frame is drawn into (`textures[4]`), then put on the canvas, and of what size; a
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
    // (Once it could, not tried again: a WebGL context made is one more of the few a page may hold.)
    return (StreamCompositor.tried ||= StreamCompositor.probe());
  }

  private static tried = false;

  private static probe(): boolean {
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
    gl.deleteBuffer(this.runs);
    gl.deleteFramebuffer(this.target);
    this.textures.forEach((t) => gl.deleteTexture(t));
    this.program = null;
  }

  private setup(): void {
    const gl = this.gl;
    this.program = null;
    // (A context lost already makes nothing: it is made when it is given back.)
    if (!gl || gl.isContextLost()) return;
    const compile = (type: number, source: string) => {
      const shader = gl.createShader(type);
      if (!shader) return null;
      gl.shaderSource(shader, source);
      gl.compileShader(shader);
      if (!gl.getShaderParameter(shader, gl.COMPILE_STATUS)) console.warn('Zuri: the compositor did not compile:', gl.getShaderInfoLog(shader));
      return shader;
    };
    const [program, vertex, fragment] = [gl.createProgram(), compile(gl.VERTEX_SHADER, VERTEX), compile(gl.FRAGMENT_SHADER, FRAGMENT)];
    if (!program || !vertex || !fragment) return;
    gl.attachShader(program, vertex);
    gl.attachShader(program, fragment);
    gl.linkProgram(program);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) return;
    this.program = program;
    for (const name of UNIFORMS) this.u[name] = gl.getUniformLocation(program, name);
    this.runs = gl.createBuffer();
    // (Coverage, ramps, an image, what is under a blended fill, and the frame.)
    this.textures = [0, 1, 2, 3, 4].map(() => gl.createTexture()!);
    this.target = gl.createFramebuffer();
    this.targetSize = [0, 0];
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
  }

  /** Put `pixels` (RGBA8, one byte each, or RGBA16UI where 16 bits; none: room for them) in texture `unit`, `width` across. */
  private texture(unit: number, width: number, height: number, pixels: Uint8Array | Uint16Array | null, single: boolean, smooth: boolean): void {
    const gl = this.gl!;
    gl.activeTexture(gl.TEXTURE0 + unit);
    gl.bindTexture(gl.TEXTURE_2D, this.textures[unit]);
    // (16 bits a channel are whole numbers, as the ramps are: read by texelFetch, unfiltered.)
    if (pixels instanceof Uint16Array) gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA16UI, width, height, 0, gl.RGBA_INTEGER, gl.UNSIGNED_SHORT, pixels);
    else gl.texImage2D(gl.TEXTURE_2D, 0, single ? gl.R8 : gl.RGBA8, width, height, 0, single ? gl.RED : gl.RGBA, gl.UNSIGNED_BYTE, pixels);
    const filter = smooth ? gl.LINEAR : gl.NEAREST;
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, filter);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, filter);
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
    if (rows > most || ramps > most || stream.images.some((i) => i.width > most || i.height > most)) return false;
    const { width, height } = stream;
    if (this.canvas.width !== width) this.canvas.width = width;
    if (this.canvas.height !== height) this.canvas.height = height;
    if (gl.drawingBufferWidth !== width || gl.drawingBufferHeight !== height) return false;
    // (The frame, and a copy of what is under a blended fill, in textures of the canvas's size,
    // put on a canvas that is not multisampled: a blit into one is refused.)
    if (width > most || height > most || (gl.getParameter(gl.SAMPLES) as number) > 0) return false;
    gl.bindFramebuffer(gl.FRAMEBUFFER, this.target);
    if (this.targetSize[0] !== width || this.targetSize[1] !== height) {
      this.texture(3, width, height, null, false, false);
      this.texture(4, width, height, null, false, false);
      gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, this.textures[4], 0);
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
    // (The coverage bytes 2048 a row; the ramps a gradient's a row.)
    const alpha = new Uint8Array(rows * 2048);
    alpha.set(stream.alpha);
    this.texture(0, 2048, rows, alpha, true, false);
    this.texture(1, 256, ramps, stream.ramps.length ? stream.ramps : new Uint16Array(1024), false, false);
    const u = this.u;
    gl.uniform1i(u.alpha, 0);
    gl.uniform1i(u.ramp, 1);
    gl.uniform1i(u.image, 2);
    gl.uniform1i(u.under, 3);
    gl.uniform2f(u.size, width, height);
    gl.bindBuffer(gl.ARRAY_BUFFER, this.runs);
    gl.bufferData(gl.ARRAY_BUFFER, stream.runs, gl.STREAM_DRAW);
    gl.enableVertexAttribArray(0);
    gl.vertexAttribDivisor(0, 1);
    for (const fill of stream.fills) {
      const paint = fill.paint;
      if (fill.end <= fill.first) continue;
      // (An image of no pixels, as on the CPU, paints nothing; a shader paint's is its texture.)
      if (paint.kind === 'image') {
        const image = stream.images[paint.image];
        if (!image || image.width * image.height === 0) continue;
        if (image.shader === undefined && image.pixels.length < image.width * image.height * 4) continue;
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
          const shaded = image.shader === undefined ? undefined : shaders!.get(image.shader)!.texture;
          if (!shaded) this.texture(2, image.width, image.height, image.pixels, false, true);
          else {
            gl.activeTexture(gl.TEXTURE2);
            gl.bindTexture(gl.TEXTURE_2D, shaded);
          }
          gl.uniform2f(u.imageSize, image.width, image.height);
          const slice = paint.slice ?? [0, 0, 0, 0, 0, 0];
          gl.uniform3f(u.sliceX, slice[0], slice[1], slice[2]);
          gl.uniform3f(u.sliceY, slice[3], slice[4], slice[5]);
        } else {
          gl.uniform1i(u.row, paint.ramp);
          gl.uniform2f(u.p0, ...paint.p0);
          gl.uniform2f(u.p1, ...paint.p1);
          gl.uniform1f(u.radius, paint.radius);
        }
      }
      // A blend mode reads what is there: the rows it is over, copied (the GPU's own blending is over alone).
      gl.uniform1i(u.blend, fill.blend);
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
      gl.vertexAttribIPointer(0, 4, gl.UNSIGNED_INT, 16, fill.first * 16);
      gl.drawArraysInstanced(gl.TRIANGLES, 0, 6, fill.end - fill.first);
    }
    // The frame onto the canvas.
    gl.bindFramebuffer(gl.READ_FRAMEBUFFER, this.target);
    gl.bindFramebuffer(gl.DRAW_FRAMEBUFFER, null);
    gl.blitFramebuffer(0, 0, width, height, 0, 0, width, height, gl.COLOR_BUFFER_BIT, gl.NEAREST);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
    // (A shader paint drawn in this context, ShaderHost's, has no vertices to read.)
    gl.disableVertexAttribArray(0);
    return true;
  }
}
