// Loads the Zuri editor runtime (the wasm build that can compile JSON source) and its
// schema once at startup. Everything else imports `runtime` and `schema` from here.

import { type Runtime, loadRuntime } from '@seedexr/zuri';
import wasmUrl from '@seedexr/zuri/zuri-editor.wasm?url';
import guestUrl from '@seedexr/zuri/luau-guest.wasm?url';
import { type Schema, makeSchema } from './doc/schema.ts';

export let runtime: Runtime;
export let schema: Schema;

export async function initRuntime(): Promise<void> {
  runtime = await loadRuntime(wasmUrl, guestUrl);
  // (Its scripts' sandbox ready, so that a file with a script compiles, loads and plays its
  // scripts in the preview; one that will not load leaves the rest of the editor working.)
  await runtime.scripts().catch((e) => console.warn('Zuri: scripts will not run here:', e));
  schema = makeSchema(runtime.schema());
}
