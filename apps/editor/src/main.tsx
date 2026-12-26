// Entry point: load the runtime, open a document, install shortcuts, mount the app.

import { StrictMode } from 'react';
import { createRoot } from 'react-dom/client';
import { App } from './App.tsx';
import './styles.css';
import { defaultDocument } from './doc/ops.ts';
import { mayDiscard, openExample } from './io/files.ts';
import { isTauri, onClose, sayUnsaved } from './io/tauri.ts';
import { initRuntime } from './runtime.ts';
import { installShortcuts } from './shortcuts.ts';
import { commitField, store, typing, unsaved } from './store.ts';

const root = document.getElementById('root')!;

try {
  await initRuntime();
  store.open(defaultDocument(), 'Untitled.json', null);
  // Dev hook: `?example=button` opens examples/button.json.
  const example = new URLSearchParams(location.search).get('example');
  if (example) await openExample(example);
  installShortcuts();
  // A press anywhere else commits the field being typed in before it does anything: the press may
  // select another object, whose fields take the place of these before they lose the focus.
  window.addEventListener('pointerdown', (e) => e.target !== document.activeElement && commitField(), { capture: true });
  // Leaving with unsaved changes asks first (the desktop window's closing is no unload).
  if (isTauri) {
    await onClose(mayDiscard);
    // (A field that has the focus may hold what is typed and not in the document yet.)
    const say = () => sayUnsaved(unsaved(store.get()) || typing());
    store.subscribe(say);
    window.addEventListener('focusin', say);
    window.addEventListener('focusout', () => setTimeout(say));
  }
  window.addEventListener('beforeunload', (e) => {
    if (unsaved(store.get())) e.preventDefault();
  });
  createRoot(root).render(
    <StrictMode>
      <App />
    </StrictMode>,
  );
} catch (e) {
  root.textContent = `Zuri could not start: ${e instanceof Error ? e.message : String(e)}`;
}
