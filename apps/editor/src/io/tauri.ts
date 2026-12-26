// The desktop shell's side of file IO: native dialogs and the Rust commands in
// src-tauri/src/main.rs. Everything here is only called when `isTauri` is true.

import { invoke } from '@tauri-apps/api/core';
import { getCurrentWindow } from '@tauri-apps/api/window';
import { type DialogFilter, open, save } from '@tauri-apps/plugin-dialog';

/** True inside the Tauri window; false in a plain browser tab. */
export const isTauri: boolean = '__TAURI_INTERNALS__' in window;

// The extensions here are also the ones `read_file` / `write_text` / `export_zur` accept (src-tauri/src/main.rs).
export const pickOpenPath = (filters: DialogFilter[]): Promise<string | null> => open({ multiple: false, directory: false, filters });
export const pickSavePath = (defaultPath: string, filters: DialogFilter[]): Promise<string | null> => save({ defaultPath, filters });

/** Tells the shell whether quitting now would lose work: macOS asks it, and does not wait (main.rs). */
export function sayUnsaved(unsaved: boolean): void {
  if (unsaved !== said) void invoke('set_unsaved', { unsaved: (said = unsaved) });
}
let said = false;

/** The window closes (its button, Quit) only where `may` says so. */
export function onClose(may: () => Promise<boolean>): Promise<unknown> {
  let asking = false;
  return getCurrentWindow().onCloseRequested(async (event) => {
    // (Asked to close again while the question is open: one question.)
    if (asking) return event.preventDefault();
    asking = true;
    try {
      if (!(await may())) event.preventDefault();
    } finally {
      asking = false;
    }
  });
}

export const readFile = async (path: string): Promise<Uint8Array> => new Uint8Array(await invoke<ArrayBuffer>('read_file', { path }));
export const writeText = (path: string, text: string): Promise<void> => invoke('write_text', { path, text });
/** The source made of a file the desktop importer reads, and what of it (a Lottie animation) was not imported. */
export const importFile = (path: string, riveBlend = false): Promise<[string, string[]]> => invoke('import_file', { path, riveBlend });
export const translateShader = (wgsl: string): Promise<[glsl: string, hlsl: string]> => invoke('translate_shader', { wgsl });
/** The full build: `@path` assets resolved against `baseDir`, shaders translated. */
export const exportZur = (json: string, baseDir: string, path: string): Promise<void> => invoke('export_zur', { json, baseDir, path });

/** The fonts installed on this machine: `[family, style, path, number in that file]`. */
export const systemFonts = (): Promise<[string, string, string, number][]> => invoke('system_fonts');
/** One of the fonts `systemFonts` listed, as a font file of its own. */
export const readFont = async (path: string, index: number): Promise<Uint8Array> => new Uint8Array(await invoke<ArrayBuffer>('read_font', { path, index }));

export const baseName = (path: string): string => path.split(/[\\/]/).pop() ?? path;
export const dirName = (path: string): string => path.replace(/[\\/][^\\/]*$/, '') || '.';
