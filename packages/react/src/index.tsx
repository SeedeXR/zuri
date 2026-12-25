/**
 * React bindings for Zuri.
 *
 *     <Zuri src="/button.zur" style={{ width: 320, height: 160 }} onEvent={(name) => ...} />
 *
 * or, for access to the player (view-model properties, play / pause):
 *
 *     const { canvasRef, player } = useZuri({ src: '/button.zur' });
 *     useEffect(() => player?.instance.setColor('accent', color), [player, color]);
 *     return <canvas ref={canvasRef} style={{ width: 320, height: 160 }} />;
 *
 * Client-only: a canvas cannot render on the server. In Next.js put it in a "use client" file.
 */
import { useEffect, useMemo, useRef, useState, type AriaAttributes, type CanvasHTMLAttributes, type CSSProperties, type RefCallback } from 'react';
import { ZuriPlayer, type PlayerOptions } from '@seedexr/zuri';

/** (`signal` is the hook's own: a load that another overtakes, or an unmount, is given up.) */
type Options = Omit<PlayerOptions, 'signal'>;

export interface UseZuri {
  /** Give this to the canvas: `<canvas ref={canvasRef} />`. The canvas may appear later. */
  canvasRef: RefCallback<HTMLCanvasElement>;
  /** The player once the file has loaded; null before that, while another is loading, and after unmount. */
  player: ZuriPlayer | null;
  /** Why loading failed, if it did. */
  error: Error | null;
}

/**
 * Create a player on a canvas. The player is created once per canvas and `src` /
 * `artboard` / `play` / `fit` / `align` / `background` (a `src` URL is compared by its
 * address, bytes by identity: keep the same array between renders); changing `onEvent`
 * or `openUrls` does not recreate it, and is what holds from then on.
 */
export function useZuri(options: Options): UseZuri {
  const [canvas, canvasRef] = useState<HTMLCanvasElement | null>(null);
  const [made, setMade] = useState<{ player?: ZuriPlayer; error?: Error; of: object } | null>(null);
  const latest = useRef(options);
  latest.current = options;
  const src = options.src instanceof URL ? options.src.href : options.src;
  // A token for "this canvas and these options". What was made for an older one is
  // not handed out: for one render after a change, that player is already destroyed.
  const of = useMemo(() => ({}), [canvas, src, options.artboard, options.play, options.fit, options.align, options.background]);

  useEffect(() => {
    if (!canvas) return;
    const abort = new AbortController();
    let created: ZuriPlayer | undefined;
    ZuriPlayer.create(canvas, { ...latest.current, signal: abort.signal, onEvent: (name, event) => latest.current.onEvent?.(name, event), get openUrls() { return latest.current.openUrls; } }).then(
      (player) => {
        if (abort.signal.aborted) return player.destroy();
        created = player;
        setMade({ player, of });
      },
      (e) => {
        if (!abort.signal.aborted) setMade({ error: e instanceof Error ? e : new Error(String(e)), of });
      },
    );
    return () => {
      abort.abort();
      created?.destroy();
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- `of` changes exactly when the canvas or an option the player is made from does
  }, [of]);

  const current = made?.of === of ? made : null;
  return { canvasRef, player: current?.player ?? null, error: current?.error ?? null };
}

/** What of the canvas's own a `<Zuri>` takes: its place in the Tab order (0 for a scene that listens for keys), its name for a screen reader (`aria-label`). */
type OfTheCanvas = Pick<CanvasHTMLAttributes<HTMLCanvasElement>, 'id' | 'role' | 'tabIndex' | 'title'> & AriaAttributes;
const ofTheCanvas = /^(id|role|tabIndex|title|aria-.*|data-.*)$/;

export interface ZuriProps extends Options, OfTheCanvas {
  className?: string;
  style?: CSSProperties;
  /** Called once the file is loaded and playing. */
  onLoad?: (player: ZuriPlayer) => void;
  onError?: (error: Error) => void;
}

/** A canvas that plays a `.zur` file. Size it with CSS; it renders at device resolution. */
export function Zuri({ className, style, onLoad, onError, ...options }: ZuriProps) {
  const { canvasRef, player, error } = useZuri(options);
  const callbacks = useRef({ onLoad, onError });
  callbacks.current = { onLoad, onError };
  useEffect(() => {
    if (player) callbacks.current.onLoad?.(player);
  }, [player]);
  useEffect(() => {
    if (error) callbacks.current.onError?.(error);
  }, [error]);
  const own = Object.fromEntries(Object.entries(options).filter(([name]) => ofTheCanvas.test(name)));
  return <canvas {...own} ref={canvasRef} className={className} style={{ touchAction: 'none', ...style }} />;
}
