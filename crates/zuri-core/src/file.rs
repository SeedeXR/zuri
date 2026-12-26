//! A loaded `.zur` file: the raw object tree plus everything that can be compiled once and
//! shared by all instances (scene topology, animations, state machines, view-model layout).

use crate::format::{self, RawObject};
use crate::geom::{self, parse_svg_path, sort_keyed, Mat, Path};
use crate::model::Mesh;
use crate::schema::{self, p, t, Kind};
use crate::{Error, Result};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

pub const NONE: u32 = u32::MAX;

/// A runtime property value.
#[derive(Clone, Debug, PartialEq)]
pub enum PVal {
    F(f32),
    C(u32),
    U(u32),
    S(Arc<str>),
    P(Arc<Path>),
}

/// Decoded pixels of an image, premultiplied RGBA8.
pub struct Image {
    pub w: u32,
    pub h: u32,
    pub px: Vec<u8>,
}

/// A map from small numbers (file indices) to values: pairs kept in order of their
/// number, found by halving. In place of a HashMap, whose hashing was 8.6 KB of the player's
/// wasm; this is a few hundred bytes, and for the thousands of objects of a scene it finds
/// one in as many steps as a hash takes to work out.
// ponytail: one out of order moves those after it (a host's pictures and shader textures,
// which come as it sends them): fine for the hundreds a scene has; a BTreeMap if a host
// sends thousands out of order.
pub struct Ids<V>(Vec<(u32, V)>);

