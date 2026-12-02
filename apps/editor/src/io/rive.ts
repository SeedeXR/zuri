/**
 * Whether importing `name` asks the person for Rive's blend: a `.riv` whose import, done
 * Zuri's way, said its blend states would blend otherwise (the importer's note, `BLENDED`
 * in crates/zuri-import/src/riv.rs, begins "blend states").
 */
export const asksRiveBlend = (name: string, notes: readonly string[]): boolean =>
  name.toLowerCase().endsWith('.riv') && notes.some((note) => note.startsWith('blend states'));
