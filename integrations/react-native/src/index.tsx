// Zuri for React Native: <Zuri>, a native view over the Swift (iOS) and Java (Android) libraries.
import React, { forwardRef, useImperativeHandle, useRef } from 'react';
import type { ViewProps } from 'react-native';
import ZuriView, { Commands } from './ZuriViewNativeComponent';

export type ZuriFit = 'contain' | 'cover' | 'fill' | 'none' | 'width' | 'height' | 'scaleDown';
export type ZuriAlignment = 'center' | 'topLeft' | 'topCenter' | 'topRight' | 'centerLeft' | 'centerRight' | 'bottomLeft' | 'bottomCenter' | 'bottomRight';
export type ZuriPointer = 'move' | 'down' | 'up' | 'exit';

const fits: ZuriFit[] = ['contain', 'cover', 'fill', 'none', 'width', 'height', 'scaleDown'];
const alignments: ZuriAlignment[] = ['center', 'topLeft', 'topCenter', 'topRight', 'centerLeft', 'centerRight', 'bottomLeft', 'bottomCenter', 'bottomRight'];
const pointers: ZuriPointer[] = ['move', 'down', 'up', 'exit'];

export interface ZuriProps extends ViewProps {
  /** The .zur file's bytes, in base64 (from a file you read, or an asset you fetch). */
  base64: string;
  artboard?: number;
  fit?: ZuriFit;
  alignment?: ZuriAlignment;
  /** Hears the events the scene fires, by name. */
  onEvent?: (name: string) => void;
}

/** What a ref to <Zuri> does: view-model properties by name or path ("card/title"), and the pointer. */
export interface ZuriHandle {
  fire(name: string): void;
  setNumber(name: string, value: number): void;
  setBool(name: string, value: boolean): void;
  setString(name: string, value: string): void;
  /** A color as 0xAARRGGBB. */
  setColor(name: string, argb: number): void;
  /** A pointer's event at (x, y) in the view's points, y down: what a touch does, for tests and remotes. */
  pointer(kind: ZuriPointer, x: number, y: number): void;
}

/** The layout prop: a fit OR an alignment shifted by 8, as the runtime takes it. */
function layout(fit: ZuriFit = 'contain', alignment: ZuriAlignment = 'center'): number {
  // (One not known, from plain JS: the first, as the runtime takes one it does not know.)
  return Math.max(fits.indexOf(fit), 0) | (Math.max(alignments.indexOf(alignment), 0) << 8);
}

/** Plays a .zur file's artboard: advanced each frame, drawn at the screen's pixels, touched. */
export const Zuri = forwardRef<ZuriHandle, ZuriProps>(function Zuri({ base64, artboard = 0, fit, alignment, onEvent, ...view }, ref) {
  const native = useRef<React.ElementRef<typeof ZuriView>>(null);
  useImperativeHandle(ref, () => {
    const call = (command: (view: React.ElementRef<typeof ZuriView>) => void) => native.current && command(native.current);
    return {
      fire: (name) => call((v) => Commands.fire(v, name)),
      setNumber: (name, value) => call((v) => Commands.setNumber(v, name, value)),
      setBool: (name, value) => call((v) => Commands.setNumber(v, name, value ? 1 : 0)),
      setString: (name, value) => call((v) => Commands.setString(v, name, value)),
      // (As a signed 32-bit number, as codegen's Int32 carries it.)
      setColor: (name, argb) => call((v) => Commands.setColor(v, name, argb | 0)),
      pointer: (kind, x, y) => pointers.includes(kind) && call((v) => Commands.pointer(v, pointers.indexOf(kind), x, y)),
    };
  }, []);
  return <ZuriView ref={native} {...view} data={base64} artboard={artboard} layout={layout(fit, alignment)} onZuriEvent={(event) => onEvent?.(event.nativeEvent.name)} />;
});