impl<V> Ids<V> {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Ids(Vec::new())
    }
    pub fn get(&self, key: &u32) -> Option<&V> {
        self.0.binary_search_by_key(key, |(k, _)| *k).ok().map(|at| &self.0[at].1)
    }
    /// (One in order, as most are, goes on the end.)
    pub fn insert(&mut self, key: u32, value: V) {
        match self.0.binary_search_by_key(&key, |(k, _)| *k) {
            Ok(at) => self.0[at].1 = value,
            Err(at) => self.0.insert(at, (key, value)),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

pub struct NodeDef {
    pub ty: u16,
    /// File index of the object.
    pub obj: u32,
    /// Node index of the parent, or `NONE` for the artboard itself.
    pub parent: u32,
    pub children: Vec<u32>,
    /// The children that are drawn in their own right, in document order.
    pub draws: Vec<u32>,
}

pub struct Key {
    pub frame: f32,
    pub val: PVal,
    pub interp: u32,
    /// What its easing needs: a cubic's control points (x1, y1, x2, y2), or for an
    /// elastic key how far it swings, how fast it turns and how far it is shifted.
    pub ease: [f32; 4],
}
pub struct Track {
    /// What it keys: a node's property, or (`node` `NONE`) the view-model Property of the
    /// slot `slot`'s value.
    pub node: u32,
    pub prop: u16,
    pub keys: Vec<Key>,
    pub slot: u32,
}
pub struct Anim {
    pub name: String,
    pub fps: f32,
    pub duration: f32,
    pub looping: u32,
    pub speed: f32,
    /// A whole frame at a time (`quantize`).
    pub quantize: bool,
    pub tracks: Vec<Track>,
    /// (frame, Event file index): reported when playback passes the frame.
    /// Each Cue: its frame, its Event (or `NONE`) and the slot of the trigger it fires (or `NONE`).
    pub cues: Vec<(f32, u32, u32)>,
}

#[derive(Default)]
pub struct Cond {
    /// What it compares: a color (3), a string (4), or numbers (0); or where the focus is (5,
    /// with the node in `slot`); or what a script says (6, its `ScriptUse` in `slot`: in a
    /// player without scripting, it never holds).
    pub kind: u32,
    pub slot: usize,
    pub op: u32,
    pub value: f32,
    /// What a color or a string Property is compared with (`colorValue`, `textValue`).
    pub color: u32,
    pub text: Arc<str>,
    /// Compare against this slot's number instead of `value`.
    pub with: Option<usize>,
}
/// A change to a view-model Property: `action` indexes the schema's enum (set, toggle, fire, add).
#[derive(Clone, Copy)]
pub struct Act {
    /// The Property it changes; the Event it reports, for an `action` of 4.
    pub slot: usize,
    pub action: u32,
    pub value: f32,
    /// In a `gamepad` Listener, what of the gamepad it takes in place of `value` (`padValue`,
    /// `padIndex`; 0: its own value).
    pub pad: (u32, u32),
}
pub struct Transition {
    pub to: usize,
    pub blend: f32,
    pub exit_time: f32,
    pub conds: Vec<Cond>,
    /// How the cross-fade progresses: `interp` (linear, hold, cubic) and the cubic's control points.
    pub interp: u32,
    pub ease: [f32; 4],
    pub pause: bool,
    pub chance: f32,
    pub acts: Vec<Act>,
}
pub struct State {
    pub obj: u32,
    pub kind: u32,
    pub anim: Option<usize>,
    pub speed: f32,
    pub input: Option<usize>,
    /// The BlendAnimations: (animation, `value`, slot of `input`). A `blend` state has them
    /// sorted by `value` (the position on its input's axis); a `direct` state keeps
    /// document order, and `value` or the slot's number is the weight.
    pub blend: Vec<(usize, f32, Option<usize>)>,
    /// How a blend's animations are laid together (`stack`: 0 Zuri's, 1 over the frame
    /// before, 2 over the design values).
    pub stack: u32,
    pub transitions: Vec<Transition>,
}
pub struct Layer {
    pub states: Vec<State>,
    pub entry: usize,
    pub any: Vec<usize>,
}
/// Positions in the schema's `event` enum of the Listener events that are not pointer events.
pub const EVENT_CHANGE: u32 = 6;
pub const EVENT_KEY_DOWN: u32 = 7;
pub const EVENT_KEY_UP: u32 = 8;
pub const EVENT_DRAG: u32 = 9;
pub const EVENT_FOCUS: u32 = 10;
pub const EVENT_BLUR: u32 = 11;
pub const EVENT_EVENT: u32 = 12;
pub const EVENT_GAMEPAD: u32 = 13;
/// What a Listener's `focus` does to the keyboard's focus.
pub const FOCUS_TARGET: u32 = 1;
pub const FOCUS_NEXT: u32 = 2;
pub const FOCUS_PREVIOUS: u32 = 3; // (4: clear)
/// ... and the arrows' (`left`, `right`, `up`, `down`), in the schema's order.
pub const FOCUS_LEFT: u32 = 5;
pub const FOCUS_DOWN: u32 = 8;

pub struct Listener {
    pub target: Option<u32>,
    /// A `change` listener: the slot it watches.
    pub watch: Option<usize>,
    /// An `event` listener: the Event it hears (an object of the file).
    pub hears: Option<u32>,
    /// A `keyDown` / `keyUp` listener: the key it reacts to (None = any key).
    pub key: Option<Arc<str>>,
    pub event: u32,
    pub acts: Vec<Act>,
    /// The object it moves to the pointer, and whether that keeps its distance from it.
    pub align: Option<(u32, bool)>,
    /// What it does to the keyboard's focus (`FOCUS_*`; 0 nothing).
    pub focus: u32,
    /// A key or pointer Listener heard before what is inside its target (Rive's capture phase).
    pub capture: bool,
    /// A capture `down` Listener whose press is its own till it is let go.
    pub stop: bool,
    /// A `gamepad` Listener: what it hears, each (gamepad, slot, phase, raw) as its GamepadInputs
    /// say (none: every event).
    pub pads: Vec<[u32; 4]>,
}
pub struct Machine {
    pub name: String,
    pub layers: Vec<Layer>,
    pub listeners: Vec<Listener>,
}

pub struct VmProp {
    pub obj: u32,
    pub name: String,
    pub ty: u32,
    pub num: f32,
    pub color: u32,
    pub text: Arc<str>,
    /// The names an `enum` Property's number stands for.
    pub options: Vec<Arc<str>>,
}
pub struct BindDef {
    pub node: u32,
    pub prop: u16,
    pub slot: usize,
    pub mul: f32,
    pub add: f32,
    /// What a number is kept within after `mul` and `add`, and how it is made whole
    /// (0 not, 1 the nearest, 2 down, 3 up).
    pub min: f32,
    pub max: f32,
    pub round: u32,
    /// `direction`: 0 to the object, 1 to the view model, 2 both ways.
    pub dir: u32,
    pub format: Option<Arc<str>>,
    pub decimals: u32,
    /// Seconds over which a number or a color goes to a new value of the Property.
    pub smooth: f32,
    /// How its text is finished: see `finished` in instance.rs.
    pub pad: u32,
    pub pad_with: Option<Arc<str>>,
    pub pad_end: bool,
    pub trim: bool,
    pub commas: bool,
    pub trim_zeros: bool,
    /// Writes only when its Property changes (Rive's).
    pub when_changed: bool,
    /// The ScriptAsset (a converter) its value goes through, by file index.
    pub script: Option<u32>,
    /// Its script's inputs (none in a player without scripting).
    pub inputs: Vec<ScriptInput>,
}

/// A Condition's or an Action's script, and its inputs.
pub struct ScriptUse {
    pub script: u32,
    pub inputs: Vec<ScriptInput>,
}

/// An input of a script: the field `name` of its `self`, the Property of `slot` where it has
/// one, or else a value (a string, a color, or the number).
pub struct ScriptInput {
    pub name: Arc<str>,
    pub slot: Option<usize>,
    pub num: f32,
    pub color: Option<u32>,
    pub text: Option<Arc<str>>,
}

/// What a nested artboard plays.
#[derive(Clone, Copy)]
pub enum Play {
    /// Its first state machine, or failing that its first animation.
    Auto,
    /// Nothing (`play` that names none): it stands as its document has it.
    Nothing,
    Machine(usize),
    Anim(usize),
}
/// A NestedArtboard node, resolved against the artboard it instantiates.
pub struct Nest {
    pub node: u32,
    pub artboard: usize,
    pub play: Play,
    /// Its Plays: (the Play's node here, the Animation it plays there), laid over `play` in order.
    pub also: Vec<(u32, usize)>,
    /// (view-model slot here, slot in the nested artboard, `direction`): written down every
    /// frame (0), taken back from it (1), or both (2).
    pub binds: Vec<(usize, usize, u32)>,
    /// Slots in the nested artboard that are given a copy's position in the list.
    pub indexed: Vec<usize>,
    /// What its Properties start with, as each copy is made.
    pub starts: Vec<Start>,
}

/// A value a nested artboard's Property (its slot `to`) starts with: in every copy (0), or
/// in the one `copy` says (1 the first).
pub struct Start {
    pub to: usize,
    pub copy: u32,
    pub num: f32,
    pub color: u32,
    pub text: Arc<str>,
}
impl Artboard {
    /// The Runs of Text node `text`, in order.
    pub fn runs(&self, text: u32) -> impl Iterator<Item = u32> + '_ {
        self.nodes[text as usize].children.iter().copied().filter(|c| self.nodes[*c as usize].ty == t::RUN)
    }
}

/// A Skin: `weights[i]` is how firmly the bone holds the i-th point of the path
/// (empty: every point alike).
pub struct Skin {
    pub path: u32,
    pub bone: u32,
    pub weights: Vec<f32>,
    /// `bind`: from the Path's space into the bone's, as they were when it was bound.
    pub bind: Option<Mat>,
}

pub struct Artboard {
    pub obj: u32,
    pub name: String,
    /// Scene nodes in file order; node 0 is the artboard. Parents precede children.
    pub nodes: Vec<NodeDef>,
    /// File index -> node index.
    pub local: Ids<u32>,
    pub anims: Vec<Anim>,
    pub machines: Vec<Machine>,
    pub vm: Vec<VmProp>,
    pub binds: Vec<BindDef>,
    /// What else runs a script (a Condition's `slot`, an Action's): which, and with what
    /// inputs. Each has a `self` of its own, numbered after the Binds' (none in a player
    /// without scripting).
    #[cfg(any(scripts, feature = "json"))]
    pub uses: Vec<ScriptUse>,
    /// Each ScriptedNode, and its script's use.
    #[cfg(any(scripts, feature = "json"))]
    pub scripted: Vec<(u32, usize)>,
    /// Each Fill or Stroke with a ScriptedPathEffect, and its script's use.
    #[cfg(any(scripts, feature = "json"))]
    pub effects: Vec<(u32, usize)>,
    /// Names of the Events this artboard declares.
    pub events: Vec<String>,
    /// NestedArtboard nodes that point at an artboard, in node order.
    pub nests: Vec<Nest>,
    /// The order world transforms take their second pass in where some node has a
    /// Constraint (see `order`), and where each node is in it. Both empty without Constraints.
    pub order: Vec<u32>,
    pub rank: Vec<u32>,
    pub skins: Vec<Skin>,
    /// The Text nodes that are set along a Shape's outline (`follow`).
    pub bent: Vec<u32>,
    /// The Layout nodes, in document order (a Layout before the Layouts inside it).
    pub layouts: Vec<u32>,
    /// For each axis of a Joystick that scrubs an animation: the node, the handle's
    /// property (`handleX` or `handleY`) and the animation (an index into `anims`).
    pub joysticks: Vec<(u32, u16, usize)>,
    /// Each Joystick whose handle follows an object, with that object.
    pub steered: Vec<(u32, u32)>,
    /// The nodes that have a Focus, in the document's order (Tab's): each with whether it
    /// can have focus, whether Tab stops at it, and its `edge`.
    pub focus: Vec<(u32, bool, bool, u32)>,
    /// Draw rules: each DrawTarget, in order, with the node that holds it, its target (or
    /// `NONE`) and whether over it; and for each node the nearest that holds any that it
    /// is, or is in (`NONE`: none).
    pub rules: Vec<(u32, u32, bool)>,
    pub ruled: Vec<u32>,
}

pub struct File {
    pub objects: Vec<RawObject>,
    pub artboards: Vec<Artboard>,
    /// Decoded image pixels by ImageAsset file index, supplied by the host.
    pub images: Mutex<Ids<Arc<Image>>>,
    /// Bumped by `set_image`, so instances that already settled draw the new pixels.
    pub image_gen: AtomicU32,
    pub meshes: Ids<Arc<Mesh>>,
    /// Something in the file is `opaque`, or can become so (a Bind or a Track of it).
    pub veils: bool,
    /// Something in the file is a Clip by what its source draws, or can become so (a Bind or
    /// a Track of its `by`): the pointer is weighed against it (`Instance::weigh`).
    pub weighs: bool,
    /// Each ScriptAsset's bytecode, by file index, compiled from its source when the file
    /// is loaded (empty in an authoring build without scripting; a player without it has
    /// no scripts).
    #[cfg(any(scripts, feature = "json"))]
    pub scripts: std::collections::HashMap<u32, Vec<u8>>,
    /// Each FontAsset as the shaper keeps it, by file index.
    #[cfg(feature = "shaping")]
    shapers: std::collections::HashMap<u32, harfrust::Font>,
    /// Which scripts a host lets run (`set_scripts`), and the keys it trusts to sign them.
    #[cfg(scripts)]
    trust: Mutex<(u32, Vec<[u8; 32]>)>,
    /// How long a script's call may run, how long an instance's scripts a frame, and how
    /// much memory all its instances' scripts may hold (`set_script_limits`).
    #[cfg(scripts)]
    pub(crate) script_limits: Arc<crate::script::Limits>,
}

/// What a host lets a file's scripts do (`File::set_scripts`): none run, ...
pub const SCRIPTS_OFF: u32 = 0;
/// ... those from source run (the default), ...
pub const SCRIPTS_SOURCE: u32 = 1;
/// ... or only those signed by a key the host trusts (`File::trust_script_key`).
pub const SCRIPTS_SIGNED: u32 = 2;

impl File {
    /// Which of the file's scripts may run: `SCRIPTS_OFF`, `SCRIPTS_SOURCE` or
    /// `SCRIPTS_SIGNED`; false for another number. For the instances made after, and for
    /// the scripts that have not yet run in those made before. A build without scripting
    /// runs none whatever this says.
    pub fn set_scripts(&self, scripts: u32) -> bool {
        #[cfg(scripts)]
        if scripts <= SCRIPTS_SIGNED {
            self.trust.lock().unwrap_or_else(std::sync::PoisonError::into_inner).0 = scripts;
        }
        scripts <= SCRIPTS_SIGNED
    }

    /// How long one call of a script may run (200 ms unless said), how long an instance's
    /// scripts and those of all nested in it may run in one frame (`advance`; 0, the default, for no such limit: a
    /// call past it waits for the next frame, and its Bind keeps the value it had), and how
    /// many megabytes all of this file's instances' scripts may hold (64 unless said; an
    /// instance's are held to 16 as well, those nested in it counted each). False, changing nothing, for a call limit or a
    /// memory of 0. A build without scripting runs none whatever.
    pub fn set_script_limits(&self, call_ms: u32, frame_ms: u32, memory_mb: u32) -> bool {
        if call_ms == 0 || memory_mb == 0 {
            return false;
        }
        #[cfg(scripts)]
        {
            let limits = &self.script_limits;
            limits.call.store(u64::from(call_ms) * 1_000_000, std::sync::atomic::Ordering::Relaxed);
            limits.frame.store(u64::from(frame_ms) * 1_000_000, std::sync::atomic::Ordering::Relaxed);
            limits.memory.store((memory_mb as usize).saturating_mul(1 << 20), std::sync::atomic::Ordering::Relaxed);
        }
        #[cfg(not(scripts))]
        let _ = frame_ms;
        true
    }

    /// A key (Ed25519, 32 bytes) whose signatures the host trusts, where it runs only
    /// signed scripts.
    pub fn trust_script_key(&self, key: [u8; 32]) {
        #[cfg(scripts)]
        self.trust.lock().unwrap_or_else(std::sync::PoisonError::into_inner).1.push(key);
        #[cfg(not(scripts))]
        let _ = key;
    }

    /// Whether the ScriptAsset at `script` may run, as the host said, or why not.
    #[cfg(scripts)]
    pub(crate) fn may_run(&self, script: u32) -> std::result::Result<(), &'static str> {
        let trust = self.trust.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        match trust.0 {
            SCRIPTS_OFF => Err("scripts are off (the host's choice)"),
            SCRIPTS_SIGNED => {
                let o = &self.objects[script as usize];
                let said = crate::script::signed(o.str(p::NAME).unwrap_or(""), o.str(p::CODE).unwrap_or(""));
                let signature = o.bytes(p::SIGNATURE).and_then(|s| ed25519_compact::Signature::from_slice(s).ok());
                let holds = |key: &[u8; 32]| signature.is_some_and(|s| ed25519_compact::PublicKey::new(*key).verify(&said, &s).is_ok());
                match (signature, trust.1.iter().any(holds)) {
                    (None, _) => Err("not signed, and the host runs only signed scripts"),
                    (_, false) => Err("not signed by a key the host trusts"),
                    _ => Ok(()),
                }
            }
            _ => Ok(()),
        }
    }

    pub fn load(bytes: &[u8]) -> Result<Arc<File>> {
        File::from_objects(format::read(bytes)?)
    }

    pub fn from_objects(#[cfg_attr(not(feature = "shaping"), allow(unused_mut))] mut objects: Vec<RawObject>) -> Result<Arc<File>> {
        let (children, root) = format::tree(&objects)?;
        let mut meshes = Ids::new();
        for (i, o) in objects.iter().enumerate() {
            if o.type_key == t::MESH_ASSET && o.parent().is_none() {
                let mesh = Mesh::parse(o.bytes(p::BYTES).unwrap_or(&[]));
                meshes.insert(i as u32, Arc::new(mesh.map_err(|e| Error(format!("{}: {e}", describe(&objects, i))))?));
            }
        }
        // (Where each ends: an artboard's objects are together, but for a file that mixes them.)
        let mut ends = vec![0; objects.len()];
        for (i, ab) in root.iter().enumerate() {
            ends[*ab as usize] = i + 1;
        }
        let mut artboards = Vec::new();
        for (i, o) in objects.iter().enumerate() {
            if o.type_key == t::ARTBOARD && o.parent().is_none() {
                artboards.push(build_artboard(&objects, &children, &root[..ends[i]], i as u32)?);
            }
        }
        // Nested artboards refer to artboards that may come later in the file.
        for i in 0..artboards.len() {
            artboards[i].nests = build_nests(&objects, &children, &artboards, &artboards[i])?;
        }
        // (Drawing, laying out and placing go down through nested artboards too: the
        // nesting a traversal meets is counted through them.)
        for (deep, ab) in deepest(&artboards).into_iter().zip(&artboards) {
            if deep > format::MAX_DEPTH {
                bail!("{} is nested deeper than {} levels, counting what its nested artboards hold", describe(&objects, ab.obj as usize), format::MAX_DEPTH);
            }
        }
        let veils = objects.iter().any(|o| o.uint(p::OPAQUE_TARGET) == Some(1) || o.uint(p::PROPERTY) == Some(p::OPAQUE_TARGET as u64));
        let weighs = objects.iter().any(|o| o.uint(p::BY).is_some_and(|by| by != 0) || o.uint(p::PROPERTY) == Some(p::BY as u64));
        // (An authoring build without scripting keeps a scene's scripts, and runs none: a
        // Bind's value goes on unconverted. A player without it refuses them.)
        #[cfg(not(any(scripts, feature = "json")))]
        if let Some(i) = objects.iter().position(|o| o.type_key == t::SCRIPT_ASSET || o.type_key == t::SCRIPT_INPUT) {
            refuse!("{}: scripts need a build of Zuri with scripting", describe(&objects, i));
        }
        #[cfg(any(scripts, feature = "json"))]
        let scripts = (objects.iter().enumerate().filter(|(_, o)| o.type_key == t::SCRIPT_ASSET))
            .map(|(i, o)| {
                #[cfg(scripts)]
                return crate::script::compile(o.str(p::CODE).unwrap_or(""))
                    .map(|code| (i as u32, code))
                    .map_err(|e| Error(format!("{}: {e}", describe(&objects, i))));
                #[cfg(not(scripts))]
                return {
                    let _ = o;
                    Ok((i as u32, Vec::new()))
                };
            })
            .collect::<Result<_>>()?;
        #[cfg(feature = "shaping")]
        let shapers = (objects.iter_mut().enumerate().filter(|(_, o)| o.type_key == t::FONT_ASSET))
            .filter_map(|(i, o)| {
                let bytes = o.props.iter_mut().find(|prop| prop.0 == p::BYTES)?;
                // (Its bytes in memory once, for both.)
                if let format::Value::Bytes(font) = &mut bytes.1 {
                    bytes.1 = format::Value::Shared(Arc::new(std::mem::take(font)));
                }
                let format::Value::Shared(font) = &bytes.1 else { return None };
                let font: Arc<dyn AsRef<[u8]> + Send + Sync> = crate::font::untracked(font).map_or_else(|| Arc::clone(font), Arc::new);
                Some((i as u32, harfrust::Font::new(font, 0)?))
            })
            .collect();
        Ok(Arc::new(File {
            #[cfg(feature = "shaping")]
            shapers,
            objects,
            artboards,
            images: Mutex::new(Ids::new()),
            image_gen: AtomicU32::new(0),
            meshes,
            veils,
            weighs,
            #[cfg(any(scripts, feature = "json"))]
            scripts,
            #[cfg(scripts)]
            trust: Mutex::new((SCRIPTS_SOURCE, Vec::new())),
            #[cfg(scripts)]
            script_limits: Arc::default(),
        }))
    }

    /// The font of FontAsset `asset`, to set text in; an empty one where it is none.
    #[cfg(feature = "text")]
    pub(crate) fn font(&self, asset: u32) -> crate::text::Source<'_> {
        crate::text::Source {
            bytes: self.objects.get(asset as usize).and_then(|o| o.bytes(p::BYTES)).unwrap_or(&[]),
            #[cfg(feature = "shaping")]
            shaper: self.shapers.get(&asset),
        }
    }

    /// File indices of root objects of type `ty` (assets, artboards).
    pub fn roots_of(&self, ty: u16) -> Vec<u32> {
        (0..self.objects.len() as u32).filter(|i| self.objects[*i as usize].type_key == ty && self.objects[*i as usize].parent().is_none()).collect()
    }

    /// The sound Event `event` plays when it is reported: (its AudioAsset, how loud, 0..1).
    pub fn event_sound(&self, event: u32) -> Option<(u32, f32)> {
        let e = self.objects.get(event as usize).filter(|e| e.type_key == t::EVENT_NODE)?;
        let asset = e.uint(p::ASSET).filter(|a| self.objects.get(*a as usize).is_some_and(|o| o.type_key == t::AUDIO_ASSET))?;
        Some((asset as u32, f(e, p::VOLUME).clamp(0.0, 1.0)))
    }

    /// How Event `event` plays its sound: how fast (0.25 to 4), whether over and over, and
    /// whether it stops it instead.
    pub fn event_sound_how(&self, event: u32) -> (f32, bool, bool) {
        let Some(e) = self.objects.get(event as usize).filter(|e| e.type_key == t::EVENT_NODE) else { return (1.0, false, false) };
        (f(e, p::PITCH).clamp(0.25, 4.0), u(e, p::LOOP) != 0, u(e, p::STOPS) != 0)
    }

    /// The address Event `event` asks the host to open when it is reported, and where
    /// (0 a new tab, 1 the same one, 2 the frame around, 3 the whole window). Only an
    /// address made of what an address may be made of: one with a space, a quote or
    /// anything else in it is none (a host hands it to a browser, some by a command line).
    pub fn event_url(&self, event: u32) -> Option<(&str, u32)> {
        let e = self.objects.get(event as usize).filter(|e| e.type_key == t::EVENT_NODE)?;
        let of_an_address = |b: u8| b.is_ascii_alphanumeric() || b"-._~:/?#[]@!$&()*+,;=%".contains(&b);
        let url = e.str(p::URL).filter(|url| !url.is_empty() && url.bytes().all(of_an_address))?;
        Some((url, e.uint(p::URL_TARGET).filter(|target| *target < 4).unwrap_or(0) as u32))
    }

    /// Give the runtime the decoded pixels of an ImageAsset (straight-alpha RGBA8).
    pub fn set_image(&self, asset: u32, w: u32, h: u32, rgba: &[u8]) -> Result<()> {
        if self.objects.get(asset as usize).map(|o| o.type_key) != Some(t::IMAGE_ASSET) {
            refuse!("object {asset} is not an ImageAsset");
        }
        if w == 0 || h == 0 || rgba.len() != (w as usize) * (h as usize) * 4 {
            refuse!("image pixels must be {w} x {h} x 4 bytes, got {}", rgba.len());
        }
        let mut px = rgba.to_vec();
        crate::raster::premultiply(&mut px);
        self.images.lock().unwrap_or_else(|e| e.into_inner()).insert(asset, Arc::new(Image { w, h, px }));
        self.image_gen.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
}

