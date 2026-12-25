// Document files: New, Open (.json source or .zur), Save / Save As (JSON source) and
// Export (.zur). Uses native dialogs inside Tauri and file inputs / downloads in a browser.

import { toast } from '../actions.ts';
import { fromSource, toSource } from '../doc/model.ts';
import { defaultDocument } from '../doc/ops.ts';
import { runtime } from '../runtime.ts';
import { commitField, store, unsaved } from '../store.ts';
import { asksRiveBlend } from './rive.ts';
import { baseName, dirName, exportZur, importFile, isTauri, pickOpenPath, pickSavePath, readFile, writeText } from './tauri.ts';

/** Example documents from the repository, bundled for the File menu and the `?example=` dev hook. */
const EXAMPLES = import.meta.glob<string>('../../../../examples/*.json', { query: '?raw', import: 'default' });
export const exampleNames: string[] = Object.keys(EXAMPLES).map((path) => baseName(path).replace('.json', ''));

/** Ask the browser for a file. Resolves null when the picker is cancelled. */
function pickFile(accept: string): Promise<File | null> {
  return new Promise((resolve) => {
    const input = document.createElement('input');
    input.type = 'file';
    input.accept = accept;
    input.onchange = () => resolve(input.files?.[0] ?? null);
    input.oncancel = () => resolve(null);
    input.click();
  });
}

/** Pick a file with one of `extensions`: a native dialog in Tauri (which also knows its path), a file input in a browser. */
export async function pick(kind: string, extensions: string[]): Promise<{ name: string; bytes: Uint8Array; path: string | null } | null> {
  if (isTauri) {
    const path = await pickOpenPath([{ name: kind, extensions }]);
    return path ? { name: baseName(path), bytes: await readFile(path), path } : null;
  }
  const file = await pickFile(extensions.map((e) => `.${e}`).join(','));
  return file ? { name: file.name, bytes: new Uint8Array(await file.arrayBuffer()), path: null } : null;
}

function download(name: string, data: BlobPart, type: string): void {
  const url = URL.createObjectURL(new Blob([data], { type }));
  const a = document.createElement('a');
  a.href = url;
  a.download = name;
  a.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

/** The question a Rive file's import asks. */
const RIVE_BLEND =
  "Blend this Rive file's blend states as Rive does?\n\nRive lays each animation over what the frame before left, so the result depends on their order and settles over a few frames. Cancel keeps Zuri's blend: an even mix of the two around the input.";

/** Nothing unsaved, or the person lets it go. (Awaited: in the desktop app the dialog plugin's
 * `confirm` answers with a promise, which is true whatever the answer.) */
export async function mayDiscard(): Promise<boolean> {
  commitField();
  return !unsaved(store.get()) || (await confirm('Discard the unsaved changes to this document?'));
}

/** Run a file command, reporting any failure instead of throwing into the UI. */
export async function guarded(what: string, f: () => Promise<void> | void): Promise<void> {
  try {
    await f();
  } catch (e) {
    toast(`${what}: ${e instanceof Error ? e.message : String(e)}`, 'error');
  }
}

/** A Lottie animation is JSON too, and no Zuri document: it has layers and no `zuri`. */
function isLottie(text: string): boolean {
  try {
    const json = JSON.parse(text);
    return Array.isArray(json?.layers) && json.zuri === undefined;
  } catch {
    return false; // (What is wrong with it is said where it is read as a document.)
  }
}

/** Load file contents as the document. `.zur` files are decompiled to source first, and a Lottie animation (its `.json`, or a `.lottie` archive) or a Rive file (`.riv`) is imported (by the desktop app: the importer is not in the browser). */
export async function openBytes(name: string, bytes: Uint8Array, path: string | null): Promise<void> {
  const [binary, archive] = [['.zur'], ['.lottie', '.riv']].map((ends) => ends.some((end) => name.toLowerCase().endsWith(end)));
  const text = binary ? runtime.decompile(bytes) : archive ? '' : new TextDecoder().decode(bytes);
  if (archive || (!binary && isLottie(text))) {
    const rive = name.toLowerCase().endsWith('.riv');
    const what = rive ? 'a Rive file' : 'a Lottie animation';
    if (!path) throw new Error(`this is ${what}: the desktop app imports it, and so does \`zuri import\``);
    // A Rive file's blend states blend as Zuri's do unless the person asks for Rive's: asked
    // only where they would blend otherwise (`asksRiveBlend`, tested; the rest runs only in
    // the desktop app, through Tauri).
    let [source, left] = await importFile(path);
    if (asksRiveBlend(name, left) && (await confirm(RIVE_BLEND))) [source, left] = await importFile(path, true);
    // What is made of it has no file yet: saving asks where to put it.
    store.open(fromSource(source), name.replace(/\.(json|lottie|riv)$/i, '.zuri.json'), null);
    if (left.length) toast(`Not imported: ${left.join('; ')}`);
    return;
  }
  // A decompiled .zur has no source file yet: saving asks where to put it.
  store.open(fromSource(text), binary ? name.replace(/\.zur$/i, '.json') : name, binary ? null : path);
}

export const newDocument = (): Promise<void> =>
  guarded('Could not make a new document', async () => {
    if (await mayDiscard()) store.open(defaultDocument(), 'Untitled.json', null);
  });

export const openDocument = (): Promise<void> =>
  guarded('Could not open the file', async () => {
    if (!(await mayDiscard())) return;
    const file = await pick('Zuri documents', ['json', 'zur', 'lottie', 'riv']);
    if (file) await openBytes(file.name, file.bytes, file.path);
  });

export const openExample = (name: string): Promise<void> =>
  guarded('Could not open the example', async () => {
    const load = Object.entries(EXAMPLES).find(([path]) => baseName(path) === `${name}.json`)?.[1];
    if (!load) throw new Error(`there is no example named "${name}"`);
    if (await mayDiscard()) store.open(fromSource(await load()), `${name}.json`, null);
  });

export const saveDocument = (saveAs = false): Promise<void> =>
  guarded('Could not save', async () => {
    commitField();
    const { doc, fileName, filePath } = store.get();
    const text = toSource(doc);
    if (!isTauri) {
      download(fileName, text, 'application/json');
      store.set({ saved: doc });
      return;
    }
    const path = (!saveAs && filePath) || (await pickSavePath(filePath ?? fileName, [{ name: 'Zuri source', extensions: ['json'] }]));
    if (!path) return;
    await writeText(path, text);
    store.set({ saved: doc, filePath: path, fileName: baseName(path) });
  });

export const exportDocument = (): Promise<void> =>
  guarded('Could not export', async () => {
    commitField();
    const { doc, fileName, filePath } = store.get();
    const name = fileName.replace(/\.json$/i, '') + '.zur';
    if (!isTauri) {
      download(name, runtime.compile(toSource(doc)) as BlobPart, 'application/octet-stream');
      return;
    }
    const path = await pickSavePath(filePath ? `${dirName(filePath)}/${name}` : name, [{ name: 'Zuri file', extensions: ['zur'] }]);
    if (!path) return;
    await exportZur(toSource(doc), filePath ? dirName(filePath) : '.', path);
    toast(`Exported ${baseName(path)}`);
  });
