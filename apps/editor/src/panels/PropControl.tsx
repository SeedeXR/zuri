// The control for one property of one object, chosen by the property's schema kind.
// Shared by the inspector and the compact rows of the timeline and state machine panels.

import { setProp, setPropsMany } from '../actions.ts';
import { valueOf, valuePatch } from '../doc/autokey.ts';
import { type Node, parentOf, walk } from '../doc/model.ts';
import { bindable, conditionInput, inputKind } from '../doc/ops.ts';
import { type PropDef, defaultOf, isAnimatable, playChoices, propDef, refCandidates, resolveRef } from '../doc/schema.ts';
import { schema } from '../runtime.ts';
import { useStore } from '../store.ts';
import { Checkbox, ColorField, NumberField, SelectField, TextField } from './fields.tsx';

const MULTILINE = new Set(['d', 'text', 'wgsl', 'glsl', 'hlsl']);

/** Drag sensitivity per number property. Presentational only: unit-range properties need finer steps. */
export const stepOf = (def: PropDef): number => (/0\.\.1|scale|multipl|seconds|fraction|easing|trim/i.test(def.doc) ? 0.01 : 1);

/** The properties a Track or Bind may name: those of the object it drives. */
function propertyNames(doc: readonly Node[], node: Node): string[] {
  const target = node.type === 'Track' ? resolveRef(schema, doc, node.id, 'target', node.props.target) : parentOf(doc, node.id);
  if (node.type !== 'Track') return bindable(schema, target?.type ?? '');
  return (schema.types.get(target?.type ?? '')?.properties ?? []).filter((p) => isAnimatable(p) || p.name === 'd').map((p) => p.name);
}

/** What a reference may name: for a Condition's `with`, only a Property of its input's kind (the runtime refuses the rest). */
function withOptions(doc: readonly Node[], node: Node, prop: string): string[] {
  const names = refCandidates(schema, doc, node.id, prop);
  if (node.type !== 'Condition' || prop !== 'with') return names;
  const kind = inputKind(schema, doc, node.id, node.props.input);
  return names.filter((name) => kind !== 'none' && inputKind(schema, doc, node.id, name) === kind);
}

/** The Property a Start starts: the nested artboard's, by the Start's `into`. A Property is its own. */
function startedProperty(doc: readonly Node[], node: Node): Node | undefined {
  if (node.type !== 'Start') return node;
  const artboard = doc.find((n) => n.type === 'Artboard' && n.props.name === parentOf(doc, node.id)?.props.artboard);
  return [...walk(artboard ? [artboard] : [])].find((n) => n.type === 'Property' && n.props.name === node.props.into);
}

/**
 * What kind of value a Key, Property, Start or Condition holds: decided by the track's
 * property, the valueType, (a Start's) the nested artboard's Property it starts, or (a
 * Condition's) its input's.
 */
export function valueKind(doc: readonly Node[], node: Node): 'number' | 'color' | 'string' | 'boolean' | 'enum' | 'none' {
  if (node.type === 'Start') {
    const started = startedProperty(doc, node);
    return started ? valueKind(doc, started) : 'number';
  }
  if (node.type === 'Condition') return inputKind(schema, doc, node.id, node.props.input);
  if (node.type === 'Property') {
    const type = node.props.valueType ?? 'number';
    return type === 'bool' ? 'boolean' : type === 'trigger' ? 'none' : (type as 'number' | 'color' | 'string' | 'enum');
  }
  const kind = schema.props.get(String(parentOf(doc, node.id)?.props.property))?.kind;
  return kind === 'color' || kind === 'string' ? kind : 'number';
}

export function ValueControl({ node, kind }: { node: Node; kind: ReturnType<typeof valueKind> }) {
  const doc = useStore((s) => s.doc);
  const value = valueOf(node);
  const write = (v: unknown, coalesce = '') => setPropsMany([[node.id, valuePatch(v, kind === 'string')]], coalesce);
  // An enum's value is one of its Options, by position or by name: written by position.
  if (kind === 'enum') {
    const options = (startedProperty(doc, node)?.children ?? []).filter((n) => n.type === 'Option').map((n) => String(n.props.name ?? ''));
    const name = typeof value === 'number' ? (options[value] ?? '') : String(value ?? options[0] ?? '');
    return <SelectField label="value" value={name} options={options} onChange={(v) => write(options.indexOf(v))} />;
  }
  if (kind === 'boolean') return <Checkbox label="value" value={Boolean(value)} onChange={write} />;
  if (kind === 'color') return <ColorField label="value" value={typeof value === 'string' ? value : '#000000'} onChange={(v) => write(v, `${node.id}:value`)} />;
  if (kind === 'string') return <TextField label="value" value={typeof value === 'string' ? value : ''} onChange={write} multiline />;
  return <NumberField label="value" value={typeof value === 'number' ? value : Number(value) || 0} step={0.1} onChange={write} />;
}