/// "Shape 'ball' (object 12)" for error messages.
pub fn describe(objects: &[RawObject], i: usize) -> String {
    let o = &objects[i];
    let ty = schema::type_def(o.type_key).map_or("object", |t| t.name);
    match o.str(p::NAME) {
        Some(n) => format!("{ty} '{n}' (object {i})"),
        None => format!("{ty} (object {i})"),
    }
}

fn f(o: &RawObject, key: u16) -> f32 {
    o.float(key).filter(|v| v.is_finite()).unwrap_or_else(|| schema::default(key))
}
fn u(o: &RawObject, key: u16) -> u32 {
    o.uint(key).map_or(schema::default(key) as u32, |v| v as u32)
}

/// The order an artboard's Constraints are worked out in (`Artboard::order`), and where
/// each node is in it. A node comes after its parent, always; after what its
/// Constraints follow, with the Paths of that (an outline may be what is followed);
/// after the bones its Skins bind it to; and after the `ik` chain that turns any of
/// those, or that turns its parent (or a bone that a chain has together with that
/// one, on upwards). Chains that turn one bone go in the order of the document. Where it goes round in a ring (two that follow each other, one that
/// follows what is inside it), the ring is cut at the one that was asked for first:
/// what it follows is placed reading it as it is before its Constraints. That is the
/// one the document has first, unless something before the ring follows another of it.
// ponytail: a node that cannot be placed yet (something above it is waiting on what
// asked for it) is walked up from again each time it is asked for, and every Constraint
// asks for each Path of what it follows: depth times asks, and followers times Paths,
// in a file made to do that. Remember what was asked if a real file is slow to load.
fn order(ab: &Artboard, objects: &[RawObject], children: &[Vec<u32>]) -> (Vec<u32>, Vec<u32>) {
    let (nodes, n) = (&ab.nodes, ab.nodes.len());
    // Per bone: the bone whose `ik` Constraint turns it (that bone itself, and its parent
    // bones; of several, the last in the document); whether one chain has both it and
    // its parent; and, for a bone whose chain turns a bone that a chain before it in the
    // document turns too, that chain's bone.
    // ponytail: one chain before it is remembered. Three chains that overlap in different
    // bones may leave two of them out of the document's order when something asks for
    // the last one early; keep a list a bone if a rig does that.
    let (mut solved, mut linked, mut before) = (vec![NONE; n], vec![false; n], vec![NONE; n]);
    for node in nodes.iter().filter(|node| node.ty == t::CONSTRAINT) {
        let o = &objects[node.obj as usize];
        let (mut up, mut below) = (node.parent, NONE);
        for _ in 0..if u(o, p::CONSTRAIN) == 6 { u(o, p::BONES) } else { 0 } {
            if up == NONE || nodes[up as usize].ty != t::BONE {
                break;
            }
            if solved[up as usize] != NONE && solved[up as usize] != node.parent {
                before[node.parent as usize] = solved[up as usize];
            }
            solved[up as usize] = node.parent;
            if below != NONE {
                linked[below as usize] = true;
            }
            (below, up) = (up, nodes[up as usize].parent);
        }
    }
    // What turns `x`: its chain, and those of the bones a chain has it with, on upwards.
    let turns = |mut x: u32, wants: &mut Vec<u32>| loop {
        wants.push(solved[x as usize]);
        if !linked[x as usize] {
            break;
        }
        x = nodes[x as usize].parent;
    };
    // 0: not placed yet; 1: open, waiting on what it follows; 2: placed; 3: waiting on its parent.
    let (mut state, mut order, mut rank, mut stack, mut wants) = (vec![0u8; n], Vec::new(), vec![0; n], Vec::new(), Vec::new());
    for root in 0..n as u32 {
        stack.push(root);
        while let Some(&i) = stack.last() {
            let (at, parent) = (i as usize, nodes[i as usize].parent);
            match (state[at], if parent == NONE { 2 } else { state[parent as usize] }) {
                (0, 0) => {
                    state[at] = 3;
                    stack.push(parent);
                    continue;
                }
                (0 | 3, 2) => {
                    state[at] = 1;
                    // After the chain before its own; and after what turns its parent: not
                    // for a bone that a chain has with its parent (that chain waits on
                    // this bone, or is another arm's).
                    wants.push(before[at]);
                    if parent != NONE && !linked[at] {
                        turns(parent, &mut wants);
                    }
                    // After what its Constraints follow and the bones of its Skins, and what turns those.
                    for &k in &children[nodes[at].obj as usize] {
                        let o = &objects[k as usize];
                        let follows = o.type_key == t::CONSTRAINT;
                        let Some(&target) = o.uint(p::TARGET).and_then(|target| ab.local.get(&(target as u32))) else { continue };
                        if follows || o.type_key == t::SKIN {
                            // (And after the Paths of what is followed: an outline may be what is read.)
                            for &g in &nodes[target as usize].children {
                                if follows && nodes[g as usize].ty == t::PATH {
                                    wants.push(g);
                                }
                            }
                            wants.push(target);
                            turns(target, &mut wants);
                        }
                    }
                    for d in wants.drain(..) {
                        if d != NONE && state[d as usize] == 0 {
                            stack.push(d);
                        }
                    }
                    continue;
                }
                (1, _) => {
                    (state[at], rank[at]) = (2, order.len() as u32);
                    order.push(i);
                }
                // Placed by now; or not to be placed yet: at its own turn, then.
                (2, _) => {}
                _ => state[at] = 0,
            }
            stack.pop();
        }
    }
    (order, rank)
}

