// Draws the 3D Models of a frame recorded with them on the GPU (`Instance.setModelsDrawn`) with
// WebGL2, each into a texture of its own, for the compositor (whose frame has each as an image
// keyed as its request). The runtime places and lights their corners; this draws the triangles
// with a depth buffer (crates/zuri-import/src/model.wgsl, every host's, as naga translates it).
import { link } from './compositor.js';
import type { Instance, ZuriFile } from './index.js';
// (Its textures on units in their order: the model's picture, its corners; its block, a stage's each.)
import { BLOCKS, FRAGMENT, SAMPLERS, VERTEX } from './model-shaders.js';

/** The uniform buffer's binding point: apart from the compositor's (0). */
const BINDING = 1;

/**
 * Draws a frame's 3D Models on the GPU, in the compositor's context: `textures` holds each, by its
 * key (premultiplied, its rows from the top, twice its box), for `StreamCompositor.draw`'s `shaders`.
 */
export class ModelHost {
  /** Each model's texture, with its depth buffer, by key. */
  readonly textures = new Map<number, { texture: WebGLTexture; depth: WebGLRenderbuffer; width: number; height: number }>();
  private program: WebGLProgram | null = null;
  private target: WebGLFramebuffer | null = null;
  private corners: WebGLTexture | null = null;
  private values: WebGLBuffer | null = null;
  /** Each image asset a model is painted with, uploaded once; and a white one for none. */
  private pictures = new Map<number, WebGLTexture>();
  private blank: WebGLTexture | null = null;

  constructor(
    private file: ZuriFile,
    private gl: WebGL2RenderingContext,
  ) {
    const program = link(gl, VERTEX, FRAGMENT, 'the model shader');
    if (!program) return;
    this.program = program;
    gl.useProgram(program);
    SAMPLERS.forEach((name, unit) => gl.uniform1i(gl.getUniformLocation(program, name), unit));
    for (const block of BLOCKS) gl.uniformBlockBinding(program, gl.getUniformBlockIndex(program, block), BINDING);
    this.values = gl.createBuffer();
    this.target = gl.createFramebuffer();
    this.corners = this.texture();
    this.blank = this.texture();
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array([255, 255, 255, 255]));
  }

  /** A texture read a pixel at a time, bound to the unit that is active. */
  private texture(): WebGLTexture {
    const gl = this.gl;
    const texture = gl.createTexture()!;
    gl.bindTexture(gl.TEXTURE_2D, texture);
    for (const [key, value] of [[gl.TEXTURE_MIN_FILTER, gl.NEAREST], [gl.TEXTURE_MAG_FILTER, gl.NEAREST], [gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE], [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE]]) gl.texParameteri(gl.TEXTURE_2D, key, value);
    return texture;
  }

  /** Draw each Model the instance's last record asks for into its texture (one not asked for lets its go). */
  update(instance: Instance): void {
    const gl = this.gl;
    if (!this.program || gl.isContextLost()) return;
    const requests = instance.modelRequests();
    for (const [key, { texture, depth }] of this.textures) {
      if (requests.some((r) => r.key === key)) continue;
      gl.deleteTexture(texture);
      gl.deleteRenderbuffer(depth);
      this.textures.delete(key);
    }
    gl.useProgram(this.program);
    gl.bindFramebuffer(gl.FRAMEBUFFER, this.target);
    gl.enable(gl.DEPTH_TEST);
    gl.depthFunc(gl.LESS);
    gl.disable(gl.BLEND);
    for (const r of requests) {
      let made = this.textures.get(r.key);
      if (made?.width !== r.width || made.height !== r.height) {
        if (made) gl.deleteTexture(made.texture);
        gl.activeTexture(gl.TEXTURE0);
        const texture = this.texture();
        gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, r.width, r.height, 0, gl.RGBA, gl.UNSIGNED_BYTE, null);
        const depth = made?.depth ?? gl.createRenderbuffer()!;
        gl.bindRenderbuffer(gl.RENDERBUFFER, depth);
        gl.renderbufferStorage(gl.RENDERBUFFER, gl.DEPTH_COMPONENT24, r.width, r.height);
        made = { texture, depth, width: r.width, height: r.height };
        this.textures.set(r.key, made);
      }
      gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, made.texture, 0);
      gl.framebufferRenderbuffer(gl.FRAMEBUFFER, gl.DEPTH_ATTACHMENT, gl.RENDERBUFFER, made.depth);
      gl.viewport(0, 0, r.width, r.height);
      gl.clearColor(0, 0, 0, 0);
      gl.clearDepth(1);
      gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
      // (Its picture on unit 0, its corners on unit 1: 1024 texels a row, three a corner. A
      // picture that cannot be had, not decoded or past the GPU's textures: its lit colors.)
      const picture = r.texture !== null ? this.picture(r.texture) : null;
      gl.activeTexture(gl.TEXTURE0);
      gl.bindTexture(gl.TEXTURE_2D, picture ?? this.blank);
      const texels = r.corners.length / 4;
      const rows = Math.max(1, Math.ceil(texels / 1024));
      const data = new Float32Array(1024 * rows * 4);
      data.set(r.corners);
      gl.activeTexture(gl.TEXTURE1);
      gl.bindTexture(gl.TEXTURE_2D, this.corners);
      gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA32F, 1024, rows, 0, gl.RGBA, gl.FLOAT, data);
      // (Its size; painted with its picture or not; clip y's sign: -1, as the texture's first row
      // is to be its top.)
      gl.bindBuffer(gl.UNIFORM_BUFFER, this.values);
      gl.bufferData(gl.UNIFORM_BUFFER, new Float32Array([r.width, r.height, picture ? 1 : 0, -1]), gl.DYNAMIC_DRAW);
      gl.bindBufferBase(gl.UNIFORM_BUFFER, BINDING, this.values);
      gl.drawArrays(gl.TRIANGLES, 0, r.corners.length / 12);
    }
    gl.disable(gl.DEPTH_TEST);
    gl.bindFramebuffer(gl.FRAMEBUFFER, null);
  }

  /** The decoded image `id` as a texture (uploaded once), or null where it is not decoded yet. */
  // ponytail: uploaded once a file; an image set again (`setImage`) after is not seen: upload by
  // what the file says changed if a page swaps a model's picture.
  private picture(id: number): WebGLTexture | null {
    const gl = this.gl;
    const had = this.pictures.get(id);
    if (had) return had;
    const image = this.file.imagePixels(id);
    const most = gl.getParameter(gl.MAX_TEXTURE_SIZE) as number;
    if (!image || image.width > most || image.height > most) return null;
    gl.activeTexture(gl.TEXTURE0);
    const texture = this.texture();
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, image.width, image.height, 0, gl.RGBA, gl.UNSIGNED_BYTE, image.pixels);
    this.pictures.set(id, texture);
    return texture;
  }

  /** Let go of what it made on the GPU. */
  dispose(): void {
    const gl = this.gl;
    if (gl.isContextLost()) return;
    this.textures.forEach(({ texture, depth }) => {
      gl.deleteTexture(texture);
      gl.deleteRenderbuffer(depth);
    });
    this.pictures.forEach((t) => gl.deleteTexture(t));
    gl.deleteTexture(this.corners);
    gl.deleteTexture(this.blank);
    gl.deleteBuffer(this.values);
    gl.deleteFramebuffer(this.target);
    gl.deleteProgram(this.program);
    this.textures.clear();
    this.pictures.clear();
  }
}
