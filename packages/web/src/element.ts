/**
 * `<zuri-player src="scene.zur">` custom element. Import this module once to register it:
 *
 *     import '@seedexr/zuri/element';
 *
 * Attributes: `src`, `artboard`, `play`, `fit`, `align`, `background`, `open-urls` (the
 * player's `openUrls`: there or not), and `renderer` (`webgl2` or `cpu`, as it is when the
 * element first loads: its canvas keeps the kind of drawing it began with). Emits a `zuri-event`
 * CustomEvent (detail = event name) for each event the artboard reports. The underlying
 * player is available as `element.player` once the `load` event has fired.
 */
import { type Alignment, type Fit, ZuriPlayer } from './index.js';

// (On a server there are no elements: there the module only has to load.)
const Base = globalThis.HTMLElement ?? (class {} as typeof HTMLElement);

export class ZuriPlayerElement extends Base {
  static observedAttributes = ['src', 'artboard', 'play', 'fit', 'align', 'background', 'open-urls'];
  player?: ZuriPlayer;
  private canvas = document.createElement('canvas');
  /** Who draws, from the first load on: a canvas keeps the kind of drawing it began with. */
  private renderer?: 'cpu' | 'webgl2';
  /** The load under way or done, and its end. */
  private loading?: AbortController;
  private asked = false;

  constructor() {
    super();
    const root = this.attachShadow({ mode: 'open' });
    root.innerHTML = '<style>:host{display:inline-block;width:300px;height:150px}canvas{width:100%;height:100%;display:block;touch-action:none}</style>';
    root.append(this.canvas);
  }

  connectedCallback(): void {
    this.ask();
  }
  disconnectedCallback(): void {
    this.unload();
  }
  attributeChangedCallback(): void {
    this.ask();
  }

  /** Load once for all the attributes set together (each is told of by itself). */
  private ask(): void {
    if (this.asked) return;
    this.asked = true;
    queueMicrotask(() => {
      this.asked = false;
      if (this.isConnected) void this.load();
    });
  }

  private unload(): void {
    this.loading?.abort();
    this.player?.destroy();
    this.player = undefined;
  }

  private async load(): Promise<void> {
    const src = this.getAttribute('src');
    this.unload();
    if (!src) return;
    // (Aborted when an attribute changes, or the element leaves the page, while this is loading.)
    const { signal } = (this.loading = new AbortController());
    try {
      const player = await ZuriPlayer.create(this.canvas, {
        src,
        signal,
        artboard: this.getAttribute('artboard') ?? undefined,
        play: this.getAttribute('play') ?? undefined,
        fit: (this.getAttribute('fit') as Fit | null) ?? undefined,
        align: (this.getAttribute('align') as Alignment | null) ?? undefined,
        background: this.getAttribute('background') ?? undefined,
        openUrls: this.hasAttribute('open-urls'),
        renderer: (this.renderer ??= this.getAttribute('renderer') === 'webgl2' ? 'webgl2' : 'cpu'),
        // (`detail` is the name, as it was; the whole report, with where it came from, is beside it.)
        onEvent: (name, report) => this.dispatchEvent(Object.assign(new CustomEvent('zuri-event', { detail: name, bubbles: true }), { report })),
      });
      if (signal.aborted) return player.destroy();
      this.player = player;
      this.dispatchEvent(new Event('load'));
    } catch (error) {
      if (signal.aborted) return;
      this.dispatchEvent(new CustomEvent('error', { detail: error }));
    }
  }
}

if (globalThis.customElements && !customElements.get('zuri-player')) customElements.define('zuri-player', ZuriPlayerElement);

declare global {
  interface HTMLElementTagNameMap {
    'zuri-player': ZuriPlayerElement;
  }
}