fn build_artboard(objects: &[RawObject], children: &[Vec<u32>], root: &[u32], ab: u32) -> Result<Artboard> {
    let o = |i: u32| &objects[i as usize];
    let kids = |i: u32, ty: u16| children[i as usize].iter().copied().filter(move |c| objects[*c as usize].type_key == ty);
    let mut out = Artboard {
        obj: ab,
        name: o(ab).str(p::NAME).unwrap_or("").to_string(),
        nodes: Vec::new(),
        local: Ids::new(),
        anims: Vec::new(),
        machines: Vec::new(),
        vm: Vec::new(),
        binds: Vec::new(),
        #[cfg(any(scripts, feature = "json"))]
        uses: Vec::new(),
        #[cfg(any(scripts, feature = "json"))]
        scripted: Vec::new(),
        #[cfg(any(scripts, feature = "json"))]
        effects: Vec::new(),
        events: kids(ab, t::EVENT_NODE).filter_map(|e| o(e).str(p::NAME)).map(String::from).collect(),
        nests: Vec::new(),
        order: Vec::new(),
        rank: Vec::new(),
        skins: Vec::new(),
        bent: Vec::new(),
        layouts: Vec::new(),
        joysticks: Vec::new(),
        steered: Vec::new(),
        focus: Vec::new(),
        rules: Vec::new(),
        ruled: Vec::new(),
    };

    // A font's other axes: four-letter tags, each with a number. (Only where text is set:
    // a player without text has no use for them.)
    #[cfg(feature = "text")]
    for i in (ab..root.len() as u32).filter(|i| root[*i as usize] == ab) {
        if let Some(axes) = o(i).str(p::AXES) {
            let words: Vec<&str> = axes.split_whitespace().collect();
            let tagged = |pair: &[&str]| pair[0].len() == 4 && pair[0].bytes().all(|b| b.is_ascii_graphic()) && pair[1].parse::<f32>().is_ok();
            if !words.len().is_multiple_of(2) || !words.chunks(2).all(tagged) {
                bail!("{}: `axes` takes tags of four letters, each with a number (`opsz 14 slnt -10`)", describe(objects, i as usize));
            }
        }
    }

    // Scene nodes: file order guarantees parents come first.
    for i in ab..root.len() as u32 {
        if root[i as usize] != ab || !schema::is_scene(o(i).type_key) {
            continue;
        }
        let parent = match o(i).parent() {
            None => NONE,
            Some(par) => match out.local.get(&(par as u32)) {
                Some(l) => *l,
                None => continue, // under an object this runtime does not know
            },
        };
        let idx = out.nodes.len() as u32;
        if parent != NONE {
            out.nodes[parent as usize].children.push(idx);
            if schema::is_drawable(o(i).type_key) {
                out.nodes[parent as usize].draws.push(idx);
            }
        }
        out.local.insert(i, idx);
        if o(i).type_key == t::CONSTRAINT && o(i).uint(p::CONSTRAIN) == Some(6) && out.nodes[parent as usize].ty != t::BONE {
            bail!("{}: an `ik` Constraint goes inside the Bone whose far end should reach the target", describe(objects, i as usize));
        }
        out.nodes.push(NodeDef { ty: o(i).type_key, obj: i, parent, children: Vec::new(), draws: Vec::new() });
    }

    if out.nodes.iter().any(|n| n.ty == t::CONSTRAINT) {
        (out.order, out.rank) = order(&out, objects, children);
    }
    out.layouts = (0..out.nodes.len() as u32).filter(|n| out.nodes[*n as usize].ty == t::LAYOUT).collect();
    // (Its first Focus, as Rive takes a node's first FocusData.)
    for (n, node) in out.nodes.iter().enumerate() {
        if let Some(focus) = kids(node.obj, t::FOCUS).next() {
            out.focus.push((n as u32, u(o(focus), p::CAN_FOCUS) != 0, u(o(focus), p::TRAVERSE) != 0, u(o(focus), p::EDGE)));
        }
    }
    out.bent = (0..out.nodes.len() as u32).filter(|n| o(out.nodes[*n as usize].obj).uint(p::FOLLOW).is_some()).collect();
    // (Parents come first: a node's nearest rule-holder is itself, or its parent's.)
    for n in 0..out.nodes.len() {
        let held = out.rules.len();
        for &dt in &children[out.nodes[n].obj as usize] {
            if o(dt).type_key == t::DRAW_TARGET {
                let target = o(dt).uint(p::TARGET).and_then(|obj| out.local.get(&(obj as u32)).copied());
                out.rules.push((n as u32, target.unwrap_or(NONE), u(o(dt), p::PLACE) == 0));
            }
        }
        let up = out.ruled.get(out.nodes[n].parent as usize).copied().unwrap_or(NONE);
        out.ruled.push(if out.rules.len() > held { n as u32 } else { up });
    }

    // Skins: each binds a Path to a Bone. No weights = the bone holds every point alike.
    for (path, node) in out.nodes.iter().enumerate().filter(|(_, n)| n.ty == t::PATH) {
        let mut count = None;
        for skin in kids(node.obj, t::SKIN) {
            let points = *count.get_or_insert_with(|| {
                let mut d = parse_svg_path(o(node.obj).str(p::D).unwrap_or("")).unwrap_or_default();
                d.iter_mut().map(|el| el.points().into_iter().flatten().count()).sum::<usize>()
            });
            let held = |w: &Vec<f32>| w.len() == points && w.iter().all(|w| (0.0..=1.0).contains(w));
            let Some(weights) = o(skin).str(p::WEIGHTS).map_or(Some(Vec::new()), |text| geom::numbers(text).filter(held)) else {
                bail!(
                    "{}: `weights` takes one number from 0 to 1 per point of the Path, which has {points} (a curve counts three)",
                    describe(objects, skin as usize)
                );
            };
            let bind = match o(skin).str(p::BIND_POSE).map(geom::numbers) {
                None => None,
                Some(Some(m)) if m.len() == 6 && m.iter().all(|v| v.is_finite()) => Some(Mat { a: m[0], b: m[1], c: m[2], d: m[3], tx: m[4], ty: m[5] }),
                Some(_) => bail!("{}: `bind` takes six numbers (a b c d tx ty)", describe(objects, skin as usize)),
            };
            // A Skin without a `target` is not bound yet, like a Constraint without one.
            if let Some(&bone) = o(skin).uint(p::TARGET).and_then(|b| out.local.get(&(b as u32))) {
                out.skins.push(Skin { path: path as u32, bone, weights, bind });
            }
        }
    }

    // View-model properties (state machines and binds refer to them by slot).
    let mut slot_of = Ids::new();
    for vm in kids(ab, t::VIEW_MODEL) {
        for pr in kids(vm, t::PROPERTY_NODE) {
            slot_of.insert(pr, out.vm.len());
            let (ty, mut num, text) = (u(o(pr), p::VALUE_TYPE), f(o(pr), p::VALUE), o(pr).str(p::TEXT_VALUE));
            // Only an enum has Options, and it starts on one of them: by name or by position.
            let mut options: Vec<Arc<str>> = Vec::new();
            if ty == 5 {
                options = kids(pr, t::OPTION).map(|opt| o(opt).str(p::NAME).unwrap_or("").into()).collect();
                num = text.map_or(num, |name| options.iter().position(|opt| &**opt == name).map_or(-1.0, |i| i as f32));
                if !(num.fract() == 0.0 && num >= 0.0 && (num as usize) < options.len()) {
                    bail!("{}: an enum's value must be one of its Options, by name or by position", describe(objects, pr as usize));
                }
            }
            out.vm.push(VmProp {
                obj: pr,
                name: o(pr).str(p::NAME).unwrap_or("").to_string(),
                ty,
                num,
                color: o(pr).color(p::COLOR_VALUE).unwrap_or(schema::DEFAULT_COLOR),
                text: text.unwrap_or("").into(),
                options,
            });
        }
    }
    let slot = |owner: u32, key: u16| -> Result<Option<usize>> {
        match o(owner).uint(key) {
            None => Ok(None),
            Some(r) => match slot_of.get(&(r as u32)) {
                Some(s) => Ok(Some(*s)),
                None => {
                    // The player build has no property names: it gives the key.
                    #[cfg(feature = "json")]
                    let what = schema::prop(key).map_or("?", |p| p.name);
                    #[cfg(not(feature = "json"))]
                    let what = key;
                    bail!("{}: '{what}' must refer to a view-model Property", describe(objects, owner as usize))
                }
            },
        }
    };
    // The ScriptInputs of `owner` (a Bind or a Condition), whose script (`scripted`) calls the
    // `methods`, which a field of that name would hide.
    #[cfg(any(scripts, feature = "json"))]
    let inputs_of = |owner: u32, scripted: bool, methods: &[&str], vm: &[VmProp]| -> Result<Vec<ScriptInput>> {
        let mut inputs: Vec<ScriptInput> = Vec::new();
        for input in kids(owner, t::SCRIPT_INPUT) {
            let name = o(input).str(p::NAME).unwrap_or("");
            if !scripted {
                bail!(
                    "{}: a ScriptInput is for a Bind, a Condition, an Action, a Key, a Transition or a ScriptedNode with a script",
                    describe(objects, input as usize)
                );
            }
            if name.is_empty() || methods.contains(&name) || inputs.iter().any(|seen| &*seen.name == name) {
                bail!("{}: a ScriptInput has a name of its own, not a method's ({})", describe(objects, input as usize), methods.join(", "));
            }
            let (color, text, source) = (o(input).color(p::COLOR_VALUE), o(input).str(p::TEXT_VALUE).map(Arc::from), slot(input, p::SOURCE)?);
            // ponytail: a trigger's input, which would call the script's method of its name,
            // when one is needed.
            let given = [o(input).get(p::VALUE).is_some(), color.is_some(), text.is_some(), source.is_some()];
            if source.is_some_and(|at| vm[at].ty == 2) || given.into_iter().filter(|given| *given).count() > 1 {
                bail!("{}: a ScriptInput is one value of its own or a Property's (`source`, not a trigger)", describe(objects, input as usize));
            }
            inputs.push(ScriptInput { name: name.into(), slot: source, num: f(o(input), p::VALUE), color, text });
        }
        Ok(inputs)
    };

    let mut anim_of = Ids::new();
    // (What else runs a script: Keys, Conditions, Actions and Transitions, in the order they come.)
    #[cfg(any(scripts, feature = "json"))]
    let uses = std::cell::RefCell::new(Vec::<ScriptUse>::new());
    // A ScriptedNode's script: what it draws; and a ScriptedPathEffect's: what its Fill's or
    // Stroke's outline is (one to a paint).
    #[cfg(any(scripts, feature = "json"))]
    {
        let scripted = |node: &&NodeDef| matches!(node.ty, t::SCRIPTED_NODE | t::SCRIPTED_PATH_EFFECT | t::SCRIPTED_LAYOUT);
        let drawing: Vec<(u32, u32, u16)> =
            out.nodes.iter().enumerate().filter(|(_, node)| scripted(node)).map(|(n, node)| (n as u32, node.obj, node.ty)).collect();
        for (n, obj, ty) in drawing {
            let Some(script) = o(obj).uint(p::SCRIPT).filter(|r| objects.get(*r as usize).is_some_and(|s| s.type_key == t::SCRIPT_ASSET)) else {
                bail!("{}: its 'script' names a ScriptAsset", describe(objects, obj as usize));
            };
            let methods: &[&str] = match ty {
                t::SCRIPTED_NODE => &["init", "advance", "draw", "update"],
                t::SCRIPTED_LAYOUT => &["init", "advance", "draw", "update", "measure", "resize"],
                _ => &["init", "update"],
            };
            let inputs = inputs_of(obj, true, methods, &out.vm)?;
            let mut uses = uses.borrow_mut();
            uses.push(ScriptUse { script: script as u32, inputs });
            if ty != t::SCRIPTED_PATH_EFFECT {
                out.scripted.push((n, uses.len() - 1));
                continue;
            }
            let paint = out.nodes[n as usize].parent;
            if out.effects.iter().any(|e| e.0 == paint) {
                bail!("{}: a Fill or Stroke has one ScriptedPathEffect", describe(objects, obj as usize));
            }
            out.effects.push((paint, uses.len() - 1));
        }
    }
    // An eased by a script (interp 6): its `transform(t)`, its use's place in `ease[0]`. (A
    // player that runs none eases it at a constant rate.)
    #[allow(unused_mut)]
    let eased = |owner: u32, interp: u32, mut ease: [f32; 4]| -> Result<(u32, [f32; 4])> {
        #[cfg(any(scripts, feature = "json"))]
        {
            // (One with no script is no other way 6 either: see below.)
            let Some(r) = o(owner).uint(p::SCRIPT) else { return inputs_of(owner, false, &[], &out.vm).map(|_| (if interp >= 6 { 0 } else { interp }, ease)) };
            if objects.get(r as usize).is_none_or(|s| s.type_key != t::SCRIPT_ASSET) {
                bail!("{}: a 'script' that eases names a ScriptAsset", describe(objects, owner as usize));
            }
            let inputs = inputs_of(owner, true, &["init", "transform", "update"], &out.vm)?;
            let mut uses = uses.borrow_mut();
            uses.push(ScriptUse { script: r as u32, inputs });
            ease = [(uses.len() - 1) as f32, 0.0, 0.0, 0.0];
        }
        // (And no other way is 6, as a file not made by the compiler may say: at a constant rate.)
        Ok((
            if o(owner).get(p::SCRIPT).is_some() {
                6
            } else if interp >= 6 {
                0
            } else {
                interp
            },
            ease,
        ))
    };
    for a in kids(ab, t::ANIMATION) {
        let mut tracks = Vec::new();
        for tr in kids(a, t::TRACK) {
            let (Some(target), Some(def)) = (o(tr).uint(p::TARGET), o(tr).uint(p::PROPERTY).and_then(|k| schema::prop(k as u16))) else { continue };
            let (node, slot) = match (out.local.get(&(target as u32)), slot_of.get(&(target as u32))) {
                (Some(&node), _) => (node, NONE),
                (None, Some(&slot)) => (NONE, slot as u32),
                _ => bail!("{}: track target is not a drawable object or a Property of this artboard", describe(objects, a as usize)),
            };
            let mut order: Vec<(f32, u32)> = kids(tr, t::KEY).map(|k| (f(o(k), p::FRAME), k)).collect();
            sort_keyed(&mut order);
            let mut keys = Vec::new();
            for (frame, k) in order {
                let ko = o(k);
                // (A Property's key is of its kind: a color's a color, a string's a string.)
                let kind = match out.vm.get(slot as usize).map(|v| v.ty) {
                    Some(3) => Kind::Color,
                    Some(4) => Kind::Str,
                    _ => def.kind,
                };
                let val = match kind {
                    Kind::Float => PVal::F(f(ko, p::VALUE)),
                    Kind::Color => PVal::C(ko.color(p::COLOR_VALUE).unwrap_or(schema::DEFAULT_COLOR)),
                    Kind::Str if def.key == p::D => PVal::P(Arc::new(
                        parse_svg_path(ko.str(p::TEXT_VALUE).unwrap_or("")).map_err(|e| Error(format!("{}: {e}", describe(objects, k as usize))))?,
                    )),
                    Kind::Str => PVal::S(ko.str(p::TEXT_VALUE).unwrap_or("").into()),
                    _ => PVal::U(f(ko, p::VALUE).max(0.0) as u32),
                };
                let interp = u(ko, p::INTERP);
                let ease = if interp >= 3 {
                    crate::instance::elastic_key(f(ko, p::AMPLITUDE), f(ko, p::PERIOD), interp - 3)
                } else {
                    [f(ko, p::EASE_X1), f(ko, p::EASE_Y1), f(ko, p::EASE_X2), f(ko, p::EASE_Y2)]
                };
                let (interp, ease) = eased(k, interp, ease)?;
                keys.push(Key { frame, val, interp, ease });
            }
            tracks.push(Track { node, prop: def.key, keys, slot });
        }
        // (A Cue fires a trigger, as an Action's `fire` does: no other Property.)
        let mut cues = Vec::new();
        for c in kids(a, t::CUE) {
            let fires = slot(c, p::INPUT)?;
            if fires.is_some_and(|s| out.vm[s].ty != 2) {
                bail!("{}: a Cue's `input` is a trigger Property", describe(objects, c as usize));
            }
            cues.push((f(o(c), p::FRAME), o(c).uint(p::EMIT).map_or(NONE, |e| e as u32), fires.map_or(NONE, |s| s as u32)));
        }
        anim_of.insert(a, out.anims.len());
        out.anims.push(Anim {
            name: o(a).str(p::NAME).unwrap_or("").to_string(),
            fps: f(o(a), p::FPS).max(1e-3),
            duration: f(o(a), p::DURATION).max(0.0),
            looping: u(o(a), p::LOOP),
            speed: f(o(a), p::SPEED),
            quantize: u(o(a), p::QUANTIZE) != 0,
            tracks,
            cues,
        });
    }
    let anim = |owner: u32, key: u16| o(owner).uint(key).and_then(|r| anim_of.get(&(r as u32)).copied());
    for (n, node) in out.nodes.iter().enumerate().filter(|(_, node)| node.ty == t::JOYSTICK) {
        // (An object of this artboard, or the handle follows nothing.)
        let source = o(node.obj).uint(p::HANDLE_SOURCE).and_then(|r| out.local.get(&(r as u32))).copied();
        out.steered.extend(source.map(|source| (n as u32, source)));
        // What the handle follows, and everything that is in, and what the Joystick is in (which
        // carries its box): moved by what the handle poses, it would chase itself too.
        let mut carried = Vec::new();
        for mut up in [source.map(|source| out.nodes[source as usize].parent), source.map(|_| node.parent)] {
            while let Some(at) = up.filter(|at| (*at as usize) < out.nodes.len()) {
                carried.push(at);
                up = Some(out.nodes[at as usize].parent);
            }
        }
        for (handle, key) in [(p::HANDLE_X, p::X_ANIMATION), (p::HANDLE_Y, p::Y_ANIMATION)] {
            let Some(a) = anim(node.obj, key) else { continue };
            // A handle moved by what a handle poses would chase itself from frame to frame.
            if out.anims[a].tracks.iter().any(|tr| out.nodes.get(tr.node as usize).is_some_and(|node| node.ty == t::JOYSTICK)) {
                bail!("{}: the animation a Joystick scrubs cannot move a Joystick's handle", describe(objects, node.obj as usize));
            }
            // (Where the object is, is its own `x` / `y`; of what it is in, the turn, the size and a Bone's length too.)
            let moves = |tr: &Track| match tr.prop {
                p::X | p::Y => Some(tr.node) == source || carried.contains(&tr.node),
                p::ROTATION | p::SCALE_X | p::SCALE_Y | p::LENGTH => carried.contains(&tr.node),
                _ => false,
            };
            if out.anims[a].tracks.iter().any(moves) {
                bail!(
                    "{}: the animation a Joystick scrubs cannot move what its handle follows (its 'handleSource', or what that is in) nor what the Joystick is in",
                    describe(objects, node.obj as usize)
                );
            }
            out.joysticks.push((n as u32, handle, a));
        }
    }
    // The changes an object makes when it fires: its own `input` / `action` (a Listener's), then its Action children.
    let acts = |owner: u32| -> Result<Vec<Act>> {
        let mut list = Vec::new();
        for a in std::iter::once(owner).chain(children[owner as usize].iter().copied()) {
            // (Its Event, reported as an act of its own (4): the owner's, then its Emits', in order.)
            let ty = objects[a as usize].type_key;
            if a == owner || ty == t::EMIT_NODE {
                list.extend(o(a).uint(p::EMIT).map(|e| Act { slot: e as usize, action: 4, value: 0.0, pad: (0, 0) }));
            }
            if a != owner && ty != t::ACTION_NODE {
                continue;
            }
            // An Action by a script (5): its `performAction()`, and nothing else. (A player
            // that runs none passes it by.)
            if a != owner && o(a).get(p::SCRIPT).is_some() {
                #[cfg(any(scripts, feature = "json"))]
                {
                    let script = o(a).uint(p::SCRIPT).filter(|r| objects.get(*r as usize).is_some_and(|s| s.type_key == t::SCRIPT_ASSET));
                    let other =
                        [p::INPUT, p::ACTION, p::VALUE, p::COLOR_VALUE, p::TEXT_VALUE, p::PAD_VALUE, p::PAD_INDEX].iter().any(|k| o(a).get(*k).is_some());
                    let Some(script) = script.filter(|_| !other) else {
                        bail!(
                            "{}: an Action's 'script' names a ScriptAsset, and it does nothing else (no 'input', 'action', value or pad)",
                            describe(objects, a as usize)
                        );
                    };
                    let inputs = inputs_of(a, true, &["init", "performAction", "update"], &out.vm)?;
                    let mut uses = uses.borrow_mut();
                    uses.push(ScriptUse { script: script as u32, inputs });
                    list.push(Act { slot: uses.len() - 1, action: 5, value: 0.0, pad: (0, 0) });
                }
                continue;
            }
            #[cfg(any(scripts, feature = "json"))]
            if a != owner {
                inputs_of(a, false, &[], &out.vm)?;
            }
            let Some(slot) = slot(a, p::INPUT)? else {
                if a == owner {
                    // (A gamepad's value is for what it sets: with no `input`, none.)
                    if u(o(a), p::PAD_VALUE) != 0 || u(o(a), p::PAD_INDEX) != 0 {
                        bail!("{}: 'padValue' and 'padIndex' are for what has an 'input'", describe(objects, a as usize));
                    }
                    continue; // the Listener or Transition itself: its own `input` is optional
                }
                bail!("{}: an Action needs an 'input'", describe(objects, a as usize));
            };
            let action = u(o(a), p::ACTION);
            // `fire` is for triggers; set, toggle and add are for numbers, bools and enums.
            let ty = out.vm[slot].ty;
            // (And no action past `add`: 4 is an Event's, above.)
            if (action == 2) != (ty == 2) || matches!(ty, 3 | 4) || action > 3 {
                bail!("{}: 'action' cannot be applied to a Property of that type", describe(objects, a as usize));
            }
            // (A gamepad's value for a `set` or an `add`; an index only for what it reads.)
            let pad = (u(o(a), p::PAD_VALUE), u(o(a), p::PAD_INDEX));
            if pad.0 != 0 && !matches!(action, 0 | 3) || pad.1 != 0 && !matches!(pad.0, 1..=3) {
                bail!("{}: 'padValue' is for a `set` or `add`, 'padIndex' for a padValue of pressed, button or axis", describe(objects, a as usize));
            }
            list.push(Act { slot, action, value: f(o(a), p::VALUE), pad });
        }
        Ok(list)
    };

    for m in kids(ab, t::STATE_MACHINE) {
        let mut layers = Vec::new();
        for l in kids(m, t::LAYER) {
            let state_objs: Vec<u32> = kids(l, t::STATE).collect();
            let mut states = Vec::new();
            for &s in &state_objs {
                let mut transitions = Vec::new();
                for tr in kids(s, t::TRANSITION) {
                    let to = o(tr).uint(p::TO).and_then(|r| state_objs.iter().position(|x| *x as u64 == r));
                    let Some(to) = to else { bail!("{}: a Transition's 'to' must name a State in the same Layer", describe(objects, s as usize)) };
                    let mut conds = Vec::new();
                    for c in kids(tr, t::CONDITION) {
                        // On the focus (kind 5, its node where a Property's slot would be): an
                        // object with a Focus, the same or not.
                        if let Some(r) = o(c).uint(p::FOCUSED) {
                            let node = out.local.get(&(r as u32)).copied().filter(|n| out.focus.iter().any(|f| f.0 == *n));
                            let compares = [p::INPUT, p::WITH, p::VALUE, p::COLOR_VALUE, p::TEXT_VALUE, p::SCRIPT].iter().any(|k| o(c).get(*k).is_some());
                            let (Some(node), false, op @ 0..=1) = (node, compares, u(o(c), p::OP)) else {
                                bail!("{}: a Condition on the focus names an object of this artboard with a Focus ('focused'), compares nothing else (no 'input', value or 'with'), and is `eq` or `ne`", describe(objects, s as usize));
                            };
                            conds.push(Cond { kind: 5, slot: node as usize, op, ..Default::default() });
                            continue;
                        }
                        // By a script (kind 6): what its `evaluate()` says, and nothing else. (A
                        // player that runs none takes it as it is: it never holds.)
                        if o(c).get(p::SCRIPT).is_some() {
                            #[allow(unused_mut)]
                            let mut cond = Cond { kind: 6, ..Default::default() };
                            #[cfg(any(scripts, feature = "json"))]
                            {
                                let script = o(c).uint(p::SCRIPT).filter(|r| objects.get(*r as usize).is_some_and(|s| s.type_key == t::SCRIPT_ASSET));
                                let compares = [p::INPUT, p::WITH, p::VALUE, p::COLOR_VALUE, p::TEXT_VALUE, p::OP].iter().any(|k| o(c).get(*k).is_some());
                                let Some(script) = script.filter(|_| !compares) else {
                                    bail!(
                                        "{}: a Condition's 'script' names a ScriptAsset, and it compares nothing else (no 'input', 'op', value or 'with')",
                                        describe(objects, c as usize)
                                    );
                                };
                                let inputs = inputs_of(c, true, &["init", "evaluate", "update"], &out.vm)?;
                                let mut uses = uses.borrow_mut();
                                uses.push(ScriptUse { script: script as u32, inputs });
                                cond.slot = uses.len() - 1;
                            }
                            conds.push(cond);
                            continue;
                        }
                        #[cfg(any(scripts, feature = "json"))]
                        inputs_of(c, false, &[], &out.vm)?;
                        let Some(input) = slot(c, p::INPUT)? else { bail!("{}: a Condition needs an 'input'", describe(objects, s as usize)) };
                        let with = slot(c, p::WITH)?;
                        // (`with` is a number, a bool or an enum, as ever, or a string or a color
                        // for one of its kind.)
                        let ty = out.vm[input].ty;
                        if with.is_some_and(|w| !matches!(out.vm[w].ty, 0 | 1 | 5) && !(matches!(ty, 3 | 4) && out.vm[w].ty == ty)) {
                            bail!(
                                "{}: a Condition's 'with' must be a number, bool or enum Property, or one of its input's kind (a string, a color)",
                                describe(objects, s as usize)
                            );
                        }
                        // (Its value, where it has one, is of its input's kind.)
                        let has = |key| o(c).get(key).is_some();
                        if has(p::COLOR_VALUE) && ty != 3 || has(p::TEXT_VALUE) && ty != 4 {
                            bail!(
                                "{}: a Condition's value must be of its input's kind (a #color for a color, a string for a string: one that begins with # is spelled textValue)",
                                describe(objects, s as usize)
                            );
                        }
                        // A string or a color is compared as one where the Condition says so: a
                        // `textValue`, a `colorValue`, a `with` of its kind. Else numbers, as
                        // files made before 2026-12-02 have it (a number `value`, or none).
                        let said = with.map_or(has(p::TEXT_VALUE) || has(p::COLOR_VALUE), |w| out.vm[w].ty == ty);
                        let kind = if matches!(ty, 3 | 4) && said { ty } else { 0 };
                        conds.push(Cond {
                            kind,
                            slot: input,
                            op: u(o(c), p::OP),
                            value: f(o(c), p::VALUE),
                            color: o(c).color(p::COLOR_VALUE).unwrap_or(schema::DEFAULT_COLOR),
                            text: o(c).str(p::TEXT_VALUE).unwrap_or("").into(),
                            with,
                        });
                    }
                    let (interp, ease) =
                        eased(tr, u(o(tr), p::INTERP), [f(o(tr), p::EASE_X1), f(o(tr), p::EASE_Y1), f(o(tr), p::EASE_X2), f(o(tr), p::EASE_Y2)])?;
                    transitions.push(Transition {
                        to,
                        blend: f(o(tr), p::BLEND).max(0.0),
                        exit_time: f(o(tr), p::EXIT_TIME),
                        conds,
                        interp,
                        ease,
                        pause: u(o(tr), p::PAUSE) != 0,
                        chance: f(o(tr), p::CHANCE),
                        acts: acts(tr)?
                            .into_iter()
                            .map(|a| if a.pad.0 != 0 { Err(()) } else { Ok(a) })
                            .collect::<std::result::Result<_, _>>()
                            .or_else(|_| bail!("{}: 'padValue' is for a `gamepad` Listener's Actions", describe(objects, tr as usize)))?,
                    });
                }
                let kind = u(o(s), p::KIND);
                let mut blend = Vec::new();
                for b in kids(s, t::BLEND_ANIMATION) {
                    blend.extend(anim(b, p::ANIMATION_REF).map(|a| Ok((a, f(o(b), p::VALUE), slot(b, p::INPUT)?))).transpose()?);
                }
                if kind == 4 {
                    let mut order: Vec<(f32, u32)> = blend.iter().enumerate().map(|(i, b)| (b.1, i as u32)).collect();
                    sort_keyed(&mut order);
                    blend = order.iter().map(|(_, i)| blend[*i as usize]).collect();
                }
                states.push(State {
                    obj: s,
                    kind,
                    anim: anim(s, p::ANIMATION_REF),
                    speed: f(o(s), p::SPEED),
                    input: slot(s, p::INPUT)?,
                    blend,
                    stack: u(o(s), p::STACK),
                    transitions,
                });
            }
            let entry = states.iter().position(|s| s.kind == 1).unwrap_or(0);
            let any = (0..states.len()).filter(|i| states[*i].kind == 2).collect();
            layers.push(Layer { states, entry, any });
        }
        let mut listeners = Vec::new();
        for l in kids(m, t::LISTENER) {
            let target = match o(l).uint(p::TARGET) {
                None => None,
                Some(r) => match out.local.get(&(r as u32)) {
                    Some(n) => Some(*n),
                    None => bail!("{}: 'target' must be a drawable object of this artboard", describe(objects, l as usize)),
                },
            };
            let (event, key) = (u(o(l), p::EVENT), o(l).str(p::KEY_NAME));
            // (An `event` Listener hears what its target, a NestedArtboard, or this artboard reports.)
            let nested = target.is_some_and(|n| out.nodes[n as usize].ty == t::NESTED_ARTBOARD);
            // (The Event it hears: of what its NestedArtboard plays, or of this artboard.)
            let from = match target {
                _ if event != EVENT_EVENT => None,
                Some(n) if nested => o(out.nodes[n as usize].obj).uint(p::ARTBOARD_REF).map(|r| r as u32),
                _ => Some(ab),
            };
            // (None where it names none: not the first Event of no name.)
            let hears = from.zip(o(l).str(p::HEARS)).and_then(|(from, name)| kids(from, t::EVENT_NODE).find(|e| o(*e).str(p::NAME) == Some(name)));
            if if event == EVENT_EVENT { !(target.is_none() || nested) || hears.is_none() } else { nested } {
                bail!(
                    "{}: an `event` Listener needs 'hears', the name of an Event of what its 'target' (a NestedArtboard) plays or, with none, of this artboard; no other Listener targets a NestedArtboard",
                    describe(objects, l as usize)
                );
            }
            let watch = slot(l, p::WITH)?.filter(|_| event == EVENT_CHANGE);
            if event == EVENT_CHANGE && watch.is_none() {
                bail!("{}: a `change` Listener needs 'with': the Property to watch", describe(objects, l as usize));
            }
            // A key Listener hears the whole artboard's keys, or, with a `target`, those while the
            // focus is in it; only it has a `key`.
            let keyed = matches!(event, EVENT_KEY_DOWN | EVENT_KEY_UP);
            if if keyed { key == Some("") } else { key.is_some() } {
                bail!("{}: 'key' (not empty) is for a keyDown or keyUp Listener", describe(objects, l as usize));
            }
            // What hears the focus, or is given it, has a Focus.
            let focus = u(o(l), p::FOCUS_MOVE);
            let focusable = target.and_then(|n| out.focus.iter().find(|f| f.0 == n)).map(|f| f.1);
            // (A gamepad Listener hears what comes while the focus is in its target, as Rive's: it
            // has one.)
            if (keyed && target.is_some() || matches!(event, EVENT_FOCUS | EVENT_BLUR | EVENT_GAMEPAD)) && focusable.is_none()
                || focus == FOCUS_TARGET && focusable != Some(true)
            {
                bail!(
                    "{}: this Listener's 'target' needs a Focus (a key, `gamepad`, `focus` or `blur` Listener), one that can have focus (`focus: target`)",
                    describe(objects, l as usize)
                );
            }
            // ponytail: Rive lets one move the focus as it hears it move (it defers the move to
            // after the frame); refused until a file needs it.
            if matches!(event, EVENT_FOCUS | EVENT_BLUR) && focus != 0 {
                bail!("{}: a `focus` or `blur` Listener does not move the focus itself ('focus')", describe(objects, l as usize));
            }
            // What it moves to the pointer: an object of this artboard, for a Listener that hears the pointer.
            let align = match o(l).uint(p::ALIGN_TARGET) {
                None if u(o(l), p::PRESERVE_OFFSET) != 0 => {
                    bail!("{}: 'preserveOffset' is for a Listener with 'alignTarget'", describe(objects, l as usize))
                }
                None => None,
                Some(_) if keyed || matches!(event, EVENT_CHANGE | EVENT_FOCUS | EVENT_BLUR | EVENT_EVENT | EVENT_GAMEPAD) => {
                    bail!("{}: 'alignTarget' is for a Listener of a pointer event (there is no pointer to go to)", describe(objects, l as usize))
                }
                Some(r) => match out.local.get(&(r as u32)) {
                    Some(n) => Some((*n, u(o(l), p::PRESERVE_OFFSET) != 0)),
                    None => bail!("{}: 'alignTarget' must be an object of this artboard", describe(objects, l as usize)),
                },
            };
            let capture = u(o(l), p::CAPTURE) != 0;
            // (Keys and the pointer: every event up to a drag but a change.)
            if capture && !(event <= EVENT_DRAG && event != EVENT_CHANGE && target.is_some()) {
                bail!("{}: 'capture' is for a key or pointer Listener with a 'target'", describe(objects, l as usize));
            }
            let stop = u(o(l), p::STOP_PROPAGATION) != 0;
            if stop && !(capture && event == 2) {
                bail!("{}: 'stopPropagation' is for a `capture` Listener of `down`", describe(objects, l as usize));
            }
            let pads: Vec<[u32; 4]> = kids(l, t::GAMEPAD_INPUT).map(|g| [p::GAMEPAD, p::SLOT, p::PHASE, p::RAW].map(|key| u(o(g), key))).collect();
            let acts = acts(l)?;
            if (!pads.is_empty() || acts.iter().any(|a| a.pad.0 != 0)) && event != EVENT_GAMEPAD {
                bail!("{}: a GamepadInput, and 'padValue', are for a `gamepad` Listener", describe(objects, l as usize));
            }
            listeners.push(Listener { target, watch, hears, key: key.map(Arc::from), event, acts, align, focus, capture, stop, pads });
        }
        out.machines.push(Machine { name: o(m).str(p::NAME).unwrap_or("").to_string(), layers, listeners });
    }
    #[cfg(any(scripts, feature = "json"))]
    {
        out.uses = uses.into_inner();
    }

    for (idx, node) in out.nodes.iter().enumerate() {
        for b in kids(node.obj, t::BIND) {
            if o(b).str(p::INTO).is_some() && node.ty != t::NESTED_ARTBOARD {
                bail!("{}: 'into' is for a Bind inside a NestedArtboard", describe(objects, b as usize));
            }
            let script = bind_script(objects, b as usize)?;
            #[cfg(any(scripts, feature = "json"))]
            let inputs = inputs_of(b, script.is_some(), &["init", "convert", "reverseConvert", "update"], &out.vm)?;
            #[cfg(not(any(scripts, feature = "json")))]
            let inputs: Vec<ScriptInput> = Vec::new();
            let (Some(slot), Some(prop)) = (slot(b, p::SOURCE)?, o(b).uint(p::PROPERTY)) else { continue };
            // A Bind that writes back needs a Property that can hold what the object holds.
            let (holds, kind) = match schema::prop(prop as u16).map(|d| d.kind) {
                Some(Kind::Color) => (3, "color"),
                Some(Kind::Str) => (4, "string"),
                _ => (0, "number or bool"),
            };
            let dir = u(o(b), p::DIRECTION);
            // (Through a script, the script turns one into the other.)
            if dir != 0 && script.is_none() && out.vm[slot].ty != holds && !(holds == 0 && out.vm[slot].ty == 1) {
                bail!("{}: a Bind that writes to its source needs a {kind} Property for this property", describe(objects, b as usize));
            }
            // A limit as far off as the default (a billion either way) is none: a bound
            // number can be larger than that. Where they cross, `max` wins.
            let limit = |key: u16| {
                let v = f(o(b), key);
                if v.abs() >= 1e9 {
                    v * f32::INFINITY
                } else {
                    v
                }
            };
            out.binds.push(BindDef {
                node: idx as u32,
                prop: prop as u16,
                slot,
                mul: f(o(b), p::MUL),
                add: f(o(b), p::ADD),
                min: limit(p::MIN).min(limit(p::MAX)),
                max: limit(p::MAX),
                round: u(o(b), p::ROUND),
                dir,
                format: o(b).str(p::FORMAT).map(Arc::from),
                decimals: u(o(b), p::DECIMALS).min(9),
                smooth: f(o(b), p::SMOOTH),
                pad: u(o(b), p::PAD).min(256),
                // (Empty is what it is when left out: a file that was decompiled says so.)
                pad_with: o(b).str(p::PAD_WITH).filter(|with| !with.is_empty()).map(Arc::from),
                pad_end: u(o(b), p::PAD_END) != 0,
                trim: u(o(b), p::TRIM) != 0,
                commas: u(o(b), p::COMMAS) != 0,
                trim_zeros: u(o(b), p::TRIM_ZEROS) != 0,
                when_changed: u(o(b), p::WHEN_CHANGED) != 0,
                script,
                inputs,
            });
        }
    }
    Ok(out)
}