/**
 * Edits `prop` of `node`. `shown` overrides the displayed value (the animated value at
 * the playhead in Animate mode); writes always go through `setProp`, which handles auto-key.
 */
export function PropControl({ node, prop, shown }: { node: Node; prop: string; shown?: unknown }) {
  const doc = useStore((s) => s.doc);
  const def = propDef(schema, node.type, prop);
  if (!def) return null;
  const value = shown ?? node.props[prop] ?? defaultOf(def);
  const set = (v: unknown, coalesce = '') => setProp(node.id, def.name, v, coalesce);
  const text = typeof value === 'string' ? value : '';
  // What a nested artboard plays: its first state machine (no `play`), one of its own by
  // name, or nothing (`""`, which a text field would take for no `play` at all).
  if (node.type === 'NestedArtboard' && def.name === 'play') {
    const nothing = '\u0000nothing';
    return (
      <SelectField
        label={def.name}
        value={value === '' && 'play' in node.props ? nothing : text}
        options={[{ value: nothing, label: 'Nothing' }, ...playChoices(doc, node)]}
        placeholder="The first"
        onChange={(v) => set(v === nothing ? '' : v || undefined)}
      />
    );
  }
  // (A Play's: one more Animation of its NestedArtboard's artboard.)
  if (node.type === 'Play' && def.name === 'play') {
    return <SelectField label={def.name} value={text} options={playChoices(doc, node)} placeholder="An animation" onChange={(v) => set(v || undefined)} />;
  }
  switch (def.kind) {
    case 'number':
    case 'integer':
      return (
        <NumberField label={def.name} value={typeof value === 'number' ? value : 0} step={stepOf(def)} integer={def.kind === 'integer'} min={def.kind === 'integer' ? 0 : undefined} onChange={set} />
      );
    case 'boolean':
      return <Checkbox label={def.name} value={Boolean(value)} onChange={set} />;
    case 'enum':
      return <SelectField label={def.name} value={text} options={def.values ?? []} onChange={set} />;
    case 'color':
      return <ColorField label={def.name} value={text || '#000000'} onChange={(v) => set(v, `${node.id}:${def.name}`)} />;
    case 'reference':
      return (
        <SelectField
          label={def.name}
          value={text}
          options={withOptions(doc, node, def.name)}
          placeholder="None"
          onChange={(v) => {
            // (A nested artboard of another artboard plays the first, unless that has what it played.)
            const play = node.props.play;
            const kept = typeof play !== 'string' || play === '' || playChoices(doc, { ...node, props: { ...node.props, artboard: v } }).includes(play);
            if (node.type === 'NestedArtboard' && def.name === 'artboard' && !kept) setPropsMany([[node.id, { artboard: v || undefined, play: undefined }]]);
            else if (node.type === 'Condition' && def.name === 'input') setPropsMany([[node.id, conditionInput(schema, doc, node, v)]]);
            // (A Condition on the focus tests no Property: what it compared goes.)
            else if (node.type === 'Condition' && def.name === 'focused' && v)
              setPropsMany([[node.id, { focused: v, input: undefined, value: undefined, colorValue: undefined, textValue: undefined, with: undefined, ...(['eq', 'ne', undefined].includes(node.props.op as string | undefined) ? {} : { op: 'eq' }) }]]);
            else set(v || undefined);
          }}
        />
      );
    case 'property-name':
      return <SelectField label={def.name} value={text} options={propertyNames(doc, node)} placeholder="Choose…" onChange={(v) => set(v || undefined)} />;
    case 'bytes':
      return <span className="flex h-5.5 items-center truncate px-1.5 text-fg-dim">{text.startsWith('@') ? text : `${Math.round((text.length * 3) / 4 / 102.4) / 10} KB embedded`}</span>;
    case 'string':
      return (
        <TextField
          label={def.name}
          value={text}
          placeholder={def.name === 'name' ? node.type : ''}
          multiline={MULTILINE.has(def.name)}
          mono={MULTILINE.has(def.name) && def.name !== 'text'}
          onChange={(v) => set(v === '' ? undefined : v)}
        />
      );
  }
}