/// The ScriptAsset that the Bind `b`'s value goes through, checked where scripts are run
/// or authored (a player without scripting refuses every script, and so needs no word on
/// a Bind's: it has none).
#[cfg(any(scripts, feature = "json"))]
fn bind_script(objects: &[RawObject], b: usize) -> Result<Option<u32>> {
    let Some(script) = objects[b].uint(p::SCRIPT) else { return Ok(None) };
    if objects.get(script as usize).is_none_or(|s| s.type_key != t::SCRIPT_ASSET) {
        bail!("{}: a Bind's script is a ScriptAsset", describe(objects, b));
    }
    // ponytail: a converter of what is written to a property of the object, and back;
    // `into` a nested artboard and a list's `count` when they need one.
    if objects[b].uint(p::PROPERTY).is_none_or(|prop| prop == p::COUNT as u64) {
        bail!(
            "{}: a Bind's script converts what it writes to a property of its object (not `into` a nested artboard, nor a list's `count`, yet)",
            describe(objects, b)
        );
    }
    Ok(Some(script as u32))
}
#[cfg(not(any(scripts, feature = "json")))]
fn bind_script(_: &[RawObject], _: usize) -> Result<Option<u32>> {
    Ok(None)
}

/// How deep each artboard's nodes go, counting down through its nested artboards as an
/// instance makes them (`NEST_LEVELS` of them at most), every one as if it were made (a
/// `count` can be 0 at first and bound).
fn deepest(artboards: &[Artboard]) -> Vec<u32> {
    // (Plain loops: iterators that collect cost the player's wasm a kilobyte here.)
    let (mut own, mut alone) = (Vec::new(), Vec::new());
    for ab in artboards {
        let (mut depth, mut most) = (vec![0u32; ab.nodes.len()], 0);
        // (Node 0 is the artboard; every other's parent comes before it.)
        for k in 1..ab.nodes.len() {
            depth[k] = depth[ab.nodes[k].parent as usize] + 1;
            most = most.max(depth[k]);
        }
        own.push(depth);
        alone.push(most);
    }
    // (From the deepest level up: at the eighth, an artboard is as deep as its own nodes.)
    let mut below = alone.clone();
    for _ in 0..crate::instance::NEST_LEVELS {
        let mut next = alone.clone();
        for (a, ab) in artboards.iter().enumerate() {
            for nest in &ab.nests {
                next[a] = next[a].max(own[a][nest.node as usize] + 1 + below[nest.artboard]);
            }
        }
        below = next;
    }
    below
}

/// Resolve the NestedArtboard nodes of `ab`: which artboard, what it plays, what data goes in.
fn build_nests(objects: &[RawObject], children: &[Vec<u32>], artboards: &[Artboard], ab: &Artboard) -> Result<Vec<Nest>> {
    let mut nests = Vec::new();
    for (node, n) in ab.nodes.iter().enumerate().filter(|(_, n)| n.ty == t::NESTED_ARTBOARD) {
        let (o, here) = (&objects[n.obj as usize], describe(objects, n.obj as usize));
        let binds_into = |b: &&u32| objects[**b as usize].type_key == t::BIND && objects[**b as usize].str(p::INTO).is_some();
        let Some(artboard) = o.uint(p::ARTBOARD_REF).and_then(|r| artboards.iter().position(|a| a.obj as u64 == r)) else {
            // A reference that is missing or points elsewhere draws nothing; data for it is a mistake.
            if children[n.obj as usize].iter().any(|b| binds_into(&b) || objects[*b as usize].type_key == t::START_NODE) {
                bail!("{here}: a Bind with 'into', or a Start, needs the NestedArtboard to name an 'artboard'");
            }
            continue;
        };
        let child = &artboards[artboard];
        let play = match o.str(p::PLAY) {
            None => Play::Auto,
            Some("") => Play::Nothing,
            Some(name) => match (child.machines.iter().position(|m| m.name == name), child.anims.iter().position(|a| a.name == name)) {
                (Some(m), _) => Play::Machine(m),
                (None, Some(a)) => Play::Anim(a),
                _ => bail!("{here}: artboard '{}' has no StateMachine or Animation named '{name}'", child.name),
            },
        };
        let mut also = Vec::new();
        for &at in children[n.obj as usize].iter().filter(|at| objects[**at as usize].type_key == t::PLAY_NODE) {
            let name = objects[at as usize].str(p::PLAY).unwrap_or("");
            let Some(anim) = child.anims.iter().position(|a| a.name == name) else {
                bail!("{}: artboard '{}' has no Animation named '{name}'", describe(objects, at as usize), child.name)
            };
            also.extend(ab.local.get(&at).map(|node| (*node, anim)));
        }
        let (mut binds, mut indexed, mut starts) = (Vec::new(), Vec::new(), Vec::new());
        for &s in children[n.obj as usize].iter().filter(|s| objects[**s as usize].type_key == t::START_NODE) {
            let so = &objects[s as usize];
            let into = so.str(p::INTO).unwrap_or("");
            let Some(to) = child.vm.iter().position(|v| v.name == into) else {
                bail!("{here}: artboard '{}' has no view-model Property named '{into}'", child.name)
            };
            let (prop, color, text) = (&child.vm[to], so.color(p::COLOR_VALUE), so.str(p::TEXT_VALUE));
            // (Its value as the Property holds one: an enum's by position or by name.)
            let num = match prop.ty {
                5 => text.map_or(f(so, p::VALUE), |name| prop.options.iter().position(|opt| &**opt == name).map_or(-1.0, |at| at as f32)),
                _ => f(so, p::VALUE),
            };
            let fits = match prop.ty {
                3 => color.is_some(),
                4 => text.is_some(),
                5 => num.fract() == 0.0 && num >= 0.0 && (num as usize) < prop.options.len(),
                2 => false,
                1 => color.is_none() && text.is_none() && (num == 0.0 || num == 1.0),
                _ => color.is_none() && text.is_none(),
            };
            if !fits {
                bail!("{here}: a Start of '{into}' needs a value of its kind (a number, a bool, one of an enum's Options, a #color or a string; a trigger has none)");
            }
            let copy = u(so, p::COPY);
            if starts.iter().any(|start: &Start| (start.to, start.copy) == (to, copy)) {
                bail!("{here}: two Starts of '{into}' for the same copy");
            }
            starts.push(Start { to, copy, num, color: color.unwrap_or(prop.color), text: text.map_or_else(|| prop.text.clone(), Into::into) });
        }
        for &b in children[n.obj as usize].iter().filter(binds_into) {
            let bo = &objects[b as usize];
            let into = bo.str(p::INTO).unwrap_or("");
            let Some(to) = child.vm.iter().position(|v| v.name == into) else {
                bail!("{here}: artboard '{}' has no view-model Property named '{into}'", child.name)
            };
            // One Bind writes a value: a second would only be overwritten, or overwrite.
            // (A trigger is fired by any of those bound into it.)
            // (One that only takes back writes nothing into it.)
            let down = u(bo, p::DIRECTION) != 1;
            if down && child.vm[to].ty != 2 && (indexed.contains(&to) || binds.iter().any(|b: &(usize, usize, u32)| b.1 == to && b.2 != 1)) {
                bail!("{here}: two Binds write into '{into}'");
            }
            // The copy's position in the list, in place of a Property of this artboard.
            if u(bo, p::INDEX) != 0 {
                if child.vm[to].ty != 0 || u(bo, p::DIRECTION) != 0 {
                    bail!("{here}: a Bind with 'index' writes a position down into a number Property (with no 'direction')");
                }
                indexed.push(to);
                continue;
            }
            let Some(from) = bo.uint(p::SOURCE).and_then(|r| ab.vm.iter().position(|v| v.obj as u64 == r)) else {
                bail!("{here}: a Bind with 'into' needs a 'source' view-model Property of this artboard, or 'index'")
            };
            if ab.vm[from].ty != child.vm[to].ty || ab.vm[from].options != child.vm[to].options {
                bail!(
                    "{here}: '{}' and '{into}' of artboard '{}' are view-model Properties of different types (or enums with different Options)",
                    ab.vm[from].name,
                    child.name
                );
            }
            // (Its `direction`: down (0), back (1), or both ways (2).)
            binds.push((from, to, u(bo, p::DIRECTION)));
        }
        // (What a Bind writes into every frame, a Start would only start.)
        if let Some(start) = starts.iter().find(|start| indexed.contains(&start.to) || binds.iter().any(|b| b.1 == start.to && b.2 != 1)) {
            bail!("{here}: a Start of '{}' is written over by a Bind into it", child.vm[start.to].name);
        }
        nests.push(Nest { node: node as u32, artboard, play, also, binds, indexed, starts });
    }
    Ok(nests)
}

#[cfg(all(test, not(scripts)))]
mod tests {
    // (The player's build refuses a script; an authoring build without scripting, the
    // editor's wasm, keeps it and runs none.)
    use super::*;
    use crate::format::Value;

    #[test]
    fn a_build_without_scripting_refuses_a_script() {
        let script =
            RawObject { type_key: t::SCRIPT_ASSET, props: vec![(p::NAME, Value::Bytes(b"conv".to_vec())), (p::CODE, Value::Bytes(b"return 1".to_vec()))] };
        let loaded = File::from_objects(vec![script]);
        #[cfg(not(feature = "json"))]
        assert!(loaded.map(|_| ()).unwrap_err().0.contains("scripts need a build of Zuri with scripting"));
        #[cfg(feature = "json")]
        assert!(loaded.is_ok_and(|file| file.scripts.contains_key(&0)));
    }

    // An authoring build runs no script: a Bind with one leaves its Property as it is, though
    // that is not of its object's kind (3.7 would be no Option of the enum).
    #[cfg(feature = "json")]
    #[test]
    fn an_authoring_build_runs_no_script() {
        let source = r#"{ "zuri": 1, "children": [ { "type": "ScriptAsset", "name": "back", "code": "return function() return {} end" },
            { "type": "Artboard", "width": 10, "height": 10, "children": [
              { "type": "ViewModel", "children": [ { "type": "Property", "name": "mode", "valueType": "enum", "children": [
                { "type": "Option", "name": "idle" }, { "type": "Option", "name": "busy" } ] } ] },
              { "type": "Node", "x": 3.7, "children": [ { "type": "Bind", "source": "mode", "property": "x", "direction": "toSource", "script": "back" } ] } ] } ] }"#;
        let file = File::load(&format::write(&crate::json::compile(source, &|_| unreachable!()).unwrap(), 0).unwrap()).unwrap();
        let mut inst = crate::instance::Instance::new(&file, 0).unwrap();
        inst.advance(0.1);
        assert_eq!(inst.number("mode"), Some(0.0));
    }
}

#[cfg(test)]
mod refusals {
    use super::*;
    use crate::format::{Value, PARENT};

    #[test]
    fn ids_find_what_was_put_in_any_order_and_put_again() {
        let mut ids = Ids::new();
        assert!(ids.is_empty() && ids.get(&3).is_none());
        for (key, value) in [(5, "e"), (1, "a"), (9, "i"), (3, "c")] {
            ids.insert(key, value);
        }
        ids.insert(5, "E");
        assert_eq!([1, 3, 5, 9, 4].map(|key| ids.get(&key).copied()), [Some("a"), Some("c"), Some("E"), Some("i"), None]);
        assert!(!ids.is_empty());
    }

    // A player says only where it refused a file, and to ask `zuri validate`; an authoring
    // build says why.
    #[test]
    fn a_refused_file_is_said_in_words_where_files_are_made() {
        let objects = vec![RawObject { type_key: t::ARTBOARD, props: vec![] }, RawObject { type_key: t::NODE, props: vec![(PARENT, Value::Uint(5))] }];
        let error = File::from_objects(objects).map(|_| ()).unwrap_err().0;
        #[cfg(feature = "json")]
        assert!(error.contains("names parent 5, which does not precede it"), "{error}");
        // (Where: a module of the core, a colon, the line.)
        #[cfg(not(feature = "json"))]
        {
            let at = error.strip_prefix("this player refuses the file (zuri_core::").and_then(|at| at.strip_suffix("); `zuri validate` says why"));
            assert!(at.and_then(|at| at.split_once(':')).is_some_and(|(_, line)| line.parse::<u32>().is_ok()), "{error}");
        }
    }
}
