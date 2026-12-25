//! A playable instance of one artboard.
//!
//! Per frame the host calls `advance(dt)` (state machine -> animations -> data binds ->
//! transforms) and, if that returned `true`, `render(..)`. `false` means nothing changed
//! and the previous frame is still valid, so idle scenes cost nothing.

use crate::file::{
    Act, Anim, Artboard, File, Ids, Image, Layer, Listener, PVal, Play, State, Track, EVENT_BLUR, EVENT_FOCUS, EVENT_GAMEPAD, EVENT_KEY_DOWN, EVENT_KEY_UP,
    NONE,
};
use crate::format::Value;
use crate::geom::{self, lerp_path, parse_svg_path, pt, Contour, Mat, Path, P};
use crate::schema::{self, p, t, Kind};
use crate::{Raster, Result};
use std::borrow::Cow;
use std::sync::Arc;

/// How an artboard is scaled into a surface (always centered).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fit {
    Contain,
    Cover,
    Fill,
    None,
    /// Scale so the widths match; the height may overflow or leave room.
    FitWidth,
    FitHeight,
    /// `Contain` when the artboard is larger than the surface, its own size otherwise.
    ScaleDown,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pointer {
    Move,
    Down,
    Up,
    /// The pointer left the surface.
    Exit,
}

#[derive(Clone)]
struct VmVal {
    num: f32,
    color: u32,
    text: Arc<str>,
    fired: bool,
    /// Fired by a Transition's Action: becomes `fired` for the whole of the next frame.
    pending: bool,
    /// Written by the instance itself (an action, a Cue, a key, a Bind back), not by its
    /// host: what a Bind `into` it that goes back takes up, once.
    touched: bool,
}
/// The Properties of an artboard, the NestedArtboard of it that an instance is made
/// for, and which copy of it this one is.
type Fed<'a> = (&'a [VmVal], &'a crate::file::Nest, usize);
/// A path without the `/` it may begin with (and only there): the path of an artboard,
/// `/` and a name is a path, also where the artboard's own is "" (an event's `from`).
fn bare(path: &str) -> &str {
    path.strip_prefix('/').unwrap_or(path)
}
/// One step of a path, by the file: which of artboard `ab`'s NestedArtboards the path
/// begins with (by name), the copy it then names if it names one ("rows/2/title": 2),
/// and the rest of the path.
// (On bytes: slicing a str brings its panic messages into the wasm.)
fn hop<'a>(file: &File, ab: usize, path: &'a str) -> Option<(usize, Option<usize>, &'a str)> {
    let bytes = path.as_bytes();
    // (A name of nothing is no name: a NestedArtboard so called has no path.)
    let cut = bytes.iter().position(|b| *b == b'/').filter(|cut| *cut > 0)?;
    let (def, mut rest) = (&file.artboards[ab], path.get(cut + 1..)?);
    let i = def.nests.iter().position(|nest| file.objects[def.nodes[nest.node as usize].obj as usize].bytes(p::NAME) == Some(&bytes[..cut]))?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let mut copy = None;
    if digits > 0 && rest.as_bytes().get(digits) == Some(&b'/') {
        // (More digits than a list can be long is past its end, and cannot overflow.)
        copy = Some(rest.bytes().take(digits).fold(0, |n: usize, b| (n * 10 + (b - b'0') as usize).min(MAX_NESTED as usize)));
        rest = rest.get(digits + 1..)?;
    }
    Some((i, copy, rest))
}
/// What an artboard binds `into` a nested one goes down into it: the values that differ,
/// the copy's position `at`, and (with `fires`) a trigger fired this frame. True when
/// anything went.
fn feed(vm: &[VmVal], nest: &crate::file::Nest, at: usize, child: &mut Instance, fires: bool) -> bool {
    let mut any = false;
    // Which copy of a list it is, where it is told that.
    for &to in &nest.indexed {
        if child.vm[to].num != at as f32 {
            (child.vm[to].num, child.dirty, any) = (at as f32, true, true);
        }
    }
    // (Not of one that only goes back.)
    for &(from, to, _) in nest.binds.iter().filter(|b| b.2 != 1) {
        let (src, dst, fired) = (&vm[from], &mut child.vm[to], fires && vm[from].fired);
        if dst.num != src.num || dst.color != src.color || dst.text != src.text || fired {
            (dst.num, dst.color, dst.text, dst.fired) = (src.num, src.color, src.text.clone(), dst.fired || fired);
            child.dirty = true;
            any = true;
        }
    }
    any
}
/// The number a Bind writes one way (to the object, or back to the Property): times
/// `mul`, plus `add`, within `min`..`max`, and rounded as `round` says. A Bind both ways
/// writes it as it is: what one way did, the other would have to undo.
fn shaped(b: &crate::file::BindDef, num: f32) -> f32 {
    let n = geom::within(num * b.mul + b.add, b.min, b.max);
    match b.round {
        _ if b.dir == 2 => num,
        0 => n,
        // A half goes away from 0, as it does when a number is written as text.
        1 => n.round(),
        2 => n.floor(),
        _ => n.ceil(),
    }
}
/// What a script is given of a Property: a number, a bool, a color as a number, a string,
/// an enum's Option by name.
#[cfg(scripts)]
fn scripted(src: &VmVal, from: &crate::file::VmProp) -> crate::script::Value {
    use crate::script::Value;
    match from.ty {
        1 => Value::Bool(src.num != 0.0),
        3 => Value::Number(f64::from(src.color)),
        4 => Value::Text(src.text.clone()),
        5 => Value::Text(from.options.get(src.num as usize).cloned().unwrap_or_default()),
        _ => Value::Number(f64::from(src.num)),
    }
}
/// Everything a Property holds, to tell whether it changed.
type Held = (f32, u32, Arc<str>);

impl VmVal {
    fn value(&self) -> Held {
        (self.num, self.color, self.text.clone())
    }
}

#[derive(Clone, Default)]
struct LayerRt {
    cur: usize,
    time: f64,
    /// The state a cross-fade is leaving, still playing underneath. None when the fade
    /// interrupted another one: it then starts from the frozen picture in `base`.
    from: Option<(usize, f64)>,
    mix: f32,
    /// Length of the running cross-fade in seconds; 0 when none is running.
    mix_dur: f32,
    /// What the properties in play held when the cross-fade's transition fired.
    base: Vec<(u32, u16, PVal)>,
    /// The cross-fade's curve (`Transition::interp` and `ease`) and whether `from` is frozen.
    interp: u32,
    ease: [f32; 4],
    pause: bool,
}

enum Player {
    None,
    // Clocks are f64: f32 seconds lose frame resolution after a few hours of looping.
    Anim { idx: usize, time: f64 },
    Machine { idx: usize, layers: Vec<LayerRt> },
}

/// A 3D Model a host draws on the GPU (see `Instance::set_models_drawn`): its texture of
/// `width` x `height` (twice its box, supersampled as the CPU's), its triangles as `corners`
/// (`model::Projected::corners`), painted with the decoded image of asset `texture` (none:
/// `u32::MAX`). The frame's stream has it as an image of no pixels whose third word is `key + 1`,
/// as a shader paint's: the host's texture of that key fills it.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelRequest {
    pub key: u32,
    pub width: u32,
    pub height: u32,
    pub texture: u32,
    pub corners: Vec<f32>,
}

/// What a host must render for a `ShaderPaint` (see `Instance::shader_requests`).
/// This layout is the C ABI's `ZuriShaderRequest` (zuri-ffi/include/zuri.h): keep the
/// field order and types identical to the header.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShaderRequest {
    /// File index of the ShaderPaint; pass it back to `set_shader_texture`.
    pub paint: u32,
    /// File index of the ShaderAsset.
    pub asset: u32,
    pub width: u32,
    pub height: u32,
    pub params: [f32; 4],
    pub time: f32,
}

/// Where the generator behind `Transition::chance` starts.
const SEED: u32 = 0x9e37_79b9;

/// How far a press may go along a Layout that scrolls before the Layout goes with it,
/// in pixels of the surface, until the host says otherwise (`set_drag_threshold`).
const SLOP: f32 = 8.0;
/// How long a Layout that snaps takes to its child where it has no `momentum`, in seconds
/// (as that is: about two thirds of what is left in this long).
const GLIDE: f32 = 0.1;
/// How long a Layout that is `elastic`, let go of past an end, takes back to it, in seconds
/// (as `GLIDE`: Rive's eases back by 15 a second).
const SPRING: f32 = 1.0 / 15.0;
/// How long the wheel is still before a Layout that snaps comes to rest at a child, in
/// seconds of the scene's time (a wheel has no "let go"; a browser's scroll snap waits so).
const WHEEL_REST: f32 = 0.15;
/// Most nested artboard instances one instance may create, over all levels.
pub const MAX_NESTED: u32 = 4096;
/// How many levels deep nested artboards are made (an artboard that nests itself stops
/// there); a file's nesting is counted through as many (`file::deepest`).
pub const NEST_LEVELS: u32 = 8;
/// How many events an artboard's `event` Listeners go on reporting in one step.
const EVENTS: usize = 1024;

// An instance can go to another thread, with its scripts too: a host may play it there.
const _: fn() = || {
    fn sent<T: Send>() {}
    sent::<Instance>();
};

/// A ScriptedLayout's measure (`Instance::measured`).
#[cfg(scripts)]
#[derive(Default)]
struct Measured {
    size: (f32, f32),
    told: Option<(f32, f32)>,
    inputs: crate::script::Inputs,
    waited: u64,
}

/// Whether a script's call is put off, with the frame's time for scripts spent: yes, but for
/// one put off in a frame before `now` (none is starved); `waited` is the frame it was first
/// put off in (0: none), so within a frame it is put off alike.
#[cfg(scripts)]
fn put_off(waited: &mut u64, now: u64) -> bool {
    let off = *waited == 0 || *waited == now;
    if off {
        *waited = now;
    }
    off
}

pub struct Instance {
    pub(crate) file: Arc<File>,
    pub(crate) ab: usize,
    props: Vec<Vec<(u16, PVal)>>,
    /// Node -> artboard space.
    pub(crate) world: Vec<Mat>,
    /// Cached local outlines of geometry and text nodes.
    pub(crate) geo: Vec<Option<Arc<Path>>>,
    /// Per Skin of the artboard: from its Path's space to its Bone's, in the bind pose
    /// (None for a bone with no size there: it holds nothing).
    bind: Vec<Option<Mat>>,
    /// Per Text set along an outline: a fingerprint of what it stood on when laid out.
    bent_at: Vec<u64>,
    /// Per node, when the artboard has Layouts: where its Layout puts it (added to its
    /// own x / y), and for a Layout the size it came to.
    slots: Vec<(f32, f32)>,
    sizes: Vec<(f32, f32)>,
    /// Per node, for a Layout that scrolls: how far it can go (what does not fit), and
    /// the `scrollProgress` and `scrollIndex` that its `scrolled` came to (another one there
    /// was set since).
    far: Vec<f32>,
    part: Vec<f32>,
    index: Vec<f32>,
    /// Per node, for a Layout that `loops`: how long one time round its content is (with a gap).
    laps: Vec<f32>,
    /// Each scroll bar's thumb as last laid out: the thumb, the Layout it scrolls, where along its
    /// track its way begins, how long that way is, and its own length.
    bars: Vec<(u32, u32, f32, f32, f32)>,
    /// A thumb a press holds: its track, the Layout it scrolls, where along the track the press
    /// took hold, how far that Layout had gone then, how far it goes for each unit of the way, and
    /// whether the pointer has gone further than the drag threshold.
    thumb: Option<(u32, u32, f32, f32, f32, bool)>,
    /// Per node that a Layout places: where it starts along the way that Layout scrolls,
    /// from where its content starts (infinite for one that no Layout places).
    starts: Vec<f32>,
    /// For each of the two a pointer may drag: where its content was at the last step and
    /// how fast it was going (units a second); and the Layouts let go of that are still
    /// going (`momentum`, `snap`), each with where it comes to rest and where it was put last.
    pace: [(f32, f32); 2],
    glide: Vec<(u32, f32, f32)>,
    /// The Layouts a pointer is dragging, one that scrolls sideways and one that scrolls
    /// up and down: each with where the pointer took hold along what it scrolls (in the
    /// Layout's space), how far it was scrolled then, and whether the pointer has gone
    /// further than the drag threshold since.
    drag: [Option<(u32, f32, f32, bool)>; 2],
    /// Where the press that holds them began, in this artboard.
    took: P,
    /// In the instance the host holds: how far a press may go before it is a scroll
    /// (see `set_drag_threshold`).
    slop: f32,
    /// In the instance the host holds: the pointer whose press is open (it went down and
    /// has not been let go, nor left), by the host's number for it.
    press: Option<u32>,
    /// In the instance the host holds: the pointers that came down beside an open press
    /// and have not been let go. They are not the scene's.
    beside: Vec<u32>,
    /// For each node, whether something `opaque` is over it where the pointer is; whether
    /// something in this artboard is opaque there; and whether the pointer is in its box.
    under: Vec<bool>,
    covers: bool,
    inside: bool,
    /// An artboard around this one cuts it off where the pointer is: as of the pointer
    /// event being walked (`each_nested` sets it on the way in), and of no other point.
    off: bool,
    /// In the instance the host holds: the press has moved a Layout, here or in what is
    /// nested. It is a scroll, and until it is let go the pointer is on nothing.
    swiped: bool,
    /// In the instance the host holds: where the pointer was when the wheel last moved
    /// something, until the next advance has put that in its place.
    rolled: Option<(f32, f32)>,
    /// For each way a Layout scrolls (as `glide`): one that snaps that the wheel last moved,
    /// and how long ago (`WHEEL_REST`).
    wheeled: [Option<(u32, f32)>; 2],
    /// Per node: the box of a Text's lines, once they are set (by Layouts, by Constraints
    /// that put something at a point of it, or by drawing).
    lines: Vec<[f32; 4]>,
    /// Texts whose letters a Modifier fades one by one: the outline of the Text or Run
    /// again (node, opacity, outline), in stretches of one opacity. `draw` paints these.
    pub(crate) tints: Vec<(u32, f32, Arc<Path>)>,
    vm: Vec<VmVal>,
    player: Player,
    /// The sources of Clips by drawing being drawn now, outermost first: one met again inside
    /// its own drawing clips nothing there (it would never end).
    #[cfg(feature = "masks")]
    pub(crate) masking: Vec<u32>,
    /// How many such drawings this is inside (here and in what this is nested in), and how many
    /// were made in the outermost so far: `MASK_LEVELS`, `MASKS`.
    #[cfg(feature = "masks")]
    pub(crate) masks: (u32, u32),
    /// Where the pointer was last, at which `steps`, and whether each Clip by what its source
    /// draws was there (by half or more of the pixel about it): `weigh`, read by `cut` at that
    /// point in that step alone.
    #[cfg(feature = "masks")]
    weighed: (P, u32, Vec<(u32, bool)>),
    /// What the NestedArtboard's Plays play over `player` (file::Nest::also): (the Animation,
    /// its time in seconds, its speed, which the host gives it each frame).
    also: Vec<(usize, f64, f32)>,
    /// (NestedArtboard node, its instances: as many copies as its `count` says), parallel
    /// to `Artboard::nests`.
    pub(crate) nested: Vec<(u32, Vec<Instance>)>,
    /// How many artboards this one is nested in, and by which NestedArtboard of which
    /// artboard (its place among that one's nests).
    depth: u32,
    by: Option<(usize, usize)>,
    events: Vec<u32>,
    /// Where among `events` this step's begin: an `event` Listener of it, or of its host,
    /// hears them as the step ends (the host takes them only between steps).
    reported: usize,
    /// The triggers Cues fired this frame (their slots).
    cued: Vec<u32>,
    /// Artboard -> surface pixels, from the last render. Pointer input is mapped through it.
    pub(crate) view: Mat,
    dirty: bool,
    /// Something that places a node, or lays one out, has changed since its world was last
    /// worked out (not only a color or an opacity: those are drawn, not placed).
    moved: bool,
    /// The properties changed since `tally` last looked, each with its value before its
    /// first change; and by node, which of its slots are in here.
    wrote: Vec<(u32, u16, Option<PVal>)>,
    touched: Vec<u32>,
    /// For each number a state stacked over the frame before sets: what it was the frame
    /// before that, and in which step that was said (`apply_state`).
    ago: Vec<(u32, u16, f32, u32)>,
    /// Steps so far.
    steps: u32,
    hover: Vec<bool>,
    pressed: Vec<bool>,
    /// Per Listener: the press it saw begin ended for it when the pointer left, so the
    /// release, if the pointer comes back for it, is not a second one.
    let_go: Vec<bool>,
    /// Per listener that moves an object to the pointer and keeps its distance: how far
    /// the object was from the pointer when the listener began to fire.
    held: Vec<Option<(f32, f32)>>,
    /// What each `change` Listener last saw in the Property it watches (one per listener).
    seen: Vec<Option<Held>>,
    /// What each two-way Bind last wrote, to tell which side changed, and each `whenChanged`
    /// one, to write only when that changes (one per bind).
    synced: Vec<Option<PVal>>,
    /// Per Bind that is `smooth`: where its value set off from, where it is going, and
    /// for how many seconds it has been.
    eased: Vec<Option<(PVal, PVal, f32)>>,
    /// The text (or a Path's outline) each Bind onto a string property last built, and the value
    /// it was built from.
    texts: Vec<Option<(Held, PVal)>>,
    /// The VM this instance's scripts run in, made when one is first called.
    /// ponytail: a VM per instance that runs scripts; one a file's instances share if
    /// lists of many scripted copies come up.
    #[cfg(scripts)]
    scripts: Option<crate::script::Scripts>,
    /// Per Bind with a script: the Property's value it last converted, what that gave back
    /// (as the Property holds a value), of what kind it is, and whether the script gave it.
    #[cfg(scripts)]
    converted: Vec<Option<(Held, VmVal, u32, bool)>>,
    /// Per Bind with a script that writes back: what the object held when its script last
    /// turned it round, and what that gave the Property (none: nothing it can hold).
    #[cfg(scripts)]
    reversed: Vec<Option<(PVal, Option<Held>)>>,
    /// Per Bind with a script: what the Properties its inputs read held when they were last
    /// set on its `self`.
    #[cfg(scripts)]
    fed: Vec<Option<Vec<Held>>>,
    /// Per script use (a Condition's or an Action's, by its `self`'s number): its inputs as
    /// they were last set on its `self`; for a Condition, what it last said; and the frame its
    /// call was put off in, a frame's time for scripts spent (0: none; see `put_off`).
    #[cfg(scripts)]
    judged: std::collections::HashMap<usize, (crate::script::Inputs, bool, u64)>,
    /// By ScriptedNode's script use: the seconds of the frames it was put off, which its next
    /// `advance` is given too.
    #[cfg(scripts)]
    late: std::collections::HashMap<usize, f32>,
    /// The frames advanced: when a script's call was put off (`put_off`).
    #[cfg(scripts)]
    frame: u64,
    /// What each ScriptedNode's script drew this frame, by node.
    #[cfg(scripts)]
    pub(crate) drawn: std::collections::HashMap<u32, Vec<crate::script::Drawn>>,
    /// Per ScriptedLayout: what its `measure()` last gave, the size its `resize` was last
    /// told, the inputs it was measured with, and whether its measure was put off in the
    /// frame before (a frame's time for scripts spent).
    #[cfg(scripts)]
    measured: std::collections::HashMap<u32, Measured>,
    /// Per Fill or Stroke with a ScriptedPathEffect: the outline its script was last given,
    /// and what it made of it (as `Drawn::verbs`).
    #[cfg(scripts)]
    effected: std::collections::HashMap<u32, (Vec<f32>, Option<Vec<f32>>)>,
    /// Per Bind with a script: whether its script's work was put off in the frame before (a
    /// frame's time for scripts spent): it goes first in this one, whatever is spent.
    #[cfg(scripts)]
    waited: Vec<bool>,
    pub(crate) time: f64,
    /// `File::image_gen` as last seen: a late `set_image` must redraw a settled scene.
    image_gen: u32,
    pub(crate) textures: Ids<Arc<Image>>,
    pub(crate) requests: Vec<ShaderRequest>,
    /// Models drawn on the GPU when a stream is recorded, within textures of this many texels a
    /// side (0: not), and those the last record had.
    pub(crate) models_drawn: u32,
    pub(crate) model_requests: Vec<ModelRequest>,
    /// A ShaderPaint here or in what is nested, as of the last advance.
    has_shader: bool,
    /// The node that has the keyboard's focus.
    focused: Option<u32>,
    /// The gamepads the host has reported, by its number for each: whether one is the standard
    /// gamepad (W3C's), its buttons' values and its axes'.
    pads: Vec<(i32, bool, Vec<f32>, Vec<f32>)>,
    /// Where `focused` is a nested artboard (the focus is inside it), which of its copies.
    focus_copy: usize,
    /// The TextInput that has the focus, what is being done in it, and since when the caret is
    /// where it is (it blinks from then).
    #[cfg(feature = "text")]
    editing: Option<(u32, crate::edit::Editing, f64)>,
    /// Where its caret was laid out, in its own space: across, its top and its bottom.
    #[cfg(feature = "text")]
    caret: [f32; 3],
    /// The last press that placed a caret: when, where on the surface, how many came each within
    /// half a second and 16 pixels of the one before on the same TextInput (a double press, a
    /// triple: Rive's), and on which.
    #[cfg(feature = "text")]
    clicks: (f64, P, u8, u32),
    /// That press: 0 let go of, 1 held, 2 held and moved further than the drag threshold (its
    /// moves select).
    #[cfg(feature = "text")]
    selecting: u8,
    /// A TextInput whose caret moved, or that took the focus: the Layout that scrolls around it
    /// brings its caret into view once the world is next worked out.
    #[cfg(feature = "text")]
    keep: Option<u32>,
    /// What a `stopPropagation` press holds till it is let go: nothing in it hears the pointer.
    // ponytail: a Layout under it may still scroll with the press (of this artboard, or of a
    // nested one that took the press before the hold: it follows the drag till the release);
    // look at `claim` in `scroll` and `drags` if a slider in a list needs it.
    claim: Option<u32>,
    /// A ShaderPaint in this artboard itself.
    shades: bool,
    /// At construction: a list here or below is shorter than its `count` says.
    short: bool,
    /// In the instance the host holds: how many more nested instances it may make, at
    /// every level together.
    room: u32,
    /// State of the generator behind `Transition::chance`. Every instance starts from the
    /// same seed, so a given sequence of calls always plays out the same way.
    rng: u32,
}

impl Instance {
    pub fn new(file: &Arc<File>, artboard: usize) -> Result<Instance> {
        let mut room = MAX_NESTED;
        let mut inst = Instance::with_depth(file, artboard, 0, &mut room, None)?;
        inst.room = room;
        if inst.short {
            refuse!("more than {MAX_NESTED} nested artboard instances (does an artboard nest itself, or is a `count` that large?)");
        }
        Ok(inst)
    }

    /// `fed` is the artboard this one is nested in, and how. What that binds `into` this
    /// one is there before this one's own lists are made, which may be as long as that
    /// says; and it comes after this one has started, so that a `change` Listener here
    /// hears it at the first advance.
    fn with_depth(file: &Arc<File>, artboard: usize, depth: u32, budget: &mut u32, fed: Option<Fed>) -> Result<Instance> {
        let Some(ab) = file.artboards.get(artboard) else { refuse!("artboard index {artboard} out of range ({} artboards)", file.artboards.len()) };
        let mut props = Vec::with_capacity(ab.nodes.len());
        for n in &ab.nodes {
            let mut list = Vec::new();
            for (key, raw) in &file.objects[n.obj as usize].props {
                list.extend(pval(*key, raw).map(|v| (*key, v)));
            }
            props.push(list);
        }
        let mut inst = Instance {
            file: file.clone(),
            ab: artboard,
            props,
            world: vec![Mat::IDENTITY; ab.nodes.len()],
            geo: vec![None; ab.nodes.len()],
            bind: Vec::new(),
            bent_at: Vec::new(),
            slots: Vec::new(),
            sizes: Vec::new(),
            far: Vec::new(),
            part: Vec::new(),
            index: Vec::new(),
            laps: Vec::new(),
            bars: Vec::new(),
            thumb: None,
            starts: Vec::new(),
            drag: [None; 2],
            took: pt(0.0, 0.0),
            pace: [(0.0, 0.0); 2],
            glide: Vec::new(),
            slop: SLOP,
            press: None,
            beside: Vec::new(),
            under: Vec::new(),
            covers: false,
            inside: false,
            off: false,
            swiped: false,
            rolled: None,
            wheeled: [None; 2],
            lines: vec![[0.0; 4]; ab.nodes.len()],
            tints: Vec::new(),
            vm: ab.vm.iter().map(|v| VmVal { num: v.num, color: v.color, text: v.text.clone(), fired: false, pending: false, touched: false }).collect(),
            player: Player::None,
            also: Vec::new(),
            #[cfg(feature = "masks")]
            masking: Vec::new(),
            #[cfg(feature = "masks")]
            masks: (0, 0),
            #[cfg(feature = "masks")]
            weighed: (pt(f32::NAN, f32::NAN), 0, Vec::new()),
            nested: ab.nests.iter().map(|nest| (nest.node, Vec::new())).collect(),
            depth,
            by: None,
            events: Vec::new(),
            reported: 0,
            cued: Vec::new(),
            view: Mat::IDENTITY,
            dirty: true,
            moved: true,
            wrote: Vec::new(),
            touched: vec![0; ab.nodes.len()],
            ago: Vec::new(),
            steps: 0,
            hover: Vec::new(),
            pressed: Vec::new(),
            let_go: Vec::new(),
            held: Vec::new(),
            seen: Vec::new(),
            synced: ab.binds.iter().map(|_| None).collect(),
            eased: ab.binds.iter().map(|_| None).collect(),
            texts: ab.binds.iter().map(|_| None).collect(),
            #[cfg(scripts)]
            scripts: None,
            #[cfg(scripts)]
            converted: ab.binds.iter().map(|_| None).collect(),
            #[cfg(scripts)]
            reversed: ab.binds.iter().map(|_| None).collect(),
            #[cfg(scripts)]
            fed: ab.binds.iter().map(|_| None).collect(),
            #[cfg(scripts)]
            judged: std::collections::HashMap::new(),
            #[cfg(scripts)]
            late: std::collections::HashMap::new(),
            #[cfg(scripts)]
            frame: 0,
            #[cfg(scripts)]
            drawn: std::collections::HashMap::new(),
            #[cfg(scripts)]
            measured: std::collections::HashMap::new(),
            #[cfg(scripts)]
            effected: std::collections::HashMap::new(),
            #[cfg(scripts)]
            waited: ab.binds.iter().map(|_| false).collect(),
            time: 0.0,
            image_gen: 0,
            textures: Ids::new(),
            requests: Vec::new(),
            models_drawn: 0,
            model_requests: Vec::new(),
            has_shader: false,
            focused: None,
            pads: Vec::new(),
            focus_copy: 0,
            #[cfg(feature = "text")]
            editing: None,
            #[cfg(feature = "text")]
            caret: [0.0; 3],
            #[cfg(feature = "text")]
            clicks: (f64::NEG_INFINITY, pt(0.0, 0.0), 0, NONE),
            #[cfg(feature = "text")]
            selecting: 0,
            #[cfg(feature = "text")]
            keep: None,
            claim: None,
            shades: ab.nodes.iter().any(|n| n.ty == t::SHADER_PAINT),
            short: false,
            room: 0,
            rng: SEED,
        };
        if let Some((vm, nest, position)) = fed {
            // What it starts with, before anything plays: what every copy does, then its own
            // (which is what it starts with, whatever their order).
            let (every, own) = (nest.starts.iter().filter(|start| start.copy == 0), nest.starts.iter().filter(|start| start.copy as usize == position + 1));
            for start in every.chain(own) {
                let slot = &mut inst.vm[start.to];
                (slot.num, slot.color, slot.text) = (start.num, start.color, start.text.clone());
            }
            inst.start(nest);
            // (Not a trigger: one fired before the copy was there is not for it.)
            feed(vm, nest, position, &mut inst, false);
        }
        inst.count();
        inst.resize(budget);
        // A skinned Path fits its bones in the pose the document's own values describe:
        // before Constraints, animation and Binds; or as its `bind` says.
        if ab.skins.iter().any(|s| s.bind.is_none()) {
            inst.rest(ab);
        }
        inst.bind = ab.skins.iter().map(|s| s.bind.or_else(|| Some(inst.world[s.bone as usize].invert()?.mul(&inst.world[s.path as usize])))).collect();
        inst.update_world();
        Ok(inst)
    }

    /// Put everything where the document's own values have it, without its Constraints:
    /// the pose a skinned Path is bound in. (Until the world is next worked out.)
    pub(crate) fn rest(&mut self, ab: &Artboard) {
        // Where Layouts put things is part of that pose.
        if !ab.layouts.is_empty() {
            self.lay_out(ab);
        }
        for i in 0..ab.nodes.len() {
            self.world[i] = self.placed(ab, i, &[]);
        }
    }

    pub(crate) fn def(&self) -> &Artboard {
        &self.file.artboards[self.ab]
    }
    pub fn file(&self) -> &Arc<File> {
        &self.file
    }
    pub fn width(&self) -> f32 {
        self.f(0, p::WIDTH)
    }
    pub fn height(&self) -> f32 {
        self.f(0, p::HEIGHT)
    }
    pub fn animation_names(&self) -> Vec<&str> {
        self.def().anims.iter().map(|a| a.name.as_str()).collect()
    }
    pub fn state_machine_names(&self) -> Vec<&str> {
        self.def().machines.iter().map(|m| m.name.as_str()).collect()
    }

    // ---- property access -------------------------------------------------------------

    fn get(&self, n: u32, key: u16) -> Option<&PVal> {
        self.props[n as usize].iter().find(|(k, _)| *k == key).map(|(_, v)| v)
    }
    pub(crate) fn f(&self, n: u32, key: u16) -> f32 {
        match self.get(n, key) {
            Some(PVal::F(v)) => *v,
            _ => schema::default(key),
        }
    }
    pub(crate) fn u(&self, n: u32, key: u16) -> u32 {
        match self.get(n, key) {
            Some(PVal::U(v)) => *v,
            // A reference that was never set points at nothing, not at object 0.
            _ if matches!(key, p::ASSET | p::ARTBOARD_REF | p::TEXTURE) => NONE,
            _ => schema::default(key) as u32,
        }
    }
    pub(crate) fn c(&self, n: u32, key: u16) -> u32 {
        match self.get(n, key) {
            Some(PVal::C(v)) => *v,
            _ => schema::DEFAULT_COLOR,
        }
    }
    #[cfg_attr(not(feature = "text"), allow(dead_code))]
    pub(crate) fn s(&self, n: u32, key: u16) -> &str {
        match self.get(n, key) {
            Some(PVal::S(v)) => v,
            _ => "",
        }
    }
    /// Node index of the scene object a `Ref` property points at.
    pub(crate) fn node_ref(&self, n: u32, key: u16) -> Option<u32> {
        match self.get(n, key) {
            Some(PVal::U(obj)) => self.def().local.get(obj).copied(),
            _ => None,
        }
    }

    /// Write a property; `tally` counts it as a change if it differs when it next looks.
    fn set(&mut self, n: u32, key: u16, v: PVal) {
        let list = &mut self.props[n as usize];
        let slot = list.iter().position(|(k, _)| *k == key);
        let old = match slot {
            Some(i) if list[i].1 == v => return,
            Some(i) => Some(std::mem::replace(&mut list[i].1, v)),
            None => {
                list.push((key, v));
                unset(key)
            }
        };
        // What it was before its first change, for `tally`: a bit for each of a node's
        // first 32 slots says it is kept; past them, a look through what is kept.
        // ponytail: that look is O(writes of the frame) per write, past the 32nd property
        // of a node; a wider bitset if nodes with that many keyed or bound turn up.
        let bit = 1u32.checked_shl(slot.unwrap_or(list.len() - 1) as u32).unwrap_or(0);
        let kept = match bit {
            0 => self.wrote.iter().any(|w| (w.0, w.1) == (n, key)),
            _ => self.touched[n as usize] & bit != 0,
        };
        if !kept {
            self.touched[n as usize] |= bit;
            self.wrote.push((n, key, old));
        }
        // Transform and opacity do not change a node's local outline (a Modifier's change
        // its Text's); anything else might.
        // ponytail: a property set and set back in a frame still drops the outline, made
        // again at the next draw (a settled scene is drawn again only when its host asks);
        // drop outlines in `tally`, for what changed, if that shows.
        let ab = &self.file.artboards[self.ab];
        if ab.nodes[n as usize].ty == t::MODIFIER
            || !matches!(
                key,
                p::X | p::Y
                    | p::ROTATION
                    | p::SCALE_X
                    | p::SCALE_Y
                    | p::OPACITY
                    | p::ORDER
                    | p::ABSOLUTE
                    | p::OPAQUE_TARGET
                    | p::SOLO
                    | p::DRAW_AT
                    | p::SCROLLED
                    | p::SCROLL_PROGRESS
                    | p::SCROLL_INDEX
            )
        {
            self.geo[n as usize] = None;
            // A Text and its Runs are laid out together, with their Modifiers.
            let mut text = n;
            while matches!(ab.nodes[text as usize].ty, t::RUN | t::MODIFIER | t::RANGE) {
                text = ab.nodes[text as usize].parent;
            }
            self.geo[text as usize] = None;
            for run in ab.runs(text) {
                self.geo[run as usize] = None;
            }
        }
    }

    /// What was set since this last looked, each counted once: a property set and set
    /// back in the same frame (keyed and bound, posed and blended, or bound out of range and
    /// laid out back in it) is no change, so the scene settles.
    fn tally(&mut self) {
        for (n, key, old) in self.wrote.drain(..) {
            self.touched[n as usize] = 0;
            self.dirty |= self.props[n as usize].iter().find(|(k, _)| *k == key).map(|(_, v)| v) != old.as_ref();
        }
    }

    /// Whether what was set since `tally` last looked places anything anew (all but colors
    /// and opacities), each against what it was then. It leaves what was set for `tally`.
    fn placed_anew(&self) -> bool {
        self.wrote.iter().any(|(n, key, old)| {
            !matches!(*key, p::COLOR | p::OPACITY | p::DRAW_AT) && self.props[*n as usize].iter().find(|(k, _)| k == key).map(|(_, v)| v) != old.as_ref()
        })
    }

    // ---- playback --------------------------------------------------------------------

    /// Play one animation directly (no state machine).
    pub fn play_animation(&mut self, idx: usize) -> bool {
        let ok = idx < self.def().anims.len();
        if ok {
            self.player = Player::Anim { idx, time: 0.0 };
            self.rebind();
        }
        ok
    }

    pub fn play_state_machine(&mut self, idx: usize) -> bool {
        let Some(m) = self.def().machines.get(idx) else { return false };
        let layers = m.layers.iter().map(|l| LayerRt { cur: l.entry, ..Default::default() }).collect();
        let seen: Vec<_> = m.listeners.iter().map(|l| l.watch.map(|s| self.vm[s].value())).collect();
        self.player = Player::Machine { idx, layers };
        self.rng = SEED; // a machine that starts over draws the same `chance` sequence again
        self.claim = None;
        self.hover = vec![false; seen.len()];
        self.pressed = vec![false; seen.len()];
        self.let_go = vec![false; seen.len()];
        self.held = vec![None; seen.len()];
        self.seen = seen;
        self.rebind();
        true
    }

    /// A Bind that writes `whenChanged` writes again at the next advance (and the scene is to
    /// be drawn again): what is shown after a play or a seek does not depend on what was before.
    #[inline(never)] // (three callers: inlined in each, 260 bytes more of the lite)
    fn rebind(&mut self) {
        let binds = &self.file.artboards[self.ab].binds;
        // (Only these keep what they wrote one way.)
        self.synced.iter_mut().zip(binds).filter(|(_, b)| b.dir == 0).for_each(|(s, _)| *s = None);
        self.dirty = true;
    }

    /// Play the first state machine, or failing that the first animation that no Joystick scrubs.
    pub fn autoplay(&mut self) {
        if !self.play_state_machine(0) {
            // An animation that a Joystick scrubs is a set of poses, not something to play.
            let ab = self.def();
            if let Some(first) = (0..ab.anims.len()).find(|a| !ab.joysticks.iter().any(|joystick| joystick.2 == *a)) {
                self.play_animation(first);
            }
        }
    }

    fn start(&mut self, nest: &crate::file::Nest) {
        self.also = nest.also.iter().map(|&(_, anim)| (anim, 0.0, 1.0)).collect();
        match nest.play {
            Play::Auto => self.autoplay(),
            Play::Nothing => {}
            Play::Machine(idx) => drop(self.play_state_machine(idx)),
            Play::Anim(idx) => drop(self.play_animation(idx)),
        }
        self.restart();
    }

    /// Start what is nested in this again, at every level.
    fn restart(&mut self) {
        for (nest, (_, copies)) in self.file.artboards[self.ab].nests.iter().zip(&mut self.nested) {
            copies.iter_mut().for_each(|child| child.start(nest));
        }
    }

    /// Give the copies of the nest `i` the `speed` each of its Plays has here now.
    fn pace_plays(&mut self, i: usize, nest: &crate::file::Nest) {
        for (k, &(node, _)) in nest.also.iter().enumerate() {
            let speed = self.f(node, p::SPEED);
            self.nested[i].1.iter_mut().for_each(|child| child.also[k].2 = speed);
        }
    }

    /// Jump the directly played animation to `seconds` on its timeline; the next `advance`
    /// shows it. Nested artboards restart and run to the same time. False when no animation
    /// is playing (a state machine has no one timeline).
    pub fn seek(&mut self, seconds: f32) -> bool {
        let seconds = if seconds.is_finite() { seconds.max(0.0) } else { 0.0 };
        let file = self.file.clone();
        let Player::Anim { idx, time } = &mut self.player else { return false };
        // (One played backwards counts its time from its end, below 0: `map_frame`. Nested
        // artboards are run for as long as it has played to come there.)
        let a = &file.artboards[self.ab].anims[*idx];
        let length = if a.fps > 0.0 { a.duration / a.fps } else { 0.0 };
        // ponytail: a loop or a pingpong is at `seconds` of its timeline either way, and its
        // nested artboards are run for that long (the time played to come there backwards
        // depends on the laps); the laps worked out if a scrubbed loop's nests matter.
        let (at, played) = match a.speed < 0.0 && a.looping == 0 {
            true => (seconds.min(length) - length, length - seconds.min(length)),
            false => (seconds, seconds),
        };
        *time = f64::from(at);
        let played = if a.speed != 0.0 { played / a.speed.abs() } else { 0.0 };
        // (Its keys are where they are at that time, a nested artboard's `speed` among them.)
        self.apply(a, map_frame(a, f64::from(at) * f64::from(a.fps), a.speed < 0.0).0, 1.0);
        // Nested artboards run on their own clocks: restart them and run them to the same
        // time, so a scrubbed or exported frame does not depend on what was shown before.
        // ponytail: one step of `seconds`. A nested state machine that needs several frames
        // to settle (chained transitions, exit times) can differ from real playback.
        // ponytail: at the `speed` each has at that time, all the way; one the animation keys
        // along the way is not followed (run them a frame at a time if one must match).
        // ponytail: a `count` that the animation keys is followed at the next advance, and
        // the copies made then start from their beginning.
        // ponytail: their view models keep what they hold (a host may have set it): a machine
        // whose Transitions add to a Property adds again at each seek.
        self.restart();
        let mut room = self.room;
        for (i, nest) in file.artboards[self.ab].nests.iter().enumerate() {
            let pace = self.f(nest.node, p::SPEED);
            self.pace_plays(i, nest);
            for child in &mut self.nested[i].1 {
                child.step(played * pace, &mut room);
                child.take_events(); // a seek is a jump: nothing on the way is reported
            }
        }
        self.room = room;
        self.rebind();
        true
    }

    /// The State (file index) each layer of the playing state machine is in; `NONE` for a
    /// layer without states. Empty when no state machine is playing.
    pub fn states(&self) -> Vec<u32> {
        let Player::Machine { idx, layers } = &self.player else { return Vec::new() };
        self.def().machines[*idx].layers.iter().zip(layers).map(|(l, rt)| l.states.get(rt.cur).map_or(NONE, |s| s.obj)).collect()
    }

    /// The value scene object `obj` (file index) currently draws with for a number, bool,
    /// enum or count property: what animation and binds left there, or the default.
    pub fn property(&self, obj: u32, key: u16) -> Option<f32> {
        match self.carried(obj, key)? {
            (n, Kind::Float) => Some(self.f(n, key)),
            (n, Kind::Uint | Kind::Bool | Kind::Enum(_)) => Some(self.u(n, key) as f32),
            _ => None,
        }
    }

    /// Like `property`, for color properties (`0xAARRGGBB`).
    pub fn property_color(&self, obj: u32, key: u16) -> Option<u32> {
        match self.carried(obj, key)? {
            (n, Kind::Color) => Some(self.c(n, key)),
            _ => None,
        }
    }

    /// Node index of `obj` and the kind of `key`, if the object's type has that property.
    fn carried(&self, obj: u32, key: u16) -> Option<(u32, Kind)> {
        let n = *self.def().local.get(&obj)?;
        schema::type_def(self.def().nodes[n as usize].ty)?.has(key).then_some((n, schema::prop(key)?.kind))
    }

    /// Advance by `dt` seconds. Returns `true` if the picture may have changed.
    pub fn advance(&mut self, dt: f32) -> bool {
        let mut room = self.room;
        let active = self.step(dt, &mut room);
        self.room = room;
        // What the wheel moved is where it goes now: the pointer, which has not moved, is
        // on what is under it there (and is no longer on what was). Not in a press: that
        // goes on with the pointer. (What moved has this advance say that there is more
        // to come, so what a Listener sets here is acted on in the next.)
        if let Some((x, y)) = self.rolled.filter(|_| self.press.is_none()) {
            self.look(x, y);
            self.hear(Pointer::Move, x, y, false);
        }
        // (And so for what goes on by itself after it was let go of, for as long as it does.)
        if !self.going() {
            self.rolled = None;
        }
        active
    }

    /// Whether a press is open on the target of a `drag` Listener, here or in what is nested.
    fn dragging(&self) -> bool {
        let mine = match self.player {
            Player::Machine { idx, .. } => {
                self.def().machines[idx].listeners.iter().zip(&self.pressed).any(|(l, pressed)| *pressed && l.event == crate::file::EVENT_DRAG)
            }
            _ => false,
        };
        mine || self.nested.iter().flat_map(|(_, copies)| copies).any(Instance::dragging)
    }
    /// Whether a Layout that was let go of is still going, here or in what is nested.
    fn going(&self) -> bool {
        !self.glide.is_empty() || self.wheeled.iter().any(Option::is_some) || self.nested.iter().flat_map(|(_, copies)| copies).any(Instance::going)
    }

    /// `advance`, with how many more instances the lists in here may make between them.
    fn step(&mut self, dt: f32, room: &mut u32) -> bool {
        let dt = if dt.is_finite() { dt.max(0.0) } else { 0.0 };
        self.time += dt as f64;
        self.steps = self.steps.wrapping_add(1);
        // ponytail: what a Listener reports between steps (the pointer's) is heard by none;
        // a window kept from the last step's end, which the host's taking does not clear, if a
        // file needs it.
        self.reported = self.events.len();
        #[cfg(scripts)]
        {
            self.frame += 1;
            if let Some(vm) = self.scripts.as_mut() {
                vm.new_frame();
            }
        }
        let image_gen = self.file.image_gen.load(std::sync::atomic::Ordering::Relaxed);
        // (An Image of no size of its own is as large as its pixels, which a Layout measures.)
        let pictured = std::mem::replace(&mut self.image_gen, image_gen) != image_gen;
        self.dirty |= pictured;
        self.moved |= pictured;
        // What a nested artboard wrote of what a Bind `into` it takes back comes up before this
        // frame's machine looks, and is this one's own writing. (A trigger's being written is its
        // firing: it fires here, and so on up.)
        let file = self.file.clone();
        for (nest, (_, copies)) in file.artboards[self.ab].nests.iter().zip(&mut self.nested) {
            for child in copies {
                for &(from, to, _) in nest.binds.iter().filter(|b| b.2 != 0) {
                    let (up, here, fired) = (&child.vm[to], &mut self.vm[from], file.artboards[self.ab].vm[from].ty == 2);
                    if up.touched {
                        (here.num, here.color, here.text, here.touched, self.dirty) = (up.num, up.color, up.text.clone(), true, true);
                        here.fired |= fired;
                    }
                }
                // (Each Bind back of a Property has had it.)
                child.vm.iter_mut().for_each(|v| v.touched = false);
            }
        }
        // A Bind that writes `whenChanged` writes before the keys, as Rive's binds update
        // before its layers apply: what an animation keys wins.
        let early = self.apply_binds(dt, true);
        let mut active = match std::mem::replace(&mut self.player, Player::None) {
            Player::None => false,
            Player::Anim { idx, time } => {
                let file = self.file.clone();
                let a = &file.artboards[self.ab].anims[idx];
                let before = time;
                let time = time + (dt * a.speed) as f64;
                let (frame, finished) = map_frame(a, time * a.fps as f64, a.speed < 0.0);
                self.apply(a, frame, 1.0);
                cues(a, before * a.fps as f64, time * a.fps as f64, &mut self.events, &mut self.cued);
                self.player = Player::Anim { idx, time };
                !finished
            }
            Player::Machine { idx, mut layers } => {
                self.hear_changes(idx);
                let active = self.advance_machine(idx, &mut layers, dt);
                self.player = Player::Machine { idx, layers };
                active
            } // (A step of no time, as a nested artboard's at a speed of 0 is, moves nothing: what
              // it set is `dirty`.)
        } && dt != 0.0
            || early;
        // What the NestedArtboard's Plays play, each moved on and laid over what is there.
        for k in 0..self.also.len() {
            let (idx, before, speed) = self.also[k];
            let a = &file.artboards[self.ab].anims[idx];
            let fps = f64::from(a.fps);
            let mut time = before + f64::from(dt * speed * a.speed);
            // (A one-shot stays at its end, or at its start going back: turned round, it goes
            // on from there. One that its own speed plays back counts below 0, from its end,
            // as a played one does.)
            let (back, end) = (a.speed < 0.0, f64::from(a.duration) / fps.max(1e-9));
            if a.looping == 0 {
                time = if back { time.clamp(-end, 0.0) } else { time.clamp(0.0, end) };
            }
            self.apply(a, map_frame(a, time * fps, back).0, 1.0);
            cues(a, before * fps, time * fps, &mut self.events, &mut self.cued);
            self.also[k].1 = time;
            active |= time != before;
        }
        // Data goes down into nested artboards before they advance; a trigger fired here
        // fires there in the same frame.
        for (nest, (_, copies)) in file.artboards[self.ab].nests.iter().zip(&mut self.nested) {
            for (at, child) in copies.iter_mut().enumerate() {
                feed(&self.vm, nest, at, child, true);
            }
        }
        // (What Cues fired is fired for the whole of the next frame, as a Transition's Action,
        // which is a frame more to come.)
        self.dirty |= !self.cued.is_empty();
        for s in self.cued.drain(..) {
            (self.vm[s as usize].pending, self.vm[s as usize].touched) = (true, true);
        }
        for v in &mut self.vm {
            v.fired = std::mem::take(&mut v.pending);
        }
        // A Layout that snaps, still under the wheel for long enough, goes to its child's start
        // as one let go of does (and while it waits, there is more to come); not one a press
        // has taken hold of since, which its letting go will snap.
        for i in 0..2 {
            let Some((l, idle)) = self.wheeled[i].take() else { continue };
            if self.drag.iter().flatten().any(|held| held.0 == l) {
                continue;
            }
            if idle + dt < WHEEL_REST {
                self.wheeled[i] = Some((l, idle + dt));
                continue;
            }
            let at = self.f(l, p::SCROLLED);
            let rest = self.snapped(l, at);
            self.go(l, rest, at);
        }
        // (Before the Binds, so that a Property bound to where it is has that in this step.)
        for i in 0..2 {
            if let Some((l, ..)) = self.drag[i].filter(|_| dt > 0.0) {
                // How fast a Layout that is held is going: half what it was, half what it
                // did in this step (a step in which no event came does not stop it); turned
                // back, what it did in this step alone.
                let (at, (was, speed)) = (self.f(l, p::SCROLLED), self.pace[i]);
                let now = (at - was) / dt;
                self.pace[i] = (at, if now * speed < 0.0 { now } else { (speed + now) * 0.5 });
            }
        }
        // Each that was let go of goes on, unless something else has moved it or said where it
        // is since (the wheel, a key, a Bind): then it is where that put it.
        for (l, rest, was) in std::mem::take(&mut self.glide) {
            if self.f(l, p::SCROLLED) != was || self.f(l, p::SCROLL_PROGRESS) != self.part[l as usize] {
                continue;
            }
            // In each step it covers the part of what is left that the step is of its time
            // and the step (so it never overshoots), to no further than it can go by now; one
            // that is `elastic`, past an end, and from there back to it, quickly.
            let (lo, far) = self.ends(l);
            let inside = |x: f32| (lo..=far).contains(&x);
            let rest = if self.f(l, p::ELASTIC) > 0.0 { rest } else { rest.min(far) };
            let time = if !inside(was) && (rest == lo || rest == far) { SPRING } else { self.f(l, p::MOMENTUM).max(GLIDE) };
            let to = was + (rest - was) * dt / (time + dt);
            let to = if (rest - to).abs() < 0.05 { rest } else { to };
            self.scroll_to(l, to);
            let back = geom::within(rest, lo, far);
            self.go(l, if to != rest { rest } else { back }, to);
        }
        active |= self.apply_binds(dt, false);
        // Joysticks pose last: where a handle is, from -1 to 1, is how far into its
        // animation the scene is (beyond them, its first or last key holds). An animation
        // that is itself being played is left to play, so that it can be watched. Nothing
        // was set since the last advance: nothing to pose again. (Counted after: what the
        // player wrote and a joystick posed back is no change.)
        let ab = &file.artboards[self.ab];
        if (self.dirty || !self.wrote.is_empty()) && !ab.joysticks.is_empty() {
            self.steer(ab);
        }
        // A `count` that a key or a Bind changed: the copies follow. Past what an instance
        // may hold in all a list stays as long as it got, until there is room.
        self.resize(room);
        // A ShaderPaint at any level keeps the root redrawing (see below), while it is there.
        self.has_shader = self.shades;
        // (Each nested artboard at its own `speed`, and what its Plays play at theirs.)
        for i in 0..self.nested.len() {
            let pace = self.f(self.nested[i].0, p::SPEED);
            self.pace_plays(i, &file.artboards[self.ab].nests[i]);
            for child in &mut self.nested[i].1 {
                active |= child.step(dt * pace, room);
                self.has_shader |= child.has_shader;
            }
        }
        // (What a copy did with the focus in its step: a `solo` there hid what had it.)
        self.adopt();
        // An `event` Listener hears what its target (each copy of it) or this artboard reported
        // in this step, as Rive's hears a nested artboard's in its frame: once for each time.
        // ponytail: what one reports here is heard by the Listeners after it only; a second
        // pass over what this pass reported, if a file chains them so.
        if let Player::Machine { idx, .. } = self.player {
            for l in &file.artboards[self.ab].machines[idx].listeners {
                let fresh = |of: &Instance| of.events[of.reported..].iter().filter(|e| l.hears == Some(**e)).count();
                let mut times = if l.target.is_none() { fresh(self) } else { 0 };
                for (n, copies) in &self.nested {
                    if Some(*n) == l.target {
                        times += copies.iter().map(fresh).sum::<usize>();
                    }
                }
                // (No more of them than leaves a step `EVENTS`: Listeners that report again what
                // they hear would double them, each what those before it reported.)
                for _ in 0..times.min(EVENTS.saturating_sub(self.events.len() - self.reported)) {
                    self.react(l);
                }
            }
        }
        // Transforms follow from properties: nothing was set, or only colors and opacities,
        // nothing moved.
        self.moved |= self.placed_anew();
        // (A ScriptedLayout whose inputs changed since it was measured is measured again.)
        #[cfg(scripts)]
        for &(n, i) in &ab.scripted {
            self.moved |= self.measured.get(&n).is_some_and(|m| m.inputs != self.script_inputs(&ab.uses[i].inputs));
        }
        #[cfg(feature = "text")]
        {
            self.moved |= self.keep.is_some();
        }
        if std::mem::take(&mut self.moved) {
            self.update_world();
            // A Joystick that follows an object has its handle where that object now is
            // in its box, from -1 at one edge to 1 at the other and no further: where it
            // is placed, with all that its parents, a Layout and its Constraints do to
            // it. A handle that this moved poses the scene once more, in the same step.
            // ponytail: once. A handle that follows what another Joystick's pose moved in
            // that second round is a step behind; go round until nothing moves if such
            // chains turn up.
            let mut steered = false;
            for &(n, source) in &ab.steered {
                // (In the space of what holds it, which is its own (it has no transform), as
                // Rive's: its box goes with that.)
                // ponytail: in a group scaled to nothing, the artboard's space, from its `x`, `y`
                // there; Rive's (`invertOrIdentity`) about the box's own origin. Rive's if it matters.
                let at = &self.world[source as usize];
                let at = self.world[n as usize].invert().unwrap_or(Mat::IDENTITY).apply(pt(at.tx, at.ty));
                for (handle, at, place, size, origin) in [(p::HANDLE_X, at.x, p::X, p::WIDTH, p::ORIGIN_X), (p::HANDLE_Y, at.y, p::Y, p::HEIGHT, p::ORIGIN_Y)] {
                    let size = self.f(n, size);
                    if size > 0.0 {
                        let to = (((at - self.f(n, place)) / size + self.f(n, origin)) * 2.0 - 1.0).clamp(-1.0, 1.0);
                        steered |= to != self.f(n, handle);
                        self.set(n, handle, PVal::F(to));
                    }
                }
            }
            if steered {
                self.steer(ab);
                self.update_world();
            }
        }
        // What has the focus and is no longer shown (a `solo` turned away) loses it.
        if self.focused.is_some_and(|f| !self.shown(f)) {
            self.set_focus(None);
        }
        // The frame's changes, each against what it was before the frame: what laying out
        // and steering set here is placed (nothing more moved), and a value they put back
        // where it was, after a Bind set it out of range, is no change.
        self.tally();
        // Shaders run on time, so a scene with one keeps redrawing, but only for hosts that
        // actually draw shaders (they have supplied a texture). Others settle normally.
        // (A TextInput with the focus too: its caret blinks.)
        #[cfg(feature = "text")]
        let active = active || self.editing.is_some();
        // (What the scripts of ScriptedNodes draw: each frame, as Rive's, while one is shown.)
        #[cfg(scripts)]
        let active = self.draw_scripts(dt) || active;
        std::mem::take(&mut self.dirty) || active || self.wheeled.iter().any(Option::is_some) || (self.has_shader && !self.textures.is_empty())
    }

    /// The joysticks pose the scene, each axis by where its handle is; and what they posed,
    /// or a handle itself, may be bound to a Property (no time has gone by since the Binds ran).
    fn steer(&mut self, ab: &Artboard) {
        let played = if let Player::Anim { idx, .. } = self.player { idx } else { usize::MAX };
        for &(n, handle, a) in &ab.joysticks {
            if a != played {
                let turned = self.u(n, if handle == p::HANDLE_X { p::INVERT_X } else { p::INVERT_Y }) != 0;
                let at = self.f(n, handle) * if turned { -1.0 } else { 1.0 };
                self.apply(&ab.anims[a], (at + 1.0) * 0.5 * ab.anims[a].duration, 1.0);
            }
        }
        self.apply_binds(0.0, false);
    }

    fn apply(&mut self, a: &Anim, frame: f32, mix: f32) {
        // Quantized, as Rive's `apply` has it: the frame it is in, whole (less a rounding
        // error short of a whole frame, a few f32 steps, never a hundredth of a frame), but
        // the end of a duration that is not whole.
        // ponytail: past frame 2^18 (73 minutes at 60 fps) an f32 step is over twice the
        // hundredth, and the allowance does nothing; a step-sized one if timelines are that long.
        let frame = if a.quantize && frame < a.duration { (frame + (frame.abs().max(1.0) * 1e-6).min(0.01)).floor() } else { frame };
        for tr in &a.tracks {
            #[cfg(scripts)]
            let v = sample(tr, frame, |i, t| self.interpolate(i, t));
            #[cfg(not(scripts))]
            let v = sample(tr, frame, |_, t| t);
            let Some(mut v) = v else { continue };
            // A view-model Property's value: a number mixed as any (a fade from what it started
            // at, `pose`; a blend's second over its first; a direct state's over its design
            // value), a bool's or an enum's whole and one it has, from half way. (In a blend
            // one keyed by the second only goes on over what the frame before left, as a
            // node's value does, and Rive's.)
            if tr.node == NONE {
                let s = tr.slot as usize;
                // (A color's mixed as colors are; a string's whole from half way, as a bool's.)
                let vm = &mut self.vm[s];
                let to = match v {
                    PVal::F(to) => to,
                    PVal::C(to) => {
                        let to = lerp_color(vm.color, to, mix);
                        if to != vm.color {
                            (vm.color, vm.touched, self.dirty) = (to, true, true);
                        }
                        continue;
                    }
                    PVal::S(to) => {
                        if mix >= 0.5 && to != vm.text {
                            (vm.text, vm.touched, self.dirty) = (to, true, true);
                        }
                        continue;
                    }
                    _ => continue,
                };
                let def = &self.def().vm[s];
                let most = if def.ty == 5 { def.options.len().saturating_sub(1) as f32 } else { 1.0 };
                let cur = self.vm[s].num;
                let to = match def.ty {
                    0 => lerp(cur, to, mix),
                    _ if mix < 0.5 => continue,
                    _ => to.round().clamp(0.0, most),
                };
                // (Written when it changes: a key that holds does not write it again each frame.)
                if cur != to {
                    (self.vm[s].num, self.vm[s].touched, self.dirty) = (to, true, true);
                }
                continue;
            }
            if mix < 1.0 {
                v = mixed(self.get(tr.node, tr.prop), v, mix, tr.prop);
            }
            self.set(tr.node, tr.prop, v);
        }
    }

    fn advance_machine(&mut self, idx: usize, layers: &mut [LayerRt], dt: f32) -> bool {
        let file = self.file.clone();
        let ab = &file.artboards[self.ab];
        let mut active = false;
        for (layer, rt) in ab.machines[idx].layers.iter().zip(layers) {
            if layer.states.is_empty() {
                continue;
            }
            // Transitions are decided on the state as the last frame left it, then time moves,
            // so a transition that fires now already blends by `dt` in this same frame.
            // A trigger drives at most one transition per layer per frame.
            let mut spent: Vec<usize> = Vec::new();
            let focused = self.focused;
            // Bounded so a cycle of unconditional transitions cannot hang the frame.
            for _ in 0..8 {
                let candidates = layer.any.iter().flat_map(|s| &layer.states[*s].transitions).filter(|tr| tr.to != rt.cur);
                let waited = |tr: &crate::file::Transition| {
                    tr.exit_time <= 0.0
                        || layer.states[rt.cur].anim.is_none_or(|a| {
                            let a = &ab.anims[a];
                            a.duration <= 0.0 || (rt.time * (a.fps * a.speed / a.duration) as f64).abs() >= tr.exit_time as f64
                        })
                };
                // Whether a Condition that is not a script's holds.
                let plain = |vm: &[VmVal], c: &crate::file::Cond| {
                    if c.kind == 5 {
                        return focused.is_some_and(|f| within_node(ab, f, c.slot as u32)) == (c.op == 0);
                    }
                    let v = &vm[c.slot];
                    if ab.vm[c.slot].ty == 2 {
                        return v.fired && !spent.contains(&c.slot);
                    }
                    // A string or a color is the same or not; no more (Rive's).
                    match c.kind {
                        3 => return c.op < 2 && (v.color == c.with.map_or(c.color, |s| vm[s].color)) == (c.op == 0),
                        4 => return c.op < 2 && (v.text == *c.with.map_or(&c.text, |s| &vm[s].text)) == (c.op == 0),
                        _ => {}
                    }
                    let value = c.with.map_or(c.value, |s| vm[s].num);
                    match c.op {
                        0 => v.num == value,
                        1 => v.num != value,
                        2 => v.num < value,
                        3 => v.num <= value,
                        4 => v.num > value,
                        _ => v.num >= value,
                    }
                };
                // (The Conditions whose scripts say they hold, asked once in this step as Rive's
                // are: of a transition whose wait is over, where those before it hold.)
                #[cfg(scripts)]
                let said: Vec<*const crate::file::Cond> = {
                    let (mut said, mut draw) = (Vec::new(), false);
                    // (Up to the first that holds, which fires; all of them, where that one starts
                    // a draw: those after it that hold with a chance take part.)
                    for tr in candidates.clone().chain(&layer.states[rt.cur].transitions).filter(|tr| waited(tr)) {
                        let mut holds = true;
                        for c in &tr.conds {
                            if !(if c.kind == 6 { self.evaluate(c) } else { plain(&self.vm, c) }) {
                                holds = false;
                                break;
                            }
                            if c.kind == 6 {
                                said.push(c as *const _);
                            }
                        }
                        if holds && tr.chance <= 0.0 && !draw {
                            break;
                        }
                        draw |= holds;
                    }
                    said
                };
                #[cfg(not(scripts))]
                let said: [*const crate::file::Cond; 0] = [];
                // (A script's: what it said; in a build that runs none, it does not hold.)
                let mut ready = candidates
                    .chain(&layer.states[rt.cur].transitions)
                    .filter(|tr| waited(tr) && tr.conds.iter().all(|c| if c.kind == 6 { said.contains(&(c as *const _)) } else { plain(&self.vm, c) }));
                let Some(mut tr) = ready.next() else { break };
                if tr.chance > 0.0 {
                    // A draw among the transitions that could fire now and take part in it:
                    // each further one replaces the pick with probability chance / total so far.
                    let mut total = tr.chance;
                    for t in ready.filter(|t| t.chance > 0.0) {
                        total += t.chance;
                        // xorshift32
                        self.rng ^= self.rng << 13;
                        self.rng ^= self.rng >> 17;
                        self.rng ^= self.rng << 5;
                        if (self.rng >> 8) as f32 / (1u32 << 24) as f32 * total < t.chance {
                            tr = t;
                        }
                    }
                }
                spent.extend(tr.conds.iter().filter(|c| c.kind < 5).map(|c| c.slot).filter(|s| ab.vm[*s].ty == 2));
                self.act(&tr.acts, true);
                // What a fade starts from. Normally the state being left keeps playing
                // underneath. A fade that interrupts one already on screen starts from the
                // picture as it is: two states are mixed in it and neither alone continues
                // it, so nothing plays underneath, and what the new state does not animate
                // stays where it is. A fade that fired earlier in this same frame has mixed
                // nothing yet: the state on screen is still `rt.from`, so only the target moves.
                let fading = rt.mix_dur > 0.0;
                if tr.blend <= 0.0 {
                    (rt.from, rt.base) = (None, Vec::new());
                } else if fading && rt.mix == 0.0 {
                    rt.base.extend(self.pose(ab, &layer.states[tr.to]));
                } else {
                    rt.from = (!fading).then_some((rt.cur, rt.time));
                    rt.base = self.pose(ab, &layer.states[tr.to]);
                }
                (rt.cur, rt.time, rt.mix, rt.mix_dur) = (tr.to, 0.0, 0.0, tr.blend);
                (rt.interp, rt.ease, rt.pause) = (tr.interp, tr.ease, tr.pause);
                self.dirty = true;
            }
            let st = &layer.states[rt.cur];
            let before = rt.time;
            rt.time += (dt * layer.states[rt.cur].speed) as f64;
            // Only the current state reports cues (one being faded out is silent), and in a
            // blend state only the animations that have weight.
            let (first, second) = self.playing(st);
            let heard = first.filter(|_| second.is_none_or(|s| s.1 < 1.0)).into_iter().chain(second.filter(|s| s.1 > 0.0).map(|s| s.0));
            let direct = st.blend.iter().filter(|d| st.kind == 5 && weight(&self.vm, d) > 0.0).map(|d| d.0);
            for a in heard.chain(direct).map(|a| &ab.anims[a]) {
                let rate = (a.fps * a.speed) as f64;
                cues(a, before * rate, rt.time * rate, &mut self.events, &mut self.cued);
            }
            if rt.mix_dur > 0.0 {
                rt.mix += dt / rt.mix_dur;
                if rt.mix >= 1.0 {
                    (rt.from, rt.mix_dur) = (None, 0.0);
                    rt.base.clear();
                }
            }
            if rt.mix_dur > 0.0 {
                // Mix from the pose the transition started at, not from last frame's mix:
                // otherwise a property the outgoing state does not animate compounds.
                for (n, key, v) in &rt.base {
                    match (*key, v) {
                        (VM_KEY, PVal::F(v)) => self.vm[*n as usize].num = *v,
                        (VM_KEY, PVal::C(v)) => self.vm[*n as usize].color = *v,
                        _ => self.set(*n, *key, v.clone()),
                    }
                }
                if let Some((from, time)) = &mut rt.from {
                    if !rt.pause {
                        *time += (dt * layer.states[*from].speed) as f64;
                    }
                    self.apply_state(ab, layer, *from, *time, 1.0);
                }
                let mix = match rt.interp {
                    1 => 0.0,                                         // hold: the new state appears when the fade ends
                    2 => cubic_ease(rt.ease, rt.mix).clamp(0.0, 1.0), // an overshooting curve cannot over-mix
                    #[cfg(scripts)]
                    6 => self.interpolate(rt.ease[0] as usize, rt.mix).clamp(0.0, 1.0),
                    _ => rt.mix,
                };
                self.apply_state(ab, layer, rt.cur, rt.time, mix);
                active = true;
            } else {
                active |= self.apply_state(ab, layer, rt.cur, rt.time, 1.0);
            }
        }
        active
    }

    /// The current value of every property `st`'s animations drive.
    fn pose(&self, ab: &Artboard, st: &State) -> Vec<(u32, u16, PVal)> {
        // Each property once, however many of the animations key it.
        // ponytail: a scan of what is listed so far, O(n²) in the properties a state keys;
        // a set of them if rigs of hundreds come.
        let mut out: Vec<(u32, u16, PVal)> = Vec::new();
        for tr in st.anim.into_iter().chain(st.blend.iter().map(|b| b.0)).flat_map(|a| &ab.anims[a].tracks) {
            // (A number or a color Property as its slot and `VM_KEY`: what a fade starts it from,
            // as Rive's AnimationReset holds; a bool's, an enum's or a string's is whole from half
            // way, from none.)
            let (n, key, v) = match tr.node {
                NONE => match (ab.vm[tr.slot as usize].ty, &self.vm[tr.slot as usize]) {
                    (0, vm) => (tr.slot, VM_KEY, Some(PVal::F(vm.num))),
                    // ponytail: not in a state stacked as Rive's (`direct`, a blend so): a color
                    // there mixes over what it is each frame, from no start; arms for it in
                    // `apply_state`'s stacking if a file keys one so.
                    (3, vm) if st.kind != 5 && (st.kind != 4 || st.stack == 0) => (tr.slot, VM_KEY, Some(PVal::C(vm.color))),
                    _ => continue,
                },
                n => (n, tr.prop, self.get(n, tr.prop).cloned().or_else(|| unset(tr.prop))),
            };
            if !out.iter().any(|o| (o.0, o.1) == (n, key)) {
                out.extend(v.map(|v| (n, key, v)));
            }
        }
        out
    }

    /// Apply a state's animation(s) at `time` seconds. Returns whether it is still moving.
    fn apply_state(&mut self, ab: &Artboard, layer: &Layer, state: usize, time: f64, mix: f32) -> bool {
        let st = &layer.states[state];
        let play = |this: &mut Instance, anim: usize, mix: f32| {
            let a = &ab.anims[anim];
            let (frame, finished) = map_frame(a, time * (a.fps * a.speed) as f64, a.speed * st.speed < 0.0);
            this.apply(a, frame, mix);
            !finished
        };
        if st.kind == 5 || st.kind == 4 && st.stack != 0 {
            // A `direct` state is a pose like any other: the design values, then each
            // animation over them at its own weight, in document order. So is a `blend`
            // stacked as Rive's: the two around its input, the lower then the higher, each
            // at its share. Stacked over the frame before (`frame`), it starts from what is
            // there. It is worked out in place (`tally` counts the frame as changed only if
            // the result differs).
            // (A number Property is by its slot, `VM_KEY`: laid over what it is, as Rive's direct
            // state lays its animations, so a host may set it; from its design value only under
            // Rive's Reset (`design`); and mixed by the fade as the rest.)
            let before = self.pose(ab, st);
            if st.stack != 1 {
                for (n, key, _) in &before {
                    if *key == VM_KEY {
                        if st.stack == 2 {
                            self.vm[*n as usize].num = ab.vm[*n as usize].num;
                        }
                        continue;
                    }
                    let raw = self.file.objects[ab.nodes[*n as usize].obj as usize].get(*key);
                    let design = raw.and_then(|raw| pval(*key, raw)).or_else(|| unset(*key)).unwrap_or(PVal::F(schema::default(*key)));
                    self.set(*n, *key, design);
                }
            }
            let mut moving = false;
            if let (Some(a), Some((b, w))) = self.playing(st) {
                moving = play(self, a, 1.0 - w) | play(self, b, w);
            } else {
                for d in &st.blend {
                    moving |= play(self, d.0, weight(&self.vm, d));
                }
            }
            let after: Vec<PVal> = before
                .iter()
                .map(|(n, key, old)| match (*key, old) {
                    (VM_KEY, PVal::F(old)) => PVal::F(lerp(*old, self.vm[*n as usize].num, mix)),
                    _ => mixed(Some(old), self.get(*n, *key).cloned().unwrap_or_else(|| old.clone()), mix, *key),
                })
                .collect();
            for ((n, key, old), v) in before.into_iter().zip(after) {
                // Over the frame before, a value comes to rest only as near as floats allow,
                // and may then go back and forth between two of them for ever: one that comes
                // back to where it was two frames ago, to two float steps, stays where it is,
                // so the scene settles. (A slow one, at a small weight, never comes back. A
                // color's channels are whole numbers: it comes to rest.)
                // (What was said in the step before this one only: a state left and come
                // back to starts afresh.)
                // ponytail: a scan of `ago`, O(n²) in the properties stacked; a map if rigs
                // of hundreds come.
                let mut still = false;
                if let (1, PVal::F(was), PVal::F(now)) = (st.stack, &old, &v) {
                    let at = self.ago.iter().position(|a| (a.0, a.1) == (n, key)).unwrap_or_else(|| {
                        self.ago.push((n, key, f32::NAN, 0));
                        self.ago.len() - 1
                    });
                    let (ago, said) = (self.ago[at].2, self.ago[at].3);
                    still = said.wrapping_add(1) == self.steps && (now - ago).abs() <= 2.0 * f32::EPSILON * now.abs().max(1.0) && now != was;
                    // (Held, it is still the other end of the back and forth.)
                    self.ago[at] = (n, key, if still { ago } else { *was }, self.steps);
                }
                let v = if still { old.clone() } else { v };
                match (key, v, old) {
                    // (Touched where it ends elsewhere than it was before the state.)
                    (VM_KEY, PVal::F(now), PVal::F(was)) => {
                        let slot = &mut self.vm[n as usize];
                        (slot.num, slot.touched) = (now, slot.touched || now != was);
                        self.dirty |= now != was;
                    }
                    (_, v, _) => self.set(n, key, v),
                }
            }
            return moving;
        }
        let (first, second) = self.playing(st);
        let moving = first.is_some_and(|a| play(self, a, mix));
        // ponytail: while a transition into a blend state is still mixing, the second
        // animation's weight is approximated as w * mix. Exact once the mix completes.
        second.is_some_and(|(b, w)| play(self, b, w * mix)) | moving
    }

    /// Run the `change` Listeners whose Property has a new value since they last looked
    /// (or, for a trigger, fired). Once a frame, before the layers, so they see the result.
    fn hear_changes(&mut self, idx: usize) {
        let file = self.file.clone();
        for (i, l) in file.artboards[self.ab].machines[idx].listeners.iter().enumerate() {
            let Some(slot) = l.watch else { continue };
            let now = Some(self.vm[slot].value());
            if self.vm[slot].fired || now != self.seen[i] {
                self.seen[i] = now;
                // A trigger fired from here fires for the whole next frame, so that every
                // Listener and layer hears it whatever the order they are written in.
                self.act(&l.acts, true);
            }
        }
    }

    /// Carry out the changes of a Transition or Listener that fired. A trigger fires for
    /// one whole frame, so that every layer sees it: this one if a Listener fired it (it
    /// runs between frames), the next one if a Transition did (`next_frame`).
    fn act(&mut self, acts: &[Act], next_frame: bool) {
        for a in acts {
            if a.action == 4 {
                self.events.push(a.slot as u32);
                continue;
            }
            // (A script's: in a build that runs none, nothing.)
            if a.action == 5 {
                #[cfg(scripts)]
                self.perform(a.slot, next_frame);
                continue;
            }
            // (A Property changed: not settled, so that a `whenChanged` Bind, which has had
            // its turn in this advance, writes it at the next.)
            self.dirty = true;
            let v = &mut self.vm[a.slot];
            v.touched = true;
            match a.action {
                0 => v.num = a.value,
                1 => v.num = if v.num != 0.0 { 0.0 } else { 1.0 },
                2 if next_frame => v.pending = true,
                2 => v.fired = true,
                _ => v.num += a.value,
            }
            // An enum stays on one of its Options whatever was added to it.
            let options = self.def().vm[a.slot].options.len();
            if options > 0 {
                self.vm[a.slot].num = geom::within(self.vm[a.slot].num.round(), 0.0, (options - 1) as f32);
            }
        }
    }

    /// The animations a state plays: one in full, and for a blend state a second over it
    /// at a weight (the two that bracket the input's value).
    fn playing(&self, st: &State) -> (Option<usize>, Option<(usize, f32)>) {
        match st.kind {
            0 => (st.anim, None),
            4 if !st.blend.is_empty() => {
                let v = st.input.map_or(0.0, |s| self.vm[s].num);
                let hi = st.blend.iter().position(|b| b.1 >= v).unwrap_or(st.blend.len() - 1);
                let (a, b) = (st.blend[hi.saturating_sub(1)], st.blend[hi]);
                let w = if b.1 > a.1 { ((v - a.1) / (b.1 - a.1)).clamp(0.0, 1.0) } else { 1.0 };
                (Some(a.0), Some((b.0, w)))
            }
            _ => (None, None),
        }
    }

    /// The number a Bind gives the object from its Property.
    fn bound(&self, b: &crate::file::BindDef) -> f32 {
        shaped(b, self.vm[b.slot].num)
    }

    /// The value of the Property of Bind `i` as its script converts it, and of what kind
    /// that is (as a Property's `ty`); none where it has no script. A script that fails
    /// passes the value on. It is called when the Property changes, not every frame.
    #[cfg(scripts)]
    fn converted(&mut self, i: usize, b: &crate::file::BindDef, from: &crate::file::VmProp, to: Kind) -> Option<(VmVal, u32, bool)> {
        use crate::script::{Scripts, Value};
        let script = b.script?;
        let src = &self.vm[b.slot];
        match &self.converted[i] {
            Some((of, out, ty, made)) if *of == src.value() => return Some((out.clone(), *ty, *made)),
            _ => {}
        }
        let value = scripted(src, from);
        let file = self.file.clone();
        let (name, bytecode) = (file.objects[script as usize].str(p::NAME).unwrap_or("script"), file.scripts.get(&script)?);
        let (held, mut out, inputs) = (src.value(), src.clone(), self.script_inputs(&b.inputs));
        let vm = self.scripts.get_or_insert_with(|| Scripts::new(file.script_limits.clone()));
        let mut back = vm.call(i, name, bytecode, &inputs, "convert", value, &|| file.may_run(script));
        // What it gives back must be what the property holds: a text takes anything (a
        // number as a number is written), a color a number, the rest a number or a bool.
        if matches!(
            (&back, to),
            (Some(Value::Text(_)), Kind::Float | Kind::Uint | Kind::Bool | Kind::Enum(_) | Kind::Color) | (Some(Value::Bool(_)), Kind::Color)
        ) || (b.prop == p::D && matches!(back, Some(Value::Number(_) | Value::Bool(_))))
        {
            vm.said(format!(
                "{name}: convert gave back a {} for a {}",
                match back {
                    Some(Value::Text(_)) => "string",
                    Some(Value::Bool(_)) => "bool",
                    _ => "number",
                },
                // (A player has no property names: the key.)
                {
                    #[cfg(feature = "json")]
                    let what = schema::prop(b.prop).map_or("", |d| d.name).to_string();
                    #[cfg(not(feature = "json"))]
                    let what = b.prop.to_string();
                    what
                }
            ));
            back = None;
        }
        if matches!(back, Some(Value::Number(n)) if !n.is_finite()) {
            vm.said(format!("{name}: convert gave back a number that is not finite"));
            back = None;
        }
        // (A number is a number and a color, `0xAARRGGBB`, which wraps round: what it is
        // written to takes the one it holds.)
        let made = back.is_some();
        let ty = match back {
            Some(Value::Number(n)) => {
                (out.num, out.color) = (n as f32, n as i64 as u32);
                0
            }
            Some(Value::Bool(on)) => {
                out.num = f32::from(u8::from(on));
                1
            }
            Some(Value::Text(text)) => {
                out.text = text;
                4
            }
            None => from.ty,
        };
        self.converted[i] = Some((held, out.clone(), ty, made));
        Some((out, ty, made))
    }
    /// Writes into the Property of Bind `i` what its object holds, as its script's
    /// `reverseConvert` gives it back; false where it has no script. Where that gives back
    /// nothing the Property can hold, the Property stays as it is (what the object holds
    /// need not be of its kind). It is called when what the object holds changes.
    #[cfg(scripts)]
    fn reversed(&mut self, i: usize, b: &crate::file::BindDef, from: &crate::file::VmProp, held: &PVal) -> bool {
        use crate::script::{Scripts, Value};
        let Some(script) = b.script else { return false };
        let out = match &self.reversed[i] {
            Some((of, out)) if of == held => out.clone(),
            _ => {
                let value = match held {
                    PVal::F(x) => Value::Number(f64::from(*x)),
                    PVal::U(x) => Value::Number(f64::from(*x)),
                    PVal::C(color) => Value::Number(f64::from(*color)),
                    PVal::S(text) => Value::Text(text.clone()),
                    // (What a script is not given, it cannot turn round: the Property stays.)
                    _ => return true,
                };
                let file = self.file.clone();
                let (name, bytecode) = (file.objects[script as usize].str(p::NAME).unwrap_or("script"), file.scripts.get(&script));
                let inputs = self.script_inputs(&b.inputs);
                let (slot, vm) = (&self.vm[b.slot], self.scripts.get_or_insert_with(|| Scripts::new(file.script_limits.clone())));
                let (num, color, text) = slot.value();
                // What comes back must be what the Property holds: a number or a bool, a
                // color as a number, a string, an enum's Option by name or position.
                let out = match bytecode.and_then(|bytecode| vm.call(i, name, bytecode, &inputs, "reverseConvert", value, &|| file.may_run(script))) {
                    // (A number as the Bind shapes one on its way back; an enum's a position it has.)
                    Some(Value::Number(n)) if n.is_finite() && from.ty == 3 => Some((num, n as i64 as u32, text)),
                    Some(Value::Number(n)) if n.is_finite() && from.ty <= 1 => Some((shaped(b, n as f32), color, text)),
                    Some(Value::Number(n)) if from.ty == 5 && n.fract() == 0.0 && n >= 0.0 && (n as usize) < from.options.len() => {
                        Some((n as f32, color, text))
                    }
                    Some(Value::Bool(on)) if from.ty <= 1 => Some((f32::from(u8::from(on)), color, text)),
                    Some(Value::Text(said)) if from.ty == 4 => Some((num, color, said)),
                    Some(Value::Text(said)) if from.ty == 5 && from.options.contains(&said) => {
                        Some((from.options.iter().position(|o| *o == said).unwrap_or(0) as f32, color, text))
                    }
                    None => None,
                    Some(_) => {
                        vm.said(format!("{name}: reverseConvert gave back what the Property '{}' cannot hold", from.name));
                        None
                    }
                };
                self.reversed[i] = Some((held.clone(), out.clone()));
                out
            }
        };
        if let Some((num, color, text)) = out {
            let slot = &mut self.vm[b.slot];
            slot.touched |= (slot.num, slot.color, &slot.text) != (num, color, &text);
            (slot.num, slot.color, slot.text) = (num, color, text);
        }
        true
    }
    /// (A build without scripting runs none: a Bind with a script leaves its Property as it
    /// is, which need not be of its object's kind.)
    #[cfg(not(scripts))]
    fn reversed(&mut self, _: usize, b: &crate::file::BindDef, _: &crate::file::VmProp, _: &PVal) -> bool {
        b.script.is_some()
    }
    #[cfg(not(scripts))]
    fn converted(&mut self, _: usize, _: &crate::file::BindDef, _: &crate::file::VmProp, _: Kind) -> Option<(VmVal, u32, bool)> {
        None
    }

    /// The inputs of a Bind's, a Condition's or an Action's script as they are now: each a
    /// Property's value, or its own.
    #[cfg(scripts)]
    fn script_inputs(&self, inputs: &[crate::file::ScriptInput]) -> crate::script::Inputs {
        use crate::script::Value;
        let vm = &self.file.artboards[self.ab].vm;
        let value = |input: &crate::file::ScriptInput| match (input.slot, &input.text, input.color) {
            (Some(at), ..) => scripted(&self.vm[at], &vm[at]),
            (_, Some(text), _) => Value::Text(text.clone()),
            (_, _, Some(color)) => Value::Number(f64::from(color)),
            _ => Value::Number(f64::from(input.num)),
        };
        inputs.iter().map(|input| (input.name.clone(), value(input))).collect()
    }

    /// Whether Condition `c`'s script says it holds: its `evaluate()` gives back `true` (Rive's
    /// condition script). Its inputs are set on its `self` again, and its `update` called,
    /// where a Property behind one has changed since it last said. With this frame's time for
    /// scripts spent, it says what it said last, and the next frame asks it whatever is spent
    /// (none is starved, as a Bind's is not). Its `self` is keyed after the Binds', by its number.
    #[cfg(scripts)]
    fn evaluate(&mut self, c: &crate::file::Cond) -> bool {
        use crate::script::{Scripts, Value};
        let file = self.file.clone();
        let ab = &file.artboards[self.ab];
        let Some((used, bytecode)) = ab.uses.get(c.slot).and_then(|used| Some((used, file.scripts.get(&used.script)?))) else { return false };
        let (script, user) = (used.script, ab.binds.len() + c.slot);
        let (name, inputs) = (file.objects[script as usize].str(p::NAME).unwrap_or("script"), self.script_inputs(&used.inputs));
        let vm = self.scripts.get_or_insert_with(|| Scripts::new(file.script_limits.clone()));
        if let Some((_, said, waited)) = self.judged.get_mut(&user).filter(|_| vm.out_of_frame()) {
            if put_off(waited, self.frame) {
                self.dirty = true;
                return *said;
            }
        }
        if self.judged.get(&user).is_some_and(|(seen, ..)| *seen != inputs) {
            vm.feed(user, name, &inputs);
        }
        let holds = vm.call(user, name, bytecode, &inputs, "evaluate", Value::Bool(false), &|| file.may_run(script)) == Some(Value::Bool(true));
        self.judged.insert(user, (inputs, holds, 0));
        holds
    }

    /// Each shown ScriptedNode's script draws (`advance(seconds)`, then `draw(renderer)`), kept
    /// for the frame by node: true where one is shown (it goes on each frame, as Rive's does).
    /// Its inputs are set on its `self` again, and its `update` called, where one has changed.
    #[cfg(scripts)]
    fn draw_scripts(&mut self, dt: f32) -> bool {
        use crate::script::Scripts;
        let file = self.file.clone();
        let ab = &file.artboards[self.ab];
        let mut any = false;
        for &(n, i) in &ab.scripted {
            let Some((used, bytecode)) = ab.uses.get(i).and_then(|used| Some((used, file.scripts.get(&used.script)?))) else { continue };
            if !self.shown(n) {
                self.drawn.remove(&n);
                continue;
            }
            let (name, user, inputs) =
                (file.objects[used.script as usize].str(p::NAME).unwrap_or("script"), ab.binds.len() + i, self.script_inputs(&used.inputs));
            let vm = self.scripts.get_or_insert_with(|| Scripts::new(file.script_limits.clone()));
            // (With the frame's time for scripts spent, it shows what it drew last, and draws
            // the next frame whatever is spent: none is starved.)
            if let Some((.., waited)) = self.judged.get_mut(&user).filter(|_| vm.out_of_frame()) {
                if put_off(waited, self.frame) {
                    *self.late.entry(user).or_default() += dt;
                    any = true;
                    continue;
                }
            }
            let dt = dt + self.late.remove(&user).unwrap_or(0.0);
            if self.judged.get(&user).is_some_and(|(seen, ..)| *seen != inputs) {
                vm.feed(user, name, &inputs);
            }
            let drawn = vm.draw(user, name, bytecode, &inputs, dt, &|| file.may_run(used.script));
            // (Active while it runs: one the host keeps off draws nothing and settles.)
            any |= !vm.off(user);
            self.judged.insert(user, (inputs, false, 0));
            self.drawn.insert(n, drawn);
        }
        any
    }

    /// ScriptedLayout `n`'s (script use `i`) size, with `resize` none: what its script's
    /// `measure()` gives back, kept; with the frame's time for scripts spent, the one it gave
    /// last (and it is laid out again the next frame, whatever is spent). With `resize`, tells
    /// its `resize(size)`. Its inputs are set on its `self` again first where one changed.
    #[cfg(scripts)]
    fn script_size(&mut self, n: u32, i: usize, resize: Option<(f32, f32)>) -> Option<(f32, f32)> {
        use crate::script::Scripts;
        let file = self.file.clone();
        let ab = &file.artboards[self.ab];
        let (used, bytecode) = ab.uses.get(i).and_then(|used| Some((used, file.scripts.get(&used.script)?)))?;
        let (name, user, inputs) = (file.objects[used.script as usize].str(p::NAME).unwrap_or("script"), ab.binds.len() + i, self.script_inputs(&used.inputs));
        let vm = self.scripts.get_or_insert_with(|| Scripts::new(file.script_limits.clone()));
        if let Some(m) = self.measured.get_mut(&n).filter(|_| resize.is_none() && vm.out_of_frame()) {
            if put_off(&mut m.waited, self.frame) {
                self.moved = true;
                return Some(m.size);
            }
        }
        if self.judged.get(&user).is_some_and(|(seen, ..)| *seen != inputs) {
            vm.feed(user, name, &inputs);
        }
        let size = vm.size(user, name, bytecode, &inputs, resize, &|| file.may_run(used.script));
        if resize.is_none() {
            let m = self.measured.entry(n).or_default();
            (m.size, m.inputs, m.waited) = (size.unwrap_or_default(), inputs.clone(), 0);
        }
        self.judged.insert(user, (inputs, false, 0));
        size
    }

    /// What paint `c`'s ScriptedPathEffect (script use `i`) makes of the outline `verbs` (as
    /// `Drawn::verbs`), none where its script gives back nothing (or fails). It is asked again
    /// only where the outline or its inputs have changed; with the frame's time for scripts
    /// spent, it keeps what it made last, and is asked the next frame whatever is spent.
    #[cfg(scripts)]
    pub(crate) fn effect_of(&mut self, c: u32, i: usize, verbs: Vec<f32>) -> Option<Vec<f32>> {
        use crate::script::Scripts;
        let file = self.file.clone();
        let ab = &file.artboards[self.ab];
        let (used, bytecode) = ab.uses.get(i).and_then(|used| Some((used, file.scripts.get(&used.script)?)))?;
        let (name, user, inputs) = (file.objects[used.script as usize].str(p::NAME).unwrap_or("script"), ab.binds.len() + i, self.script_inputs(&used.inputs));
        // (By the bits: an outline with a NaN in it is the same outline.)
        let same = |given: &[f32]| given.iter().map(|n| n.to_bits()).eq(verbs.iter().map(|n| n.to_bits()));
        let kept = self.effected.get(&c);
        if let Some((_, made)) = kept.filter(|(given, _)| same(given) && self.judged.get(&user).is_some_and(|(seen, ..)| *seen == inputs)) {
            return made.clone();
        }
        let vm = self.scripts.get_or_insert_with(|| Scripts::new(file.script_limits.clone()));
        if let (Some((_, made)), Some((.., waited))) = (kept, self.judged.get_mut(&user)) {
            if vm.out_of_frame() && put_off(waited, self.frame) {
                self.dirty = true;
                return made.clone();
            }
        }
        let made = vm.effect(user, name, bytecode, &inputs, &verbs, &|| file.may_run(used.script));
        self.judged.insert(user, (inputs, false, 0));
        self.effected.insert(c, (verbs, made.clone()));
        made
    }

    /// How far a Key, or a Transition's fade, eased by script use `i` has gone at `t` (0 to 1):
    /// its script's `transform(t)` (Rive's interpolator), a finite number; else, or with this
    /// frame's time for scripts spent, `t` (at a constant rate). Its inputs are set on its
    /// `self` again, and its `update` called, where one has changed since it last ran.
    #[cfg(scripts)]
    fn interpolate(&mut self, i: usize, t: f32) -> f32 {
        use crate::script::{Scripts, Value};
        let file = self.file.clone();
        let ab = &file.artboards[self.ab];
        let Some((used, bytecode)) = ab.uses.get(i).and_then(|used| Some((used, file.scripts.get(&used.script)?))) else { return t };
        let (name, user, inputs) = (file.objects[used.script as usize].str(p::NAME).unwrap_or("script"), ab.binds.len() + i, self.script_inputs(&used.inputs));
        let vm = self.scripts.get_or_insert_with(|| Scripts::new(file.script_limits.clone()));
        // (One that waited a frame is asked the next whatever is spent: none is starved.)
        if let Some((.., waited)) = self.judged.get_mut(&user).filter(|_| vm.out_of_frame()) {
            if put_off(waited, self.frame) {
                self.dirty = true;
                return t;
            }
        }
        if self.judged.get(&user).is_some_and(|(seen, ..)| *seen != inputs) {
            vm.feed(user, name, &inputs);
        }
        let eased = vm.call(user, name, bytecode, &inputs, "transform", Value::Number(f64::from(t)), &|| file.may_run(used.script));
        self.judged.insert(user, (inputs, false, 0));
        match eased {
            Some(Value::Number(n)) if n.is_finite() => n as f32,
            _ => t,
        }
    }

    /// Runs Action `i`'s script (the artboard's script use `i`): its `performAction()`, which
    /// reads the view model as it is (`context:viewModel()`), and then what it wrote is written
    /// to the (first) Property of that name, where it can hold it (an enum's Option by name or position,
    /// a color as a number), and what it fired fires (`next_frame`, as a Transition's
    /// Action). What a Property cannot hold is said. Its inputs are set on its `self` again,
    /// and its `update` called, where one has changed since it last ran.
    #[cfg(scripts)]
    fn perform(&mut self, i: usize, next_frame: bool) {
        use crate::script::{Board, Scripts, Value};
        let file = self.file.clone();
        let ab = &file.artboards[self.ab];
        let Some((used, bytecode)) = ab.uses.get(i).and_then(|used| Some((used, file.scripts.get(&used.script)?))) else { return };
        let (name, user, inputs) = (file.objects[used.script as usize].str(p::NAME).unwrap_or("script"), ab.binds.len() + i, self.script_inputs(&used.inputs));
        let values = ab.vm.iter().zip(&self.vm).map(|(def, now)| (Arc::from(def.name.as_str()), def.ty as u8, scripted(now, def)));
        let mut board = Board { values: values.collect(), ..Board::default() };
        let vm = self.scripts.get_or_insert_with(|| Scripts::new(file.script_limits.clone()));
        if self.judged.get(&user).is_some_and(|(seen, ..)| *seen != inputs) {
            vm.feed(user, name, &inputs);
        }
        vm.act(user, name, bytecode, &inputs, &mut board, &|| file.may_run(used.script));
        self.judged.insert(user, (inputs, false, 0));
        for (field, value) in board.writes {
            let Some(k) = ab.vm.iter().position(|def| *def.name == *field) else { continue };
            let (def, now) = (&ab.vm[k], &mut self.vm[k]);
            let whole = |n: f64| (n.fract() == 0.0 && n >= 0.0 && (n as usize) < def.options.len()).then_some(n as f32);
            let (num, color, text) = match (def.ty, &value) {
                (0, Value::Number(n)) if n.is_finite() => (Some(*n as f32), None, None),
                (1, Value::Bool(on)) => (Some(f32::from(u8::from(*on))), None, None),
                (3, Value::Number(n)) if n.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(n) => (None, Some(*n as u32), None),
                (4, Value::Text(text)) => (None, None, Some(text.clone())),
                (5, Value::Text(option)) => (def.options.iter().position(|o| o == option).map(|at| at as f32), None, None),
                (5, Value::Number(n)) => (whole(*n), None, None),
                _ => (None, None, None),
            };
            if num.is_none() && color.is_none() && text.is_none() {
                vm.said(format!("{name}: performAction wrote what the Property '{field}' cannot hold"));
                continue;
            }
            now.num = num.unwrap_or(now.num);
            now.color = color.unwrap_or(now.color);
            now.text = text.unwrap_or_else(|| now.text.clone());
            (now.touched, self.dirty) = (true, true);
        }
        for field in board.fired {
            if let Some(now) = ab.vm.iter().position(|def| *def.name == *field && def.ty == 2).map(|k| &mut self.vm[k]) {
                (now.pending, now.fired) = (now.pending || next_frame, now.fired || !next_frame);
                (now.touched, self.dirty) = (true, true);
            }
        }
    }

    /// Where an input of Bind `i`'s script that a Property gives has changed: sets them on
    /// its `self` again (and its `update` is called), and its value is converted afresh.
    #[cfg(scripts)]
    fn feed(&mut self, i: usize, b: &crate::file::BindDef) {
        let Some(script) = b.script.filter(|_| b.inputs.iter().any(|input| input.slot.is_some())) else { return };
        // (Compared where they are: nothing is made of them in a frame they have not changed.)
        let mut slots = b.inputs.iter().filter_map(|input| input.slot);
        if let Some(seen) = &self.fed[i] {
            if slots.clone().zip(seen).all(|(at, held)| self.vm[at].value() == *held) {
                return;
            }
            let (file, now) = (self.file.clone(), self.script_inputs(&b.inputs));
            let name = file.objects[script as usize].str(p::NAME).unwrap_or("script");
            if let Some(vm) = self.scripts.as_mut() {
                vm.feed(i, name, &now);
            }
            // (Converted afresh; and on a Bind both ways, what the Property last wrote out is
            // still not turned back into it.)
            self.converted[i] = None;
            self.reversed[i] = self.synced[i].clone().filter(|_| b.dir == 2).map(|v| (v, None));
        }
        self.fed[i] = Some(slots.by_ref().map(|at| self.vm[at].value()).collect());
    }

    /// Whether Bind `i`'s script work (its inputs to feed, its value to convert) waits for the
    /// next frame: this frame's time for scripts is spent, and it did not wait in the frame
    /// before (so each goes at least every other frame, and none is starved by those before
    /// it). Put off, the Bind is not written in this frame (it keeps the value it had), and the
    /// frame says there is more to come, so that a host that waits for a change gives it the
    /// next.
    // ponytail: a Bind's `reverseConvert` is not put off (it runs where the object changed);
    // and a property both keyed and bound shows the key in a frame its Bind waits.
    #[cfg(scripts)]
    fn put_off(&mut self, i: usize, b: &crate::file::BindDef) -> bool {
        let spent = b.script.is_some() && self.scripts.as_ref().is_some_and(crate::script::Scripts::out_of_frame);
        let mut inputs = b.inputs.iter().filter_map(|input| input.slot);
        let fed = self.fed[i].as_ref().is_none_or(|seen| inputs.by_ref().zip(seen).all(|(at, held)| self.vm[at].value() == *held));
        let converted = b.dir == 1 || self.converted[i].as_ref().is_some_and(|c| c.0 == self.vm[b.slot].value());
        if !spent || std::mem::take(&mut self.waited[i]) || (fed && converted) {
            return false;
        }
        self.waited[i] = true;
        self.dirty = true;
        true
    }

    /// What the instance's scripts, and its nested artboards', said went wrong since this
    /// was last asked, oldest first (each instance's); none in a build without scripting.
    pub fn script_errors(&mut self) -> Vec<String> {
        #[cfg(not(scripts))]
        return Vec::new();
        #[cfg(scripts)]
        {
            let mut said =
                self.scripts.as_ref().map(|vm| std::mem::take(&mut *vm.said.lock().unwrap_or_else(std::sync::PoisonError::into_inner))).unwrap_or_default();
            for copy in self.nested.iter_mut().flat_map(|nest| nest.1.iter_mut()) {
                said.extend(copy.script_errors());
            }
            said
        }
    }

    /// What a Bind writes to where a Layout has scrolled, within how far it can go (once it
    /// has been laid out), as laying out would put it: what reads it back reads where it is,
    /// and it is not laid out again at every step for nothing.
    fn in_range(&self, l: u32, prop: u16, v: PVal) -> PVal {
        let (lo, far) = if (l as usize) < self.far.len() { self.ends(l) } else { (0.0, 0.0) };
        match (prop, v) {
            (p::SCROLLED, PVal::F(x)) if far > 0.0 => PVal::F(geom::within(x, lo, far)),
            (p::SCROLL_PROGRESS, PVal::F(x)) if far > 0.0 => PVal::F(geom::within(x, 0.0, 1.0)),
            (_, v) => v,
        }
    }

    /// True while a Bind that is `smooth` is still on its way. `early`: those that write
    /// `whenChanged`, which go before the keys; otherwise the rest.
    fn apply_binds(&mut self, dt: f32, early: bool) -> bool {
        let file = self.file.clone();
        let ab = &file.artboards[self.ab];
        let mut active = false;
        for (i, b) in ab.binds.iter().enumerate() {
            let Some(def) = schema::prop(b.prop).filter(|_| (b.when_changed && b.dir == 0) == early) else { continue };
            #[cfg(scripts)]
            if self.put_off(i, b) {
                continue;
            }
            #[cfg(scripts)]
            self.feed(i, b);
            let from = &ab.vm[b.slot];
            // (Through its script, where it has one: what that gives back, of its own kind.)
            // (A Bind that only writes back has no use for `convert`.)
            let converted = if b.dir == 1 { None } else { self.converted(i, b, from, def.kind) };
            let (src, ty) = converted.as_ref().map_or((&self.vm[b.slot], from.ty), |(value, ty, _)| (value, *ty));
            // (Both ways, a value the script did not make is not written to the object: the
            // Property need not be of its kind.)
            #[cfg(scripts)]
            let unmade = b.dir == 2 && converted.as_ref().is_some_and(|c| !c.2);
            #[cfg(not(scripts))]
            let unmade = false;
            let number = shaped(b, src.num);
            let mut v = match def.kind {
                Kind::Float => PVal::F(number),
                // (A color's alpha times `mul`, on its way to the object: a stop of a faded gradient.)
                Kind::Color if b.dir == 0 => PVal::C((src.color & 0x00ff_ffff) | (((src.color >> 24) as f32 * b.mul).round().clamp(0.0, 255.0) as u32) << 24),
                Kind::Color => PVal::C(src.color),
                // The text is built when the Property changes, not every frame.
                Kind::Str => match &self.texts[i] {
                    Some((of, made)) if *of == src.value() => made.clone(),
                    _ if b.prop == p::D => {
                        let made = PVal::P(Arc::new(parse_svg_path(&src.text).unwrap_or_default()));
                        self.texts[i] = Some((src.value(), made.clone()));
                        made
                    }
                    _ => {
                        let text: Arc<str> = match ty {
                            0 | 1 => fixed(number, b.decimals).into(),
                            5 => from.options.get(src.num as usize).cloned().unwrap_or_default(),
                            _ => src.text.clone(),
                        };
                        // The text is finished, and `{}` found and filled in, as bytes:
                        // `str::replacen`, and slicing a str at all, bring 10 KB of
                        // searching and error formatting into the wasm.
                        // (Finished and formatted on its way to the object: the other ways it is handed on as it is.)
                        let text = if b.dir == 0 { finished(text.as_bytes(), b, ty <= 1) } else { text.as_bytes().to_vec() };
                        let format = b.format.as_deref().filter(|_| b.dir == 0).map_or(&[][..], str::as_bytes);
                        let text: Arc<str> = match format.windows(2).position(|w| w == b"{}") {
                            Some(at) => String::from_utf8([&format[..at], &text, &format[at + 2..]].concat()),
                            None => String::from_utf8(text), // no format, or one without a hole
                        }
                        .unwrap_or_default()
                        .into();
                        self.texts[i] = Some((src.value(), PVal::S(text.clone())));
                        PVal::S(text)
                    }
                },
                Kind::Uint | Kind::Bool | Kind::Enum(_) => PVal::U(number.max(0.0) as u32),
                _ => continue,
            };
            // A number or a color that is `smooth` goes there in that many seconds, evenly,
            // from where it is when the Property changes (at first it is simply there).
            // ponytail: evenly; give the Bind an `interp` and its handles, as a Key has, if
            // an eased way there is wanted.
            // (Not a `count`: a list is as long as its Property says at once, `Instance::count`.)
            if b.smooth > 0.0 && b.dir == 0 && b.prop != p::COUNT && matches!(v, PVal::F(_) | PVal::C(_)) {
                // (Mixed from where it set off, by the time gone: a color that went a part
                // of what is left at each step would be made whole each time, and stand. It
                // sets off from what the object holds: what it wrote, or what keys wrote over
                // a `whenChanged` one since; one that writes after the keys sets off from where
                // it was on its way, which they have written over.)
                let (set_off, to, gone) = self.eased[i].take().unwrap_or((v.clone(), v.clone(), b.smooth));
                let part = |gone: f32| (gone / b.smooth).min(1.0);
                let (set_off, gone) = match to == v {
                    true => (set_off, gone + dt),
                    false => {
                        (self.get(b.node, b.prop).filter(|_| b.when_changed).cloned().unwrap_or_else(|| mixed(Some(&set_off), to, part(gone), b.prop)), dt)
                    }
                };
                active |= gone < b.smooth;
                let at = mixed(Some(&set_off), v.clone(), part(gone), b.prop);
                self.eased[i] = Some((set_off, v, gone));
                v = at;
            }
            // The other way: what the object holds goes into the Property.
            let to_source = |this: &mut Instance| {
                // (Nothing was ever set there: the property is at its default.)
                let held = this.get(b.node, b.prop).cloned().unwrap_or(match def.kind {
                    Kind::Color => PVal::C(schema::DEFAULT_COLOR),
                    Kind::Str => PVal::S("".into()),
                    _ => PVal::F(schema::default(b.prop)),
                });
                if this.reversed(i, b, from, &held) {
                    return;
                }
                let slot = &mut this.vm[b.slot];
                let was = (slot.num, slot.color, slot.text.as_ptr());
                match held {
                    PVal::F(x) => slot.num = shaped(b, x),
                    PVal::U(x) => slot.num = shaped(b, x as f32),
                    PVal::C(x) => slot.color = x,
                    PVal::S(x) => slot.text = x,
                    _ => {}
                }
                // (Written where it changes, as a key is.)
                slot.touched |= was != (slot.num, slot.color, slot.text.as_ptr());
            };
            match b.dir {
                // (`whenChanged`: only when what it writes changes, so that what keys it in between
                // stays, as Rive's bind writes when its Property changes.)
                // ponytail: what it writes, not its Property: a change that rounds or limits to the
                // same value writes nothing (Rive's writes it again); keep the Property's value too if that bites.
                0 if b.when_changed && self.synced[i].as_ref() == Some(&v) => {}
                0 => {
                    if b.when_changed {
                        self.synced[i] = Some(v.clone());
                    }
                    let v = self.in_range(b.node, b.prop, v);
                    self.set(b.node, b.prop, v);
                }
                1 => to_source(self),
                // Two-way: the side that changed since the last frame wins, the Property first.
                // (Nor is the Property written from the object: nothing moves till it is made.)
                _ if self.synced[i].as_ref() != Some(&v) && unmade => {}
                _ if self.synced[i].as_ref() != Some(&v) => {
                    self.set(b.node, b.prop, v.clone());
                    // (What the Property wrote is not turned back into it.)
                    #[cfg(scripts)]
                    if b.script.is_some() {
                        self.reversed[i] = Some((v.clone(), None));
                    }
                    self.synced[i] = Some(v);
                }
                _ => {
                    to_source(self);
                    self.synced[i] = self.get(b.node, b.prop).cloned();
                }
            }
        }
        active
    }

    pub(crate) fn local_matrix(&self, n: u32) -> Mat {
        Mat::trs(self.f(n, p::X), self.f(n, p::Y), self.f(n, p::ROTATION), self.f(n, p::SCALE_X), self.f(n, p::SCALE_Y))
    }

    fn update_world(&mut self) {
        let file = self.file.clone();
        let ab = &file.artboards[self.ab];
        if !ab.layouts.is_empty() {
            self.lay_out(ab);
        }
        // With Constraints, a second pass applies them, each node after what it follows
        // (`Artboard::order`); what follows each other in a ring reads the first pass.
        // A skinned Path's outline follows its bones: Constraints that read it in the second
        // pass, and the next draw, work it out afresh.
        for skin in &ab.skins {
            self.geo[skin.path as usize] = None;
        }
        // A Text that a `transform` Constraint puts something at a point of is measured by
        // the box of its lines: they are set before the Constraints (drawing sets the rest,
        // and skips these). One set along a path waits for where that path is.
        if cfg!(feature = "text") && !ab.order.is_empty() {
            for c in (0..ab.nodes.len() as u32).filter(|c| ab.nodes[*c as usize].ty == t::CONSTRAINT) {
                let text = self.node_ref(c, p::TARGET).filter(|n| self.u(c, p::CONSTRAIN) == 3 && ab.nodes[*n as usize].ty == t::TEXT_NODE);
                if let Some(text) = text.filter(|n| self.node_ref(*n, p::FOLLOW).is_none() && self.geo[*n as usize].is_none()) {
                    self.lay_text(text);
                }
            }
        }
        // What `ik` Constraints turn each bone by, in degrees (only the second pass has any): the
        // chain whose tip it is, and those it is further up in.
        let mut turned = vec![[0.0; 2]; ab.order.len()];
        for pass in 0..=usize::from(!ab.order.is_empty()) {
            for at in 0..ab.nodes.len() {
                let i = if pass == 1 { ab.order[at] as usize } else { at };
                self.world[i] = self.placed(ab, i, &turned);
                if pass == 1 {
                    for &c in ab.nodes[i].children.iter().filter(|c| ab.nodes[**c as usize].ty == t::CONSTRAINT) {
                        match self.u(c, p::CONSTRAIN) {
                            6 => self.reach(ab, c, i, &mut turned),
                            _ => self.world[i] = self.constrained(c, self.world[i]),
                        }
                    }
                }
            }
        }
        // Without the text feature a Text has no outline to refresh.
        if cfg!(feature = "text") {
            self.refresh_bent(ab);
        }
        // (A caret brought into view moves what is around it: worked out again.)
        #[cfg(feature = "text")]
        if self.keep.take().is_some_and(|n| self.keep_caret(ab, n)) {
            self.update_world();
        }
    }

    /// The Layout that scrolls nearest around TextInput `n`, its way (across for one line, down
    /// for many), scrolled as little as brings its caret into view, as Rive's TextInput does its
    /// scroll viewport: true where it moved. Not one that something else says where it is.
    // ponytail: as the caret moves, not as a press is dragged past the Layout's edge (Rive's
    // scrolls on toward it, faster the further it is): scroll toward the pointer at each step
    // while `selecting` is 2, as Rive's `advanceDrag`, if that matters.
    #[cfg(feature = "text")]
    fn keep_caret(&mut self, ab: &Artboard, n: u32) -> bool {
        let mut l = ab.nodes[n as usize].parent;
        while l != NONE && !(ab.nodes[l as usize].ty == t::LAYOUT && self.u(l, p::SCROLL) != 0) {
            l = ab.nodes[l as usize].parent;
        }
        let tall = l != NONE && self.tall(l);
        if l == NONE || tall != (self.u(n, p::MULTILINE) != 0) || self.driven(l) || self.editing.as_ref().is_none_or(|e| e.0 != n) {
            return false;
        }
        if self.geo[n as usize].is_none() {
            self.lay_input(n);
        }
        let Some(back) = self.world[l as usize].invert() else { return false };
        let ([x, top, bottom], m) = (self.caret, back.mul(&self.world[n as usize]));
        let (a, b) = (m.apply(pt(x, top)), m.apply(pt(x, bottom)));
        // (Where it is along the Layout, from its start, and the room it shows within its padding:
        // a caret is a unit wide.)
        let ((lo, hi), room) = if tall { ((a.y.min(b.y), a.y.max(b.y)), self.sizes[l as usize].1) } else { ((a.x, a.x + 1.0), self.sizes[l as usize].0) };
        let ((lead, _), (both, _)) = self.sides(l, [p::PADDING, p::PADDING_LEFT, p::PADDING_TOP, p::PADDING_RIGHT, p::PADDING_BOTTOM], tall);
        let (first, last) = (lead, room - (both - lead));
        let at = self.f(l, p::SCROLLED);
        let to = if lo < first {
            at + lo - first
        } else if hi > last {
            at + hi - last
        } else {
            return false;
        };
        let (start, far) = self.ends(l);
        let to = geom::within(to, start, far);
        self.glide.retain(|going| going.0 != l);
        self.scroll_to(l, to);
        to != at
    }

    /// The outlines of `n` and of what is inside it and drawn, through `m`: what a Layout
    /// measures. A Text counts for the box of its lines, whatever its letters are; one
    /// set along a path takes no room (where it is does not depend on where it is put).
    // ponytail: a Bone inside a Bone is taken where its x / y put it, not at its parent's far end.
    fn outlines(&self, ab: &Artboard, n: u32, m: &Mat, out: &mut Vec<Contour>) {
        let node = &ab.nodes[n as usize];
        let mut cs = match node.ty {
            t::TEXT_NODE if self.node_ref(n, p::FOLLOW).is_some() || !cfg!(feature = "text") => Vec::new(),
            // (A TextInput by its box too: an empty one has room to be typed into.)
            t::TEXT_NODE | t::TEXT_INPUT => {
                let b = self.lines[n as usize];
                vec![Contour { pts: vec![pt(b[0], b[1]), pt(b[2], b[1]), pt(b[2], b[3]), pt(b[0], b[3])], closed: true }]
            }
            t::SHAPE | t::IMAGE | t::MODEL | t::LAYOUT | t::SCRIPTED_LAYOUT => self.contours(n, 0.25),
            // The box around every copy, from where the first stands.
            t::NESTED_ARTBOARD => {
                let (mut w, mut h, mut any) = (0f32, 0f32, false);
                for (_, copies) in self.nested.iter().filter(|nest| nest.0 == n) {
                    for (c, at) in copies.iter().zip(self.spots(n, copies)) {
                        (w, h, any) = (w.max(at.tx + c.width()), h.max(at.ty + c.height()), true);
                    }
                }
                if any {
                    vec![Contour { pts: vec![pt(0.0, 0.0), pt(w, 0.0), pt(w, h), pt(0.0, h)], closed: true }]
                } else {
                    Vec::new()
                }
            }
            _ => Vec::new(),
        };
        geom::transform_contours(&mut cs, m);
        out.extend(cs);
        if node.ty != t::LAYOUT {
            for &c in self.drawn_children(ab, n).iter() {
                self.outlines(ab, c, &m.mul(&self.local_matrix(c)), out);
            }
        }
    }

    /// The sides of `n` by `keys` (all, left, top, right, bottom: its padding or its
    /// margins): before it and both together, each along and across a `column`'s flow.
    #[inline(never)]
    fn sides(&self, n: u32, keys: [u16; 5], column: bool) -> ((f32, f32), (f32, f32)) {
        let side = |key: u16| self.f(n, keys[0]) + self.f(n, key);
        let (lead, sum) = ((side(keys[1]), side(keys[2])), (side(keys[1]) + side(keys[3]), side(keys[2]) + side(keys[4])));
        if column {
            ((lead.1, lead.0), (sum.1, sum.0))
        } else {
            (lead, sum)
        }
    }

    /// Arrange what is inside every Layout: `sizes` (what each Layout came to) and `slots`
    /// (where each child goes, to which its own x / y are added).
    // ponytail: every Layout is arranged again whenever anything in the artboard moved (a
    // change of only a color or an opacity is not: `moved`),
    // and the boxes of its children are measured by flattening their outlines; remember
    // what each depends on if a scene with many Layouts shows this in a profile. A
    // skinned Path is measured as it was last drawn. Lines of a wrapping Layout are packed
    // together across the flow (at the start, the middle or the end: `alignContent`, never
    // spread out); only Layouts grow, shrink or stretch, and only upright ones.
    fn lay_out(&mut self, ab: &Artboard) {
        self.sizes.clear();
        self.sizes.resize(ab.nodes.len(), (0.0, 0.0));
        self.slots = self.sizes.clone();
        self.far.clear();
        self.far.resize(ab.nodes.len(), 0.0);
        self.part.resize(ab.nodes.len(), 0.0);
        self.index.resize(ab.nodes.len(), 0.0);
        self.laps.clear();
        self.laps.resize(ab.nodes.len(), 0.0);
        self.starts.clear();
        self.starts.resize(ab.nodes.len(), f32::INFINITY);
        // A ScriptedLayout is the size its script measures.
        // ponytail: not limited by the room its Layout has (Rive's measure is told it, and
        // keeps to it where the Layout's size is known); pass the room in if a file needs it.
        #[cfg(scripts)]
        for &(n, i) in &ab.scripted {
            if ab.nodes[n as usize].ty == t::SCRIPTED_LAYOUT {
                self.sizes[n as usize] = self.script_size(n, i, None).unwrap_or_default();
            }
        }
        // Texts are measured by their lines: lay out the ones that changed (once: the
        // outlines are kept for drawing).
        for n in 0..ab.nodes.len() {
            if cfg!(feature = "text") && ab.nodes[n].ty == t::TEXT_NODE && self.geo[n].is_none() {
                self.lay_text(n as u32);
            }
            #[cfg(feature = "text")]
            if ab.nodes[n].ty == t::TEXT_INPUT && self.geo[n].is_none() {
                self.lay_input(n as u32);
            }
        }
        // Along the flow and across it: (x, y) for a row, (y, x) for a column.
        let axes = |column: bool, v: (f32, f32)| if column { (v.1, v.0) } else { v };
        // The children that take room, with the box of each as its parent sees it: its
        // own, turned and scaled as the child is, but not moved by its x / y.
        let boxed = |this: &Instance, c: u32| {
            let mut cs = Vec::new();
            this.outlines(ab, c, &Mat { tx: 0.0, ty: 0.0, ..this.local_matrix(c) }, &mut cs);
            geom::bounds(&cs)
        };
        // The padding of a Layout before its children and on both sides together, each along and across.
        let pads =
            |this: &Instance, l: u32, column: bool| this.sides(l, [p::PADDING, p::PADDING_LEFT, p::PADDING_TOP, p::PADDING_RIGHT, p::PADDING_BOTTOM], column);
        // A child's margins, the same way.
        let margins =
            |this: &Instance, c: u32, column: bool| this.sides(c, [p::MARGIN, p::MARGIN_LEFT, p::MARGIN_TOP, p::MARGIN_RIGHT, p::MARGIN_BOTTOM], column);
        // A width or a height kept within the Layout's least and most (the most wins),
        // and a size kept so both ways.
        let fit = |this: &Instance, l: u32, v: f32, tall: bool| {
            let (least, most) = if tall { (p::MIN_HEIGHT, p::MAX_HEIGHT) } else { (p::MIN_WIDTH, p::MAX_WIDTH) };
            v.max(this.f(l, least)).min(this.f(l, most))
        };
        let bounded = |this: &Instance, l: u32, (w, h): (f32, f32)| (fit(this, l, w, false), fit(this, l, h, true));
        // The size along its flow that placing gave a Layout that wraps, where that is
        // not the size it was sized with: a parent's `grow` or `stretch` (0: none yet).
        // Its lines break there, so everything is sized once more.
        // ponytail: twice at most. A Layout that is sized by how such a child wrapped
        // and in turn decides that child's size would need a third round.
        let mut given = vec![0.0f32; ab.nodes.len()];
        for _ in 0..2 {
            let (mut items, mut again) = (Vec::new(), false);
            // Sizes, from the inside out: a Layout without a width (or height) of its own is
            // as large as what it holds.
            for &l in ab.layouts.iter().rev() {
                let (column, gap) = (self.u(l, p::FLOW) == 1, self.f(l, p::GAP));
                let pad = pads(self, l, column).1;
                let own = axes(column, (self.f(l, p::WIDTH), self.f(l, p::HEIGHT)));
                // Its lines: one, unless it wraps and has a size along the flow (its own,
                // or the one it was given), where a child that does not fit starts the
                // next. `line` is the one being filled, with a gap after each child;
                // `done` is the lines before it, across; `flat` is all of it on one line.
                // The size along the flow that the lines break at: what it was given, else
                // its own, else (fitting its content) all the room it may take.
                let wide = if given[l as usize] > 0.0 { given[l as usize] } else { fit(self, l, if own.0 > 0.0 { own.0 } else { f32::INFINITY }, column) };
                let room = if self.u(l, p::WRAP) != 0 && wide > 0.0 { wide - pad.0 } else { f32::INFINITY };
                let (mut held, mut ends, mut done, mut line, mut flat) = (Vec::new(), Vec::new(), 0.0f32, (0.0f32, 0.0f32), 0.0f32);
                for &c in &ab.nodes[l as usize].draws {
                    if self.u(c, p::ABSOLUTE) != 0 {
                        continue;
                    }
                    let Some(b) = boxed(self, c) else { continue };
                    let around = margins(self, c, column).1;
                    let size = axes(column, (b[2] - b[0] + around.0, b[3] - b[1] + around.1));
                    if held.len() > ends.last().copied().unwrap_or(0) && line.0 + size.0 > room {
                        ends.push(held.len());
                        (done, line) = (done + line.1 + gap, (0.0, 0.0));
                    }
                    (line, flat) = ((line.0 + size.0 + gap, line.1.max(size.1)), flat + size.0 + gap);
                    held.push((c, b));
                }
                ends.push(held.len());
                // What it holds: all of it along (a Layout that wraps is not sized by where its lines broke), its lines across.
                let hug = (flat - if held.is_empty() { 0.0 } else { gap }, done + line.1);
                let size = (if own.0 > 0.0 { own.0 } else { (hug.0 + pad.0).max(0.0) }, if own.1 > 0.0 { own.1 } else { (hug.1 + pad.1).max(0.0) });
                self.sizes[l as usize] = bounded(self, l, axes(column, size));
                items.push((held, ends, axes(column, self.sizes[l as usize]).0, hug.1));
            }
            // Places, from the outside in: a Layout's size is final once its parent has placed it.
            for (&l, (held, ends, sized, lines)) in ab.layouts.iter().zip(items.iter().rev()) {
                let (column, gap, justify, align) = (self.u(l, p::FLOW) == 1, self.f(l, p::GAP), self.u(l, p::JUSTIFY), self.u(l, p::ALIGN_ITEMS));
                let (lead, pad) = pads(self, l, column);
                let (room, wraps) = (axes(column, self.sizes[l as usize]), self.u(l, p::WRAP) != 0);
                if wraps && room.0 != *sized {
                    (given[l as usize], again) = (room.0, true);
                }
                let room = (room.0 - pad.0, room.1 - pad.1);
                // How much larger a child Layout is in its parent than in itself, along and
                // across the flow: None for one that is not a Layout, or is turned (it keeps its size).
                let scale = |this: &Instance, c: u32| {
                    let by = axes(column, (this.f(c, p::SCALE_X).abs(), this.f(c, p::SCALE_Y).abs()));
                    (ab.nodes[c as usize].ty == t::LAYOUT && this.f(c, p::ROTATION) == 0.0 && by.0 > 0.0 && by.1 > 0.0).then_some(by)
                };
                // One that scrolls starts its content at the start however it is justified,
                // and `over` is how much longer its line is than its room.
                let (scrolls, mut over) = (self.u(l, p::SCROLL) != 0, 0.0f32);
                let (mut from, mut top) = (0, lead.1);
                // The lines of one that wraps go from the start across, or (`alignContent`) as
                // far on as puts them all in the middle of the room or against its end.
                // (Into the room to spare only: lines that overflow start at the start, so that
                // one that scrolls can be scrolled to all of them.)
                if wraps {
                    top += (room.1 - lines).max(0.0) * [0.0, 0.5, 1.0][self.u(l, p::ALIGN_CONTENT).min(2) as usize];
                }
                for &end in ends {
                    let line = &held[from..end];
                    from = end;
                    // The room to spare along the flow, the `grow` of the Layouts that share
                    // it, and the room across: all of it, or in a Layout that wraps what
                    // the largest child on this line takes.
                    let (mut spare, mut shares, mut tall) = (room.0 - gap * line.len().saturating_sub(1) as f32, 0.0, 0.0f32);
                    for &(c, b) in line {
                        let around = margins(self, c, column).1;
                        let size = axes(column, (b[2] - b[0], b[3] - b[1]));
                        (spare, tall) = (spare - size.0 - around.0, tall.max(size.1 + around.1));
                        if scale(self, c).is_some() {
                            shares += self.f(c, p::GROW).max(0.0);
                        }
                    }
                    if !wraps {
                        tall = room.1;
                    }
                    over = -spare;
                    if scrolls {
                        spare = spare.max(0.0);
                    }
                    // The room to spare shared out (to those that `grow`, or taken from those that
                    // `shrink`, by their size), as Rive's Yoga does in two passes: one that a share
                    // would take past its least or most, or below its own padding, is held there
                    // and the rest shared among the others; what is left is `justify`'s.
                    let (grows, shrinks) = (spare > 0.0 && shares > 0.0, spare < 0.0);
                    // (Each one's size along, in the parent's units, and its part of the total: none
                    // where there is nothing to share.)
                    let flex = |this: &Instance, c: u32| -> Option<(f32, f32, f32)> {
                        let by = scale(this, c)?.0;
                        let basis = axes(column, this.sizes[c as usize]).0 * by;
                        let part = if grows { this.f(c, p::GROW).max(0.0) } else { this.f(c, p::SHRINK).max(0.0) * basis * f32::from(u8::from(shrinks)) };
                        (part > 0.0).then_some((basis, part, by))
                    };
                    let mut total: f32 = line.iter().filter_map(|&(c, _)| flex(self, c)).map(|f| f.1).sum();
                    // (Where a size lands, kept to its least and most and its padding: Yoga's.)
                    let bound = |this: &Instance, c: u32, v: f32, by: f32| fit(this, c, v / by, column).max(pads(this, c, column).1 .0) * by;
                    let mut sized = vec![None; line.len()];
                    if total > 0.0 {
                        let mut given = 0.0;
                        for (k, &(c, _)) in line.iter().enumerate() {
                            let Some((basis, part, by)) = flex(self, c) else { continue };
                            let wants = basis + spare / total * part;
                            let gets = bound(self, c, wants, by);
                            if wants != gets {
                                (given, sized[k]) = (given + gets - basis, Some(gets));
                                total -= part;
                            }
                        }
                        let free = spare - given;
                        for (k, &(c, _)) in line.iter().enumerate() {
                            let Some((basis, part, by)) = flex(self, c) else { continue };
                            let size = sized[k].unwrap_or_else(|| if total > 0.0 { bound(self, c, basis + free / total * part, by) } else { basis });
                            (sized[k], spare) = (Some(size / by), spare - (size - basis));
                        }
                    }
                    let between = if justify == 3 && line.len() > 1 { gap + spare.max(0.0) / (line.len() - 1) as f32 } else { gap };
                    let mut at = lead.0 + [0.0, spare * 0.5, spare, 0.0][justify.min(3) as usize];
                    for (k, &(c, mut b)) in line.iter().enumerate() {
                        let (lead_m, around) = margins(self, c, column);
                        if let Some(by) = scale(self, c) {
                            // Its share of the room to spare, and with `stretch` all of the room across.
                            let mut size = axes(column, self.sizes[c as usize]);
                            size.0 = sized[k].unwrap_or(size.0);
                            if align == 3 {
                                size.1 = ((tall - around.1) / by.1).max(0.0);
                            }
                            self.sizes[c as usize] = bounded(self, c, axes(column, size));
                            b = boxed(self, c).unwrap_or(b);
                        }
                        let (low, size) = (axes(column, (b[0], b[1])), axes(column, (b[2] - b[0] + around.0, b[3] - b[1] + around.1)));
                        let across = top + [0.0, (tall - size.1) * 0.5, tall - size.1, 0.0][align.min(3) as usize];
                        self.slots[c as usize] = axes(column, (at + lead_m.0 - low.0, across + lead_m.1 - low.1));
                        self.starts[c as usize] = if wraps { top - lead.1 } else { at + lead_m.0 - lead.0 };
                        at += size.0 + between;
                    }
                    top += tall + gap;
                }
                // One that is `absolute` stands, each way, from the start (with its margin, and
                // as it always has), against the end, or where the flow puts what it holds.
                let (inner_lead, inner_sum) = pads(self, l, false);
                let (w, h) = self.sizes[l as usize];
                for &c in &ab.nodes[l as usize].draws {
                    if self.u(c, p::ABSOLUTE) == 0 || ab.nodes[c as usize].ty != t::LAYOUT {
                        continue;
                    }
                    let Some(b) = boxed(self, c) else { continue };
                    let ((ml, mt), (mw, mh)) = margins(self, c, false);
                    // (Across: `justify` in a row and `alignItems` in a column; down the other. Alone,
                    // spread out (3) or stretched (3) is at the start.)
                    let how = |key: u16, flowed: bool| (self.u(c, key), [0.0, 0.5, 1.0, 0.0][[justify, align][usize::from(column != flowed)].min(3) as usize]);
                    self.slots[c as usize] = (
                        stands(how(p::PLACE_X, false), [b[0], b[2], w, inner_lead.0, inner_sum.0, ml, mw]),
                        stands(how(p::PLACE_Y, true), [b[1], b[3], h, inner_lead.1, inner_sum.1, mt, mh]),
                    );
                }
                if scrolls {
                    // What does not fit, along the flow or (lines, in one that wraps) across
                    // it, is how far it can go. (Under half a unit is what rounding leaves,
                    // not something to scroll.)
                    let far = if wraps { top - gap - lead.1 - room.1 } else { over };
                    self.far[l as usize] = if far > 0.5 { far } else { 0.0 };
                    // (One that goes round goes on without end, a time round its content and a gap.)
                    let lap = if self.u(l, p::LOOPS) != 0 && !wraps { room.0 + over + gap } else { 0.0 };
                    self.laps[l as usize] = lap;
                    if lap > 0.0 {
                        self.far[l as usize] = f32::INFINITY;
                    }
                }
            }
            if !again {
                break;
            }
        }
        // How far each one that scrolls has gone, now that everything has its size: its
        // children move back by that much.
        for &l in &ab.layouts {
            if self.u(l, p::SCROLL) == 0 {
                continue;
            }
            // Where each line of its children starts, and the first child of each (one in a row
            // that wraps is its line's first).
            // (Every child counts, as in Rive's list: one placed `absolute`, which starts nowhere, too.)
            // ponytail: in the order they are laid out, which is the order they start in but where
            // a margin below 0 puts one before the last; sorted by where they start, if one does.
            let mut lines: Vec<(f32, usize)> =
                ab.nodes[l as usize].draws.iter().enumerate().map(|(at, c)| (self.starts[*c as usize], at)).filter(|line| line.0.is_finite()).collect();
            lines.dedup_by_key(|line| line.0);
            // (After the last line of one that goes round comes its first again, a time on, as
            // the child after the last in its flow.)
            let lap = self.laps[l as usize];
            let count = ab.nodes[l as usize].draws.iter().rposition(|c| self.starts[*c as usize].is_finite()).map_or(0, |at| at + 1);
            if let Some(&(start, _)) = lines.first().filter(|_| lap > 0.0) {
                lines.push((start + lap, count));
            }
            let index = self.f(l, p::SCROLL_INDEX);
            if index != self.index[l as usize] && index.is_finite() && !lines.is_empty() {
                // `scrollIndex` was set since it was last written here: to that child's line, and
                // so far toward the next (of one that goes round, so many times round first).
                let laps = if lap > 0.0 && count > 0 { (index / count as f32).floor() } else { 0.0 };
                let index_in = index - laps * count as f32;
                let (start, first) = lines[lines.iter().rposition(|line| line.1 as f32 <= index_in).unwrap_or(0)];
                let to = lines
                    .iter()
                    .find(|line| line.1 > first)
                    .map_or(start, |&(next, then)| start + (index_in - first as f32) / (then - first) as f32 * (next - start));
                let (lo, far) = self.ends(l);
                self.scroll_to(l, geom::within(to + laps * lap, lo, far));
                self.index[l as usize] = index;
            }
            let (far, part) = (self.far[l as usize], self.f(l, p::SCROLL_PROGRESS));
            let set = part != self.part[l as usize];
            if set && far > 0.0 && far.is_finite() && (0.0..=1.0).contains(&part) {
                // `scrollProgress` was set since it was last written here: it says where,
                // and is left as it was said (what set it finds it so, and the scene settles).
                self.part[l as usize] = part;
                self.set(l, p::SCROLLED, PVal::F(part * far));
            } else if (set || far <= 0.0 || self.f(l, p::SCROLLED) != self.part[l as usize] * far) && !self.stretched(l) {
                // The properties are kept to where the content is, so that what reads them
                // (a Bind both ways, for a host that adds to it) never has to unwind them.
                // (Where it is where it was said to be, what was said is left alone; not
                // where there is nothing to scroll, which is no part of the way.)
                let lo = self.ends(l).0;
                self.scroll_to(l, geom::within(if set && far.is_finite() { part * far } else { self.f(l, p::SCROLLED) }, lo, far));
            }
            let (gone, down) = (self.f(l, p::SCROLLED), self.tall(l));
            // (Of one that goes round: where in a time round, from where it starts.)
            // ponytail: `scrolled` grows without end in f32: past about a million units a
            // carousel's children move in steps; fold it into a time round while nothing holds
            // it, if a marquee runs that long.
            let round = |at: f32| if lap > 0.0 { at - (at / lap).floor() * lap } else { at };
            // (What `scrollIndex` says of where it is now; before the first's start, of one that
            // goes round, the stretch after the last.)
            if let Some(&(first_start, _)) = lines.first() {
                let at = round(gone);
                let at = if lap > 0.0 && at < first_start { at + lap } else { at };
                let i = lines.iter().rposition(|line| line.0 <= at).unwrap_or(0);
                let (start, first) = lines[i];
                // (None below 0: where the first starts further in, a margin, or `justify`.)
                let next = lines.get(i + 1).copied();
                let index = (first as f32 + next.map_or(0.0, |(next, then)| (at - start) / (next - start) * (then - first) as f32)).max(0.0);
                self.index[l as usize] = index;
                self.set(l, p::SCROLL_INDEX, PVal::F(index));
            }
            // (Round: each child in the time round that ends at the box's far side, inside its
            // padding, where what it holds starts.)
            let pad = self.sides(l, [p::PADDING, p::PADDING_LEFT, p::PADDING_TOP, p::PADDING_RIGHT, p::PADDING_BOTTOM], down).0 .0;
            let shown = if down { self.sizes[l as usize].1 } else { self.sizes[l as usize].0 } - pad;
            for &c in &ab.nodes[l as usize].draws {
                let start = self.starts[c as usize];
                if start.is_finite() {
                    let slot = &mut self.slots[c as usize];
                    let by = if lap > 0.0 { shown - lap + round(start - gone - shown) - start } else { -gone };
                    *(if down { &mut slot.1 } else { &mut slot.0 }) += by;
                }
            }
        }
        // A scroll bar's thumb, along the way what it names scrolls: in its track's box (inside
        // its padding), as far along as that has gone, as long as the part of it that shows.
        self.bars.clear();
        for &t in &ab.layouts {
            // (Not of one that goes round: it has no ends to be between.)
            let Some(l) = self.node_ref(t, p::SCROLL_BAR).filter(|l| self.laps[*l as usize] == 0.0) else { continue };
            let track = ab.nodes[t as usize].parent;
            if track == NONE || ab.nodes[track as usize].ty != t::LAYOUT {
                continue;
            }
            let down = self.tall(l);
            let along = |v: (f32, f32)| if down { v.1 } else { v.0 };
            let (lead, both) = self.sides(track, [p::PADDING, p::PADDING_LEFT, p::PADDING_TOP, p::PADDING_RIGHT, p::PADDING_BOTTOM], down);
            let (room, shown) = (along(self.sizes[track as usize]) - both.0, along(self.sizes[l as usize]));
            // ponytail: sized after what is inside it was laid out, at its own size: a thumb of
            // Fills and Strokes; lay it out again if one holds more.
            let (own, far) = (self.u(t, p::OWN_LENGTH) != 0, self.far[l as usize]);
            let long = if own { along(self.sizes[t as usize]) } else { room * shown / (shown + far).max(f32::MIN_POSITIVE) };
            // (Its box from its start, after its margin, its own x or y added after: taken off.)
            let (margin, margins) = self.sides(t, [p::MARGIN, p::MARGIN_LEFT, p::MARGIN_TOP, p::MARGIN_RIGHT, p::MARGIN_BOTTOM], down);
            let own_at = self.f(t, if down { p::Y } else { p::X });
            let (start, way) = (lead.0 + margin.0, (room - long - margins.0).max(0.0));
            let at = start + self.part[l as usize] * way - own_at;
            self.bars.push((t, l, start, way, long));
            if !own {
                let size = &mut self.sizes[t as usize];
                *(if down { &mut size.1 } else { &mut size.0 }) = long;
            }
            let slot = &mut self.slots[t as usize];
            *(if down { &mut slot.1 } else { &mut slot.0 }) = at;
        }
        // And told the size it came to, where that changed.
        #[cfg(scripts)]
        for &(n, i) in &ab.scripted {
            let size = self.sizes[n as usize];
            if let Some(m) = self.measured.get_mut(&n).filter(|m| m.told != Some(size)) {
                m.told = Some(size);
                self.script_size(n, i, Some(size));
            }
        }
    }

    /// Texts set along an outline are laid out again when what they stand on has changed:
    /// where the Text or the Shape is, or the Shape's geometry.
    // ponytail: checked after everything is placed, so a Constraint that follows such a
    // Text's own outline reads the one from the frame before.
    fn refresh_bent(&mut self, ab: &Artboard) {
        for (k, &text) in ab.bent.iter().enumerate() {
            let Some(shape) = self.node_ref(text, p::FOLLOW) else { continue };
            // A fingerprint of the matrices involved; geometry that changed has no cached outline.
            let mut changed = false;
            let mut key = 0xcbf2_9ce4_8422_2325u64;
            for &n in [text, shape].iter().chain(&ab.nodes[shape as usize].children) {
                changed |= schema::is_geometry(ab.nodes[n as usize].ty) && self.geo[n as usize].is_none();
                let m = self.world[n as usize];
                for v in [m.a, m.b, m.c, m.d, m.tx, m.ty] {
                    key = (key ^ u64::from(v.to_bits())).wrapping_mul(0x0100_0000_01b3);
                }
            }
            if changed || self.bent_at.get(k) != Some(&key) {
                self.bent_at.resize(ab.bent.len(), 0);
                self.bent_at[k] = key;
                self.geo[text as usize] = None;
                for run in ab.runs(text) {
                    self.geo[run as usize] = None;
                }
            }
        }
    }

    /// World transform of node `i` from its parent's (which must be up to date): its own
    /// transform, turned by what `ik` asked of it, and for a Bone in a Bone, starting at
    /// the far end of the parent.
    fn placed(&self, ab: &Artboard, i: usize, turned: &[[f32; 2]]) -> Mat {
        let n = &ab.nodes[i];
        if n.parent == NONE {
            return Mat::IDENTITY;
        }
        let m = self.world[n.parent as usize];
        if !schema::has_transform(n.ty) {
            return m;
        }
        let (turn, (dx, dy)) = (turned.get(i).map_or(0.0, |[own, passed]| own + passed), self.nudge(ab, i));
        let i = i as u32;
        m.mul(&Mat::trs(self.f(i, p::X) + dx, self.f(i, p::Y) + dy, self.f(i, p::ROTATION) + turn, self.f(i, p::SCALE_X), self.f(i, p::SCALE_Y)))
    }

    /// What its parent adds to a node's own `x` / `y`: a Bone's length for a Bone in it,
    /// and the place a Layout gives it.
    fn nudge(&self, ab: &Artboard, i: usize) -> (f32, f32) {
        let n = &ab.nodes[i];
        let along = if n.ty == t::BONE && ab.nodes.get(n.parent as usize).is_some_and(|up| up.ty == t::BONE) { self.f(n.parent, p::LENGTH) } else { 0.0 };
        let slot = self.slots.get(i).copied().unwrap_or_default();
        (along + slot.0, slot.1)
    }

    /// The space a node's own `x`, `y`, `rotation` and scale are in: its parent's, from
    /// where the parent puts it (see `nudge`). The artboard's, for what has no parent.
    fn frame(&self, ab: &Artboard, n: u32) -> Mat {
        let (dx, dy) = self.nudge(ab, n as usize);
        self.world.get(ab.nodes[n as usize].parent as usize).map_or(Mat::IDENTITY, |up| up.mul(&Mat { tx: dx, ty: dy, ..Mat::IDENTITY }))
    }

    /// Node `i` placed and its Constraints before `c` applied, as Rive's: the turn of the chain
    /// whose tip it is (`turned[i][0]`) where its `ik` is among them, and those of the chains it
    /// is further up in (`[1]`, worked out after it) on top of all of them; each in its parent's
    /// space.
    // ponytail: two `ik` of one bone turn it as one, where the first is. Keep a turn for each if
    // a file ever has that.
    fn stand(&mut self, ab: &Artboard, i: usize, c: u32, turned: &[[f32; 2]]) {
        let [mut own, passed] = turned[i];
        // (In a space squashed flat there is no turning.)
        let frame = self.frame(ab, i as u32);
        let spin = |w: Mat, turn: f32| {
            frame.invert().filter(|_| turn != 0.0).map_or(w, |back| {
                let local = back.mul(&w);
                frame.mul(&Mat { tx: local.tx, ty: local.ty, ..Mat::trs(0.0, 0.0, turn, 1.0, 1.0).mul(&Mat { tx: 0.0, ty: 0.0, ..local }) })
            })
        };
        let mut w = self.placed(ab, i, &[]);
        for &other in ab.nodes[i].children.iter().filter(|o| ab.nodes[**o as usize].ty == t::CONSTRAINT) {
            if other != c && self.u(other, p::CONSTRAIN) != 6 {
                w = self.constrained(other, w);
            } else {
                (w, own) = (spin(w, own), 0.0);
            }
            if other == c {
                break;
            }
        }
        self.world[i] = spin(w, passed);
    }

    /// The `ik` Constraint `c` on bone `tip`: turn it and its parent bones (`bones` of them
    /// in all) so that its far end reaches the target, as far as the chain can stretch.
    ///
    /// Each bone in turn, from the first, is solved as a triangle with the rest of the chain
    /// taken as one rigid piece (its start to the chain's far end): the bone's length, the
    /// piece's length and the distance to the target give both angles exactly. The elbow
    /// keeps bending the way it bends in the animated pose. There is nothing to iterate, so
    /// the same pose and target always give the same answer.
    fn reach(&mut self, ab: &Artboard, c: u32, tip: usize, turned: &mut [[f32; 2]]) {
        let strength = self.f(c, p::STRENGTH).clamp(0.0, 1.0);
        // (On a Bone, as the file was checked to have it; but a key may make any Constraint an `ik`.)
        let Some(target) = self.node_ref(c, p::TARGET).filter(|_| strength > 0.0 && ab.nodes[tip].ty == t::BONE) else { return };
        let start = |w: Mat| pt(w.tx, w.ty);
        let goal = start(self.world[target as usize]);
        // The chain, first bone first: the bone the Constraint is on and its parent bones.
        let (mut chain, mut up) = (vec![(tip, 0.0)], ab.nodes[tip].parent as usize);
        while chain.len() < self.u(c, p::BONES) as usize && ab.nodes[up].ty == t::BONE {
            chain.push((up, 0.0));
            up = ab.nodes[up].parent as usize;
        }
        chain.reverse();
        let angle = |from: P, to: P| (to.y - from.y).atan2(to.x - from.x).to_degrees();
        let apart = |a: P, b: P| ((b.x - a.x).powi(2) + (b.y - a.y).powi(2)).sqrt();
        let short = |degrees: f32| geom::wrap(degrees + 180.0, 360.0) - 180.0;
        for k in 0..chain.len() {
            for &(bone, _) in &chain {
                self.stand(ab, bone, c, turned);
            }
            // This bone's start, the rest's start (or the far end, for the last bone), the far end.
            let bone = chain[k].0;
            let a = start(self.world[bone]);
            let end = self.world[tip].apply(pt(self.f(tip as u32, p::LENGTH), 0.0));
            let b = chain.get(k + 1).map_or(end, |next| start(self.world[next.0]));
            let (la, lb, reach) = (apart(a, b), apart(b, end), apart(a, goal));
            // Bend to the side the chain bends to now (clockwise when it is straight).
            // (Or, with `invert`, to the other.)
            let side = if ((b.x - a.x) * (end.y - b.y) - (b.y - a.y) * (end.x - b.x) < 0.0) != (self.u(c, p::INVERT) != 0) { -1.0 } else { 1.0 };
            // What this bone points at now is `b`; a bone with no length has nothing to point with.
            if la > 1e-6 && reach > 1e-6 {
                // The far end has to come to the target's distance: the angle between this
                // bone and the line to the target, by the law of cosines. Out of reach the
                // cosine leaves -1..1 and is held there: straight at the target, or straight
                // away from it when the rest is the longer part.
                let off = ((la * la + reach * reach - lb * lb) / (2.0 * la * reach)).clamp(-1.0, 1.0).acos().to_degrees();
                // A bone turns in its parent's space: in a mirrored one, the other way round.
                let space = self.world[ab.nodes[bone].parent as usize];
                let mirror = if space.a * space.d - space.b * space.c < 0.0 { -1.0 } else { 1.0 };
                chain[k].1 = short(angle(a, goal) - side * off - angle(a, b)) * mirror;
                turned[bone][usize::from(bone != tip)] += chain[k].1;
            }
        }
        for &(bone, by) in &chain {
            turned[bone][usize::from(bone != tip)] -= by * (1.0 - strength);
        }
        // Pose again what the chain carries of what has been placed by now (its own
        // bones, and what was placed before it: another chain's bones on a bone they
        // share, something in a ring with its goal), in the order it was placed, with
        // the other Constraints that had already been applied there. What only follows
        // is left where it was: it was read as it was.
        // ponytail: looked for among all that was placed since the chain's first bone,
        // each by going up from it: chains times nodes times depth in a file made to do
        // that. Keep what each chain carries if a real scene is slow.
        for &i in &ab.order[ab.rank[chain[0].0] as usize..=ab.rank[tip] as usize] {
            let (i, mut up) = (i as usize, i as usize);
            // (A parent comes before its child in the document.)
            while up > chain[0].0 {
                up = ab.nodes[up].parent as usize;
            }
            if up != chain[0].0 {
                continue;
            }
            self.stand(ab, i, c, turned);
        }
    }

    /// World transform `w` of a node after Constraint node `c` has had its say. Each part
    /// moves from where it is toward the target's by `strength`, and nothing else changes:
    /// the transform is never rebuilt from parts, so skew survives and strength 0 is `w`.
    fn constrained(&self, c: u32, w: Mat) -> Mat {
        let strength = self.f(c, p::STRENGTH).clamp(0.0, 1.0);
        let Some(target) = self.node_ref(c, p::TARGET).filter(|_| strength > 0.0) else { return w };
        let (ab, kind) = (self.def(), self.u(c, p::CONSTRAIN));
        let node = ab.nodes[c as usize].parent;
        // The spaces of a copy: the artboard's, or (`local`) the one a node's own `x`, `y`,
        // `rotation` and scale are in: its parent's, from where the parent puts it (after
        // a parent Bone's length, at the place a Layout gives it). What has no parent
        // there (a file not made by the compiler) is in the artboard's. `up` is the
        // object's and `down` the way into it (None for one squashed flat: nothing is
        // inside it to speak of, so everything is the artboard's).
        let local = |key: u16| kind <= 3 && self.u(c, key) != 0;
        let (up, down) = (self.frame(ab, node), self.frame(ab, node).invert());
        let mut tw = self.world[target as usize];
        if local(p::SOURCE_SPACE) {
            // A target that has not been placed again in this pass (the two follow each
            // other in a ring), though its parent may have been: what it is within its
            // parent is what its own values say.
            tw = if ab.rank[target as usize] > ab.rank[node as usize] {
                self.local_matrix(target)
            } else {
                self.frame(ab, target).invert().map_or(tw, |inside| inside.mul(&tw))
            };
        }
        // Where the object is put: on the artboard as it is, or within its parent, which
        // the result is brought out of again at the end.
        let dest = down.filter(|_| local(p::DEST_SPACE));
        let w = dest.map_or(w, |down| down.mul(&w));
        // Where the limits are measured, when that is not where the object is put: the
        // way there and the way back. On the way a turn is the other way round where the
        // parent is a mirror image, and is further by the parent's own; and a length is
        // as much longer as the way makes one that lies as it does.
        let inward = local(p::MIN_MAX_SPACE);
        let [there, back] = down.filter(|_| inward != dest.is_some()).map_or([Mat::IDENTITY; 2], |down| if inward { [down, up] } else { [up, down] });
        let (shift, mirrored, _) = there.parts();
        let flip = if mirrored < 0.0 { -1.0 } else { 1.0 };
        let stretch = |x: f32, y: f32| {
            let (len, (tx, ty)) = ((x * x + y * y).sqrt(), (there.a * x + there.c * y, there.b * x + there.d * y));
            if len > 0.0 {
                (tx * tx + ty * ty).sqrt() / len
            } else {
                1.0
            }
        };
        let ((rot, sx, sy), (trot, tsx, tsy)) = (w.parts(), tw.parts());
        let (mut place, mut turn, mut scale) = (None, None, None);
        // A copy takes one axis or both. What is copied is the target's value times
        // `factor`, and with `offset` the object's own value on top (its x / y and rotation
        // added, its size multiplied); the result stays within `min`..`max` (`max` wins if
        // they cross).
        // ponytail: put on the artboard (`world`), an `offset` is the object's own
        // property, without what a parent Bone or a Layout adds to its place; put `local`
        // it is exact.
        let (axis, limit) = (self.u(c, p::AXIS), |v: f32| v.max(self.f(c, p::MIN)).min(self.f(c, p::MAX)));
        let take = |other: u32, target: f32, own: f32| if axis == other { own } else { target };
        let factor = || self.f(c, p::FACTOR);
        let own = |key: u16, none: f32| if self.u(c, p::OFFSET) != 0 { self.f(node, key) } else { none };
        match kind {
            0 => {
                // The limits are on the axes that are copied, where they are measured: an
                // `axis` is one of the space it is used in.
                let mut at = there.apply(pt(take(2, tw.tx * factor() + own(p::X, 0.0), w.tx), take(1, tw.ty * factor() + own(p::Y, 0.0), w.ty)));
                (at.x, at.y) = (take(2, limit(at.x), at.x), take(1, limit(at.y), at.y));
                at = back.apply(at);
                place = Some((at.x, at.y));
            }
            1 => {
                // The target's turn as a number that goes on past 180, so that a rate and
                // the limits see it turn steadily: what its matrix reads, by the whole
                // turns that bring it nearest to its own `rotation`.
                // ponytail: an ancestor that spins, or a mirrored one, still makes it jump;
                // that needs the turns of the whole chain counted.
                let turns = ((self.f(target, p::ROTATION) - trot) / 360.0 + 0.5).floor();
                turn = Some(flip * (limit(flip * ((trot + turns * 360.0) * factor() + own(p::ROTATION, 0.0)) + shift) - shift));
            }
            2 => {
                // With `offset` the object's own size is multiplied in, and a mirrored
                // object stays mirrored (a mirror is on x here: see `parts`). The limits
                // are on the size, whichever way it faces.
                let mirror = if own(p::SCALE_X, 1.0) * own(p::SCALE_Y, 1.0) < 0.0 { -1.0 } else { 1.0 };
                let limited = |size: f32, k: f32| (limit(size.abs() * k) / k).copysign(size);
                let (tsx, tsy) = (tsx * factor() * own(p::SCALE_X, 1.0).abs() * mirror, tsy * factor() * own(p::SCALE_Y, 1.0).abs());
                scale = Some((take(2, limited(tsx, stretch(w.a, w.b)), sx), take(1, limited(tsy, stretch(w.c, w.d)), sy)));
            }
            3 => {
                // Put at the target's own place, or (with `originX` / `originY`) at that
                // point of its box: so far across and so far down it. Which of the two is
                // what the document says, not what is keyed or bound later: an animation
                // of one that the document does not give moves nothing.
                let given = |key: u16| self.file.objects[ab.nodes[c as usize].obj as usize].get(key).is_some();
                let mut at = pt(tw.tx, tw.ty);
                if given(p::ORIGIN_X) || given(p::ORIGIN_Y) {
                    // (A Text's box is that of its lines, whatever its letters are.)
                    // (One set along a path is the box of its letters, where they are.)
                    let lined = ab.nodes[target as usize].ty == t::TEXT_NODE && self.node_ref(target, p::FOLLOW).is_none();
                    let text = lined.then(|| self.lines[target as usize]);
                    if let Some(b) = text.or_else(|| geom::bounds(&self.contours(target, 0.25))) {
                        at = tw.apply(pt(b[0] + (b[2] - b[0]) * self.f(c, p::ORIGIN_X), b[1] + (b[3] - b[1]) * self.f(c, p::ORIGIN_Y)));
                    }
                }
                (place, turn, scale) = (Some((at.x, at.y)), Some(trot), Some((tsx, tsy)));
            }
            4 => {
                let (dx, dy) = (w.tx - tw.tx, w.ty - tw.ty);
                let (len, d) = ((dx * dx + dy * dy).sqrt(), self.f(c, p::DISTANCE).max(0.0));
                let keep = match self.u(c, p::LIMIT) {
                    0 => len.min(d),
                    1 => len.max(d),
                    _ => d,
                };
                // Out along the line from the target; to its right when they coincide.
                place = Some(if len > 0.0 { (tw.tx + dx / len * keep, tw.ty + dy / len * keep) } else { (tw.tx + keep, tw.ty) });
            }
            _ => {
                let mut outline = self.contours(target, 0.25);
                geom::transform_contours(&mut outline, &tw);
                let Some((at, facing)) = geom::point_along(&outline, self.f(c, p::POSITION)) else { return w };
                // (With `offset`, that far from the place on the path as its own x / y say.)
                place = Some((at.x + own(p::X, 0.0), at.y + own(p::Y, 0.0)));
                turn = (self.u(c, p::ORIENT) != 0).then_some(facing);
            }
        }
        let mut m = w;
        if let Some((x, y)) = place {
            (m.tx, m.ty) = (w.tx + (x - w.tx) * strength, w.ty + (y - w.ty) * strength);
        }
        if let Some((tsx, tsy)) = scale {
            // Each axis is stretched toward the target's length, and keeps its direction.
            let by = |own: f32, target: f32| if own != 0.0 { 1.0 + (target / own - 1.0) * strength } else { 1.0 };
            let (kx, ky) = (by(sx, tsx), by(sy, tsy));
            (m.a, m.b, m.c, m.d) = (m.a * kx, m.b * kx, m.c * ky, m.d * ky);
        }
        if let Some(to) = turn {
            // The short way round, as a rotation of what is there.
            let (sin, cos) = geom::sin_cos(((geom::wrap(to - rot + 180.0, 360.0) - 180.0) * strength).to_radians());
            (m.a, m.b, m.c, m.d) = (cos * m.a - sin * m.b, sin * m.a + cos * m.b, cos * m.c - sin * m.d, sin * m.c + cos * m.d);
        }
        if dest.is_some() {
            m = up.mul(&m);
        }
        m
    }

    // ---- data binding ----------------------------------------------------------------

    /// Slot of the property called `name`, if its type is one of `types`
    /// (0 number, 1 bool, 2 trigger, 3 color, 4 string, 5 enum). Accessors are type-checked so a
    /// host cannot silently write a number into a color.
    fn slot(&self, name: &str, types: &[u32]) -> Option<usize> {
        self.def().vm.iter().position(|v| v.name == name && types.contains(&v.ty))
    }
    /// `card/title` is the property `title` of the artboard nested as `card`, and so on
    /// down: the nested instance a path begins with, and the rest of the path. In a list
    /// a number may come next, which copy from 0 ("rows/2/title"); without one it is the first.
    fn child<'a>(&self, path: &'a str) -> Option<(usize, usize, &'a str)> {
        let (i, copy, rest) = hop(&self.file, self.ab, path)?;
        let copy = copy.unwrap_or(0);
        (copy < self.nested[i].1.len()).then_some((i, copy, rest))
    }
    /// What a path names in the file: the artboard it ends in, and the property's own
    /// name. As far as there are instances it is where `at` leads; from there on the
    /// file says what is nested, whatever copies a list has just now, so a path that
    /// names no copy ("rows/title") is answered for an empty list as well. One that names
    /// a copy that is not there ("rows/2/title") is not followed: what is left of it is
    /// no Property's name. Nor is one followed further down than instances are made.
    fn named<'a>(&self, path: &'a str) -> (usize, &'a str) {
        let (this, mut path) = self.at(path);
        let (mut ab, mut depth) = (this.ab, this.depth);
        while let Some((i, None, rest)) = hop(&self.file, ab, path).filter(|_| depth < NEST_LEVELS) {
            (ab, path, depth) = (self.file.artboards[ab].nests[i].artboard, rest, depth + 1);
        }
        (ab, path)
    }
    /// Whether a Property of this artboard is one that the artboard around it writes:
    /// bound `into`, or given a copy's place in its list. It is written from there at
    /// every advance, so the host's value would not last: a setter refuses it (and the
    /// host sets the outer Property). A trigger so bound can still be fired.
    fn given(&self, slot: usize) -> bool {
        self.by.is_some_and(|(ab, i)| {
            let nest = &self.file.artboards[ab].nests[i];
            nest.indexed.contains(&slot) || nest.binds.iter().any(|bind| bind.1 == slot)
        })
    }
    /// The instance a path ends in, and the property's own name there. (A path may begin
    /// with a `/`: see `bare`.)
    fn at<'a>(&self, path: &'a str) -> (&Self, &'a str) {
        self.down(bare(path))
    }
    fn at_mut<'a>(&mut self, path: &'a str) -> (&mut Self, &'a str) {
        self.down_mut(bare(path))
    }
    fn down<'a>(&self, path: &'a str) -> (&Self, &'a str) {
        let Some((i, copy, rest)) = self.child(path) else { return (self, path) };
        self.nested[i].1[copy].down(rest)
    }
    fn down_mut<'a>(&mut self, path: &'a str) -> (&mut Self, &'a str) {
        let Some((i, copy, rest)) = self.child(path) else { return (self, path) };
        self.nested[i].1[copy].down_mut(rest)
    }
    /// A Bind of a `count` from a Property is applied as soon as the Property is written,
    /// and before the first advance, so that a list is as long as the host says without
    /// waiting for one.
    fn count(&mut self) {
        let file = self.file.clone();
        for b in file.artboards[self.ab].binds.iter().filter(|b| b.prop == p::COUNT && b.dir == 0) {
            self.set(b.node, p::COUNT, PVal::F(self.bound(b)));
        }
    }
    /// Make and drop copies of each NestedArtboard until there are as many as its `count`
    /// says (a part of one is none, and less than none too), or `budget` is spent: how
    /// many more instances may be made, here and below. Every instance takes one of it,
    /// so nothing is ever made in part: a list that is short of room stays as long as it
    /// got, and grows when there is room.
    // ponytail: nesting is capped at 8 levels, which also stops an artboard that nests
    // itself; the budget caps the total, because 8 levels of 8 children would be 16
    // million instances. The lists take the room in the order they are come to: what a
    // later one gives up, an earlier one takes the next time (every advance).
    fn resize(&mut self, budget: &mut u32) {
        let file = self.file.clone();
        self.short = false;
        for (i, nest) in file.artboards[self.ab].nests.iter().enumerate() {
            let want = if self.depth < NEST_LEVELS { self.f(nest.node, p::COUNT) as usize } else { 0 };
            let have = self.nested[i].1.len();
            // (The copy the focus is in going: it hears it go, and nothing has it.)
            if self.focused == Some(nest.node) && self.focus_copy >= want {
                self.set_focus(None);
            }
            for gone in self.nested[i].1.drain(want.min(have)..) {
                *budget += 1 + gone.census();
            }
            for at in have..want {
                if *budget == 0 {
                    self.short = true;
                    break;
                }
                *budget -= 1;
                let Ok(mut child) = Instance::with_depth(&file, nest.artboard, self.depth + 1, budget, Some((&self.vm, nest, at))) else { break };
                child.by = Some((self.ab, i));
                self.short |= child.short;
                self.nested[i].1.push(child);
            }
            let resized = self.nested[i].1.len() != have;
            self.dirty |= resized;
            self.moved |= resized;
        }
    }
    /// After the host wrote a number here: the lists whose `count` is bound to it are as
    /// long as it says at once, and so are the lists further down that it is bound `into`.
    fn settle(&mut self, room: &mut u32) {
        self.count();
        self.resize(room);
        let file = self.file.clone();
        for (nest, (_, copies)) in file.artboards[self.ab].nests.iter().zip(&mut self.nested) {
            for (at, child) in copies.iter_mut().enumerate() {
                if feed(&self.vm, nest, at, child, false) {
                    child.settle(room);
                }
            }
        }
    }
    /// How many instances are nested in this one, at every level.
    fn census(&self) -> u32 {
        self.nested.iter().flat_map(|(_, copies)| copies).map(|c| 1 + c.census()).sum()
    }
    /// Where each copy of a NestedArtboard stands from the first: one after the other
    /// along its `flow`, each as long as it is, with its `gap` between them; in lines of
    /// `wrapAfter`, where it has one, and no longer than its `maxWidth` (in a column, its
    /// `maxHeight`).
    pub(crate) fn spots<'a>(&self, node: u32, copies: &'a [Instance]) -> impl Iterator<Item = Mat> + 'a {
        let (column, gap, per) = (self.u(node, p::FLOW) == 1, self.f(node, p::GAP), self.u(node, p::WRAP_AFTER));
        let most = self.f(node, if column { p::MAX_HEIGHT } else { p::MAX_WIDTH });
        // Where the next copy goes along the line, where the line is across, how large it
        // is across so far, and how many copies are on it.
        let (mut at, mut line, mut tall, mut on) = (0.0, 0.0, 0.0f32, 0);
        copies.iter().map(move |c| {
            let (long, wide) = if column { (c.height(), c.width()) } else { (c.width(), c.height()) };
            // (`wrapAfter` of them to a line, or as many as fit, and one at the least:
            // then the next line, a gap further across. One that ends at the width fits,
            // though sizes that are no whole numbers add up to a hair over it.)
            // ponytail: a hair is a thousandth, which is less than the sums are off by in
            // a line some 16,000 units long: a part of `most` if lists get that long.
            if on > 0 && (on == per || at + long > most + 1e-3) {
                (at, line, tall, on) = (0.0, line + tall + gap, 0.0, 0);
            }
            let (tx, ty) = if column { (line, at) } else { (at, line) };
            (at, tall, on) = (at + gap + long, tall.max(wide), on + 1);
            Mat { tx, ty, ..Mat::IDENTITY }
        })
    }
    /// The type (0 number, 1 bool, 2 trigger, 3 color, 4 string, 5 enum) of the property a
    /// name or a path refers to, if there is one to read and to write: in a list, the
    /// copy has to be there (what a list's copies have, whether or not it has any, is
    /// what `properties` and `property_kinds` say).
    pub fn property_type(&self, name: &str) -> Option<u32> {
        let (this, name) = self.at(name);
        this.def().vm.iter().find(|v| v.name.as_bytes() == name.as_bytes()).map(|v| v.ty)
    }
    /// Names of the view-model properties of an artboard, by its path: "" is this one,
    /// "card" the one nested under that name, "rows" what each copy of a list has (also
    /// while it has none: the file says so), "rows/2" its third copy. None where nothing
    /// is nested by that path, which a copy that is not there is too.
    pub fn properties(&self, artboard: &str) -> impl Iterator<Item = &str> {
        self.listed(artboard).iter().map(|v| v.name.as_str())
    }
    /// The type of each of those, in the same order (see `property_type`).
    pub fn property_kinds(&self, artboard: &str) -> impl Iterator<Item = u32> + '_ {
        self.listed(artboard).iter().map(|v| v.ty)
    }
    fn listed(&self, artboard: &str) -> &[crate::file::VmProp] {
        // The path of a property there, less the property's name.
        // (Pushed, not `concat`ed: that costs the player 380 bytes.)
        let mut path = String::from(artboard);
        if !path.is_empty() {
            path.push('/');
        }
        // (A slice, empty or not: an iterator over an Option of one costs the player 370 bytes.)
        let (ab, rest) = self.named(&path);
        if rest.is_empty() {
            &self.file.artboards[ab].vm
        } else {
            &[]
        }
    }
    /// The names the enum Property a name or a path refers to can take, in order (its
    /// number is a position in this list). Empty for the other types.
    pub fn options(&self, name: &str) -> &[Arc<str>] {
        let (ab, name) = self.named(name);
        self.file.artboards[ab].vm.iter().find(|v| v.name.as_bytes() == name.as_bytes()).map_or(&[], |v| &v.options)
    }
    /// Set a number or bool Property, or an enum Property to the Option at that position
    /// (refused when there is no such Option).
    pub fn set_number(&mut self, path: &str, v: f32) -> bool {
        let (this, name) = self.at_mut(path);
        let Some(s) = this.slot(name, &[0, 1, 5]).filter(|s| v.is_finite() && !this.given(*s)) else { return false };
        let options = this.def().vm[s].options.len();
        if this.def().vm[s].ty == 5 && !(v.fract() == 0.0 && v >= 0.0 && (v as usize) < options) {
            return false;
        }
        this.dirty |= this.vm[s].num != v;
        this.vm[s].num = v;
        // A list whose `count` is bound to this is as long as it says at once, so that
        // the host can write to the new copies.
        if !this.nested.is_empty() {
            let mut room = self.room;
            self.at_mut(path).0.settle(&mut room);
            self.room = room;
        }
        true
    }
    pub fn set_bool(&mut self, name: &str, v: bool) -> bool {
        self.set_number(name, v as u8 as f32)
    }
    pub fn number(&self, name: &str) -> Option<f32> {
        let (this, name) = self.at(name);
        this.slot(name, &[0, 1, 5]).map(|s| this.vm[s].num)
    }
    pub fn set_color(&mut self, name: &str, argb: u32) -> bool {
        let (this, name) = self.at_mut(name);
        let Some(s) = this.slot(name, &[3]).filter(|s| !this.given(*s)) else { return false };
        this.dirty |= this.vm[s].color != argb;
        this.vm[s].color = argb;
        true
    }
    pub fn color(&self, name: &str) -> Option<u32> {
        let (this, name) = self.at(name);
        this.slot(name, &[3]).map(|s| this.vm[s].color)
    }
    /// Set a string Property, or an enum Property to the Option of that name.
    pub fn set_string(&mut self, path: &str, v: &str) -> bool {
        let (this, name) = self.at_mut(path);
        if let Some(s) = this.slot(name, &[5]) {
            // (From the top: the room for what a list may then make is kept there.)
            let option = this.def().vm[s].options.iter().position(|o| &**o == v);
            return option.is_some_and(|i| self.set_number(path, i as f32));
        }
        let Some(s) = this.slot(name, &[4]).filter(|s| !this.given(*s)) else { return false };
        this.dirty |= &*this.vm[s].text != v;
        this.vm[s].text = v.into();
        true
    }
    /// A string Property's text, or the name of the Option an enum Property is on.
    pub fn string(&self, name: &str) -> Option<&str> {
        let (this, name) = self.at(name);
        let s = this.slot(name, &[4, 5])?;
        let def = &this.def().vm[s];
        Some(if def.ty == 5 { def.options.get(this.vm[s].num as usize).map_or("", |o| o) } else { &this.vm[s].text })
    }
    pub fn fire(&mut self, name: &str) -> bool {
        let (this, name) = self.at_mut(name);
        let Some(s) = this.slot(name, &[2]) else { return false };
        this.vm[s].fired = true;
        this.dirty = true;
        true
    }

    /// Names of the events `take_events` can report: this artboard's, then those of the
    /// artboards nested in it (their events bubble up), whether or not a list of them has
    /// any copies just now.
    pub fn event_names(&self) -> Vec<&str> {
        let (mut names, mut seen, mut todo) = (Vec::new(), Vec::new(), vec![self.ab]);
        while let Some(ab) = todo.pop() {
            if !seen.contains(&ab) {
                seen.push(ab);
                let def = &self.file.artboards[ab];
                for name in def.events.iter().map(String::as_str) {
                    if !names.contains(&name) {
                        names.push(name);
                    }
                }
                todo.extend(def.nests.iter().rev().map(|nest| nest.artboard));
            }
        }
        names
    }

    /// Names of the events emitted since the last call.
    pub fn take_events(&mut self) -> Vec<String> {
        let file = self.file.clone();
        self.take_sourced().into_iter().filter_map(|(e, _)| file.objects.get(e as usize)?.str(p::NAME).map(String::from)).collect()
    }

    /// The Events (as objects of the file) emitted since the last call: what `take_events`
    /// names (a host that plays sounds asks `event_sound` about each), each with the path
    /// of the nested artboard that reported it, as the
    /// setters take one (and always with the copy's number): "" for this artboard's own,
    /// "rows/2" for the third copy of the list `rows`, "card/0/badge/0" further down. So
    /// what a row reports can be answered in that row: `rows/2` + `/title`. A
    /// NestedArtboard without a name has no path: what it reports, and what anything
    /// inside it reports, counts as this artboard's own.
    pub fn take_sourced(&mut self) -> Vec<(u32, String)> {
        let mut out = Vec::new();
        self.gather(&mut String::new(), true, &mut out);
        out
    }
    /// `path` is this artboard's, and `named` whether it has one (see `take_sourced`).
    fn gather(&mut self, path: &mut String, named: bool, out: &mut Vec<(u32, String)>) {
        for event in self.events.drain(..) {
            out.push((event, path.clone()));
        }
        // Events from nested artboards bubble up to the host.
        let file = self.file.clone();
        let ab = &file.artboards[self.ab];
        for (nest, (_, copies)) in ab.nests.iter().zip(&mut self.nested) {
            let name = file.objects[ab.nodes[nest.node as usize].obj as usize].str(p::NAME).filter(|name| named && !name.is_empty());
            for (at, child) in copies.iter_mut().enumerate() {
                let own = path.len();
                if let Some(name) = name {
                    if own > 0 {
                        path.push('/');
                    }
                    path.push_str(name);
                    path.push('/');
                    path.push_str(&fixed(at as f32, 0));
                }
                child.gather(path, name.is_some(), out);
                path.truncate(own);
            }
        }
    }

    // ---- keys and pointer ------------------------------------------------------------

    /// Report a key going down or up, named as the web's `KeyboardEvent.key` names it. True
    /// when a Listener reacted (a host uses that to keep the key from doing anything else).
    pub fn key(&mut self, key: &str, down: bool) -> bool {
        self.key_with(key, down, 0, crate::edit::META)
    }

    /// `key`, with the keys held (`mods`: Rive's KeyModifiers, `edit::SHIFT` and the rest) and
    /// which of them is the system's (`system`: `edit::META`, or `edit::CTRL` on Windows). A
    /// TextInput that has the focus takes what it does with a key's press first (as Rive's),
    /// before any Listener; the rest goes on to them: Tab, Escape, Enter in one line, a key let
    /// go, and a letter's key (its letter comes by `type_text`), as Rive's do.
    pub fn key_with(&mut self, key: &str, down: bool, mods: u8, system: u8) -> bool {
        #[cfg(feature = "text")]
        if down && self.editor().is_some_and(|inst| inst.edited(|editing, multiline, most| editing.key(key, mods, system, multiline, most), false)) {
            return true;
        }
        #[cfg(not(feature = "text"))]
        let _ = (mods, system);
        self.key_in(key, down).0
    }

    /// A key's press for the TextInput that has the focus alone (here or in what is nested), with
    /// the keys held: true where it took it. The Listeners are not told: a host gives a key it did
    /// not take to `key` (Tab to `focus_next`), as it would with no TextInput.
    pub fn edit_key(&mut self, key: &str, mods: u8, system: u8) -> bool {
        #[cfg(feature = "text")]
        return self.editor().is_some_and(|inst| inst.edited(|editing, multiline, most| editing.key(key, mods, system, multiline, most), false));
        #[cfg(not(feature = "text"))]
        {
            let _ = (key, mods, system);
            false
        }
    }

    /// Text typed, or pasted, into the TextInput that has the focus (here or in what is nested),
    /// in place of what is selected there. False where none has it, or none of the text fits.
    pub fn type_text(&mut self, typed: &str) -> bool {
        #[cfg(feature = "text")]
        return self.editor().is_some_and(|inst| inst.edited(|editing, multiline, most| editing.type_in(typed, multiline, most), true));
        #[cfg(not(feature = "text"))]
        {
            let _ = typed;
            false
        }
    }

    /// Whether a TextInput has the focus (here or in what is nested): what is typed is its, and a
    /// host with a keyboard on the screen shows it then (Rive's `expectsTextInput`).
    pub fn typing(&self) -> bool {
        #[cfg(feature = "text")]
        if self.editing.is_some() {
            return true;
        }
        let nest = self.focused.and_then(|n| self.nested.iter().find(|nest| nest.0 == n));
        nest.and_then(|nest| nest.1.get(self.focus_copy)).is_some_and(Instance::typing)
    }

    /// Where the caret of the TextInput that has the focus is on the surface, as last laid out
    /// and drawn (the surface's view is the last frame's: none drawn yet, the artboard's units):
    /// its top's x and y and its height, in the surface's pixels (a host puts an input method's
    /// window there). None where none has the focus, or it is not shown.
    pub fn caret_place(&mut self) -> Option<[f32; 3]> {
        #[cfg(feature = "text")]
        if let Some(inst) = self.editor() {
            let n = inst.editing.as_ref().expect("an editor edits").0;
            if !inst.shown(n) {
                return None;
            }
            // (One focused since it was last laid out is laid out now: its caret is where it is.)
            if inst.geo[n as usize].is_none() {
                inst.lay_input(n);
            }
            let m = inst.view.mul(&inst.world[n as usize]);
            let [x, top, bottom] = inst.caret;
            let (a, b) = (m.apply(pt(x, top)), m.apply(pt(x, bottom)));
            return Some([a.x, a.y, ((b.x - a.x).powi(2) + (b.y - a.y).powi(2)).sqrt()]);
        }
        None
    }

    /// What is selected in the TextInput that has the focus, for a copy (none where it is
    /// `obscured`, as Rive's).
    pub fn selected_text(&mut self) -> String {
        #[cfg(feature = "text")]
        if let Some(inst) = self.editor() {
            inst.sync_editing();
            let (n, editing, _) = inst.editing.as_ref().expect("an editor edits");
            if inst.u(*n, p::OBSCURED) == 0 {
                return editing.selected();
            }
        }
        String::new()
    }

    /// The instance whose TextInput has the focus: this one, or a copy nested where the focus is.
    #[cfg(feature = "text")]
    fn editor(&mut self) -> Option<&mut Instance> {
        if self.editing.is_some() {
            return Some(self);
        }
        let (n, copy) = (self.focused?, self.focus_copy);
        self.copy_mut(n, copy)?.editor()
    }

    /// `change` done to what is being typed into (with whether it is `multiline` and its
    /// `maxCharacters`): its `text` set to what it comes to, the caret shown from now. Text that
    /// was set from outside since (a Bind, a key) is typed into afresh, from its start (Rive's).
    #[cfg(feature = "text")]
    fn edited(&mut self, change: impl FnOnce(&mut crate::edit::Editing, bool, usize) -> bool, typing: bool) -> bool {
        self.sync_editing();
        let Some((n, mut editing, since)) = self.editing.take() else { return false };
        let before = (editing.caret, editing.anchor);
        editing.obscured = self.u(n, p::OBSCURED) != 0;
        let most = self.u(n, p::MAX_LINES) as usize;
        let kept = (most > 0).then(|| editing.clone());
        let mut taken = change(&mut editing, self.u(n, p::MULTILINE) != 0, self.u(n, p::MAX_CHARACTERS) as usize);
        // (What would set it in more lines than `maxLines`, and more than it was in, does not go
        // in; a key that would have put it in is still taken, as Rive's Enter is.)
        // ponytail: a paste that goes over is left out whole; Rive's puts in as much of it as fits:
        // look for the longest start of it that does (`fittingCount`), if that matters.
        if let Some(kept) = kept.filter(|kept| kept.text != editing.text) {
            let lines = |editing: &crate::edit::Editing| {
                let (shown, frame) = self.input_text(n, &editing.string());
                crate::text::places(&[self.input_span(n, &shown)], frame).lines.len()
            };
            let count = lines(&editing);
            if count > most && count > lines(&kept) {
                editing = kept;
                taken &= !typing;
            }
        }
        let now = editing.string();
        if now != self.s(n, p::TEXT) {
            self.set(n, p::TEXT, PVal::S(now.into()));
        }
        // (What it did not take changes nothing: the caret blinks on.)
        let moved = taken || before != (editing.caret, editing.anchor);
        if moved {
            self.geo[n as usize] = None;
            self.dirty = true;
            self.keep = Some(n);
        }
        self.editing = Some((n, editing, if moved { self.time } else { since }));
        taken
    }

    /// What is being typed into, started again from its `text` where that was set from outside
    /// since (a Bind, a key): from its start, nothing selected (Rive's).
    #[cfg(feature = "text")]
    fn sync_editing(&mut self) {
        let Some(n) = self.editing.as_ref().map(|e| e.0) else { return };
        let text = self.s(n, p::TEXT).to_string();
        if let Some((_, editing, _)) = self.editing.as_mut().filter(|e| e.1.string() != text) {
            *editing = crate::edit::Editing::new(&text);
        }
    }

    /// A press at a point of the surface: on a TextInput that can have the focus, it gets it,
    /// the caret where the press is; elsewhere, one that had it loses it (Rive's).
    // ponytail: the last such TextInput in the document's order that the press is in, not the
    // one drawn on top (go by the draw order, as `hear` does, if two overlap); and only this
    // artboard's, not a nested one's (pass it on through `each_nested` if one is wanted).
    #[cfg(feature = "text")]
    fn press_input(&mut self, x: f32, y: f32, before: Option<u32>) {
        // (Seen through no view, the pointer is nowhere.)
        let (Pointer::Down, at) = self.seen(Pointer::Down, x, y) else { return };
        // (Laid out first: a press may come before the first frame, or after its text was set from
        // outside, which `lay_input` takes up.)
        let ab = self.file.clone();
        let ab = &ab.artboards[self.ab];
        for n in (0..ab.nodes.len() as u32).filter(|n| ab.nodes[*n as usize].ty == t::TEXT_INPUT) {
            if self.geo[n as usize].is_none() {
                self.lay_input(n);
            }
        }
        let focusable = |n: u32| ab.focus.iter().any(|f| f.0 == n && f.1);
        // (Where the press reaches it: in the artboard, not under something opaque, not scrolled
        // out of its Layout.)
        // (Nor where a capture Listener's `stopPropagation` holds the press.)
        let held = |n: u32| self.claim.is_some_and(|c| n != c && within_node(ab, n, c));
        let reached = |n: u32| self.open(at) && !self.veiled(n) && !self.cut(n, at) && !held(n) && self.hits(n, at);
        let hit = (0..ab.nodes.len() as u32).rev().find(|n| ab.nodes[*n as usize].ty == t::TEXT_INPUT && focusable(*n) && self.shown(*n) && reached(*n));
        // (A press elsewhere between makes the next on it a first, and holds nothing to select.)
        if hit.is_none() {
            (self.clicks.2, self.selecting) = (0, 0);
        }
        match hit {
            Some(n) => {
                self.set_focus(Some(n));
                let (place, obscured) = (self.input_place(n, at), self.u(n, p::OBSCURED) != 0);
                // (Its press selects as it is dragged: no Layout around it scrolls with it, as Rive's;
                // each is let go of, to come to rest as it would.)
                (0..2).for_each(|i| self.let_go(i));
                // (A second press, or a third, selects its word, or its line; a fourth is a first.)
                let ((when, was, count, on), here) = (self.clicks, self.view.apply(at));
                // (Time has to have gone by: a scene whose clock stands still, paused or not played,
                // has no second press.)
                let near = on == n && self.time > when && self.time - when <= 0.5 && (here.x - was.x).hypot(here.y - was.y) <= 16.0;
                let count = if near && count < 3 { count + 1 } else { 1 };
                (self.clicks, self.selecting) = ((self.time, here, count, n), 1);
                if let Some((_, editing, since)) = &mut self.editing {
                    (editing.caret, editing.anchor, editing.obscured, *since) = (place, place, obscured, self.time);
                    match count {
                        2 => editing.select_word(),
                        3 => editing.select_line(),
                        _ => {}
                    }
                }
                self.geo[n as usize] = None;
            }
            // (Not where a Listener of the press gave it the focus, or moved it on.)
            None if self.editing.is_some() => {
                if self.focused == before {
                    self.set_focus(None);
                }
            }
            // (Where the focus is in a nested copy, the press is that copy's to place its caret or
            // take its focus away: if it does, it is off here too.)
            // ponytail: only the copy the focus is in: a press on another copy's TextInput does
            // not focus it (give every copy the press, through `each_nested`, if one should).
            None => {
                let (focus, copy) = (self.focused, self.focus_copy);
                if let Some(child) = focus.and_then(|n| self.copy_mut(n, copy)) {
                    let had = child.focused;
                    child.press_input(x, y, had);
                    let (lost, took) = (had.is_some() && child.focused.is_none(), child.selecting != 0);
                    if lost {
                        self.set_focus(None);
                    }
                    // (Its TextInput's press: no Layout here scrolls with it either.)
                    if took {
                        (0..2).for_each(|i| self.let_go(i));
                    }
                }
            }
        }
    }

    /// The place in TextInput `n`'s text nearest the artboard's point `at`.
    #[cfg(feature = "text")]
    fn input_place(&self, n: u32, at: P) -> usize {
        let local = self.world[n as usize].invert().map_or(at, |inv| inv.apply(at));
        let (shown, frame) = self.input_text(n, self.s(n, p::TEXT));
        crate::text::places(&[self.input_span(n, &shown)], frame).at(local.x, local.y)
    }

    /// The pointer moved with the press that placed a caret held, once further than the drag
    /// threshold (`slop`, on the surface: a press that only trembles keeps what it selected):
    /// what is selected goes from where the press began to it (Rive's drag); let go of, or taken
    /// by a scroll, it stops. Where the focus is in a nested copy, that copy's press.
    #[cfg(feature = "text")]
    fn select_to(&mut self, kind: Pointer, x: f32, y: f32, slop: f32) {
        let Some(inst) = self.editor().filter(|inst| inst.selecting != 0) else { return };
        let n = inst.editing.as_ref().expect("an editor edits").0;
        let (Pointer::Move, at) = inst.seen(kind, x, y) else {
            inst.selecting = 0;
            return;
        };
        let (on, from) = (inst.view.apply(at), inst.clicks.1);
        if inst.selecting == 1 && (on.x - from.x).hypot(on.y - from.y) <= slop {
            return;
        }
        inst.selecting = 2;
        let place = inst.input_place(n, at);
        if let Some((_, editing, since)) = inst.editing.as_mut().filter(|e| e.1.caret != place) {
            (editing.caret, *since) = (place, inst.time);
            inst.geo[n as usize] = None;
            inst.dirty = true;
        }
    }

    /// What TextInput `n` shows of `text` (bullets for what is `obscured`), and its frame: set as
    /// a Text in one Run, and in one line unless it is `multiline` (Rive's grows across), its
    /// lines set in its `height` as `verticalAlign` says.
    #[cfg(feature = "text")]
    fn input_text(&self, n: u32, text: &str) -> (String, crate::text::Frame) {
        let shown = if self.u(n, p::OBSCURED) != 0 { "\u{2022}".repeat(text.chars().count()) } else { text.to_string() };
        let multiline = self.u(n, p::MULTILINE) != 0;
        let frame = crate::text::Frame {
            width: self.f(n, p::WIDTH),
            height: self.f(n, p::HEIGHT),
            align: self.u(n, p::ALIGN),
            vertical: self.u(n, p::VERTICAL_ALIGN),
            line_height: self.f(n, p::LINE_HEIGHT),
            paragraph: 0.0,
            overflow: 0,
            nowrap: !multiline,
        };
        (shown, frame)
    }

    #[cfg(feature = "text")]
    fn input_span<'a>(&'a self, n: u32, text: &'a str) -> crate::text::Span<'a> {
        let asset = self.u(n, p::ASSET);
        crate::text::Span {
            font: self.file.objects.get(asset as usize).and_then(|o| o.bytes(p::BYTES)).unwrap_or(&[]),
            text,
            size: self.f(n, p::SIZE),
            weight: self.f(n, p::WEIGHT),
            axes: ["", self.s(n, p::AXES)],
            spacing: self.f(n, p::LETTER_SPACING),
        }
    }

    /// TextInput `n` laid out: its text's outline, and those of its Caret (a bar a unit wide,
    /// as tall as its line, where the caret is) and its Selection (a box along each line it is
    /// on); its box, from 0 across to its `width` or its lines' end, down its lines.
    #[cfg(feature = "text")]
    pub(crate) fn lay_input(&mut self, n: u32) {
        self.sync_editing();
        let (shown, frame) = self.input_text(n, self.s(n, p::TEXT));
        let span = self.input_span(n, &shown);
        let (outline, lines, _) = crate::text::layout(&[span], frame, &[], None);
        let places = crate::text::places(&[span], frame);
        let editing = self.editing.as_ref().filter(|e| e.0 == n).map(|e| (e.1.caret, e.1.selection()));
        let bar = |x0: f32, x1: f32, line: usize| {
            let (top, bottom) = places.lines.get(line).copied().unwrap_or((0.0, self.f(n, p::SIZE)));
            vec![geom::El::M(pt(x0, top)), geom::El::L(pt(x1, top)), geom::El::L(pt(x1, bottom)), geom::El::L(pt(x0, bottom)), geom::El::Z]
        };
        let (mut caret, mut selection) = (Vec::new(), Vec::new());
        if let Some((at, picked)) = editing {
            let stop = places.stops.get(at).copied().unwrap_or_default();
            caret = bar(stop.0, stop.0 + 1.0, stop.1);
            // (A box for each line from its first selected place to its last.)
            let mut from = picked.start;
            while from < picked.end {
                let line = places.stops[from].1;
                let to = (from..=picked.end).take_while(|i| places.stops[*i].1 == line).last().unwrap_or(from);
                // (Going on to the next line, it reaches its line's end: the last character's too.)
                let end = if to < picked.end { places.ends.get(line).copied().unwrap_or(places.stops[to].0) } else { places.stops[to].0 };
                selection.extend(bar(places.stops[from].0, end, line));
                from = to.max(from + 1);
            }
        }
        // (Where its caret is, for a host: its outline's first corner and the one below it.)
        if let [geom::El::M(a), _, geom::El::L(b), ..] = caret[..] {
            self.caret = [a.x, a.y, b.y];
        }
        let ab = self.def();
        let kids: Vec<(u32, u16)> = ab.nodes[n as usize].children.iter().map(|c| (*c, ab.nodes[*c as usize].ty)).collect();
        for (c, ty) in kids {
            match ty {
                t::CARET => self.geo[c as usize] = Some(Arc::new(caret.clone())),
                t::SELECTION => self.geo[c as usize] = Some(Arc::new(selection.clone())),
                _ => {}
            }
        }
        self.geo[n as usize] = Some(Arc::new(outline.concat()));
        // (An empty one, in one line, is a caret wide: something to press. One with a `height` is
        // that tall, wherever its lines are in it.)
        let (wide, tall) = (self.f(n, p::WIDTH).max(lines[2]).max(1.0), self.f(n, p::HEIGHT));
        if let Some(kept) = self.lines.get_mut(n as usize) {
            *kept = [0.0f32.min(lines[0]), if tall > 0.0 { lines[1].min(0.0) } else { lines[1] }, wide, lines[3].max(tall)];
        }
    }

    /// Whether the caret of TextInput `n` is shown now: while it has the focus, half a second
    /// on and half off from when it last moved.
    #[cfg(feature = "text")]
    pub(crate) fn caret_shown(&self, n: u32) -> bool {
        self.editing.as_ref().is_some_and(|(at, _, since)| *at == n && (((self.time - since) / 0.5) as u32).is_multiple_of(2))
    }

    /// A key, as Rive's goes: first the capture Listeners around the focus, outermost first
    /// (one naming the key takes it); then what is nested (the copy the focus is in, and the
    /// others' Listeners of no target); then from the focus outwards, where the first object
    /// with a Listener that hears it takes it; last this artboard's own, of no target. Whether a
    /// Listener reacted, and whether one took the key (nothing around it hears it then).
    fn key_in(&mut self, key: &str, down: bool) -> (bool, bool) {
        // Where the focus is as the key comes (neither a Listener here nor one in a copy that
        // moves it changes who hears this one), and only on what is shown.
        let focused = self.focused.filter(|f| self.shown(*f));
        let file = self.file.clone();
        let listeners = match self.player {
            Player::Machine { idx, .. } => &file.artboards[self.ab].machines[idx].listeners[..],
            _ => &[],
        };
        let event = if down { EVENT_KEY_DOWN } else { EVENT_KEY_UP };
        // (A key with no name, or one that was not text, is no key: not even "any key" hears it.)
        let hears = |l: &Listener| l.event == event && !key.is_empty() && l.key.as_deref().is_none_or(|k| k == key);
        // The objects around the focus, from it outwards.
        let mut path = Vec::new();
        let mut n = focused.unwrap_or(NONE);
        while n != NONE {
            path.push(n);
            n = self.def().nodes[n as usize].parent;
        }
        let mut heard = false;
        for &n in path.iter().rev() {
            let mut taken = false;
            for l in listeners.iter().filter(|l| l.capture && l.target == Some(n) && hears(l)) {
                self.react(l);
                (heard, taken) = (true, taken || l.key.is_some());
            }
            if taken {
                self.adopt();
                return (true, true);
            }
        }
        // Nested artboards hear it too, unless a `solo` hides them: first the copy the focus is
        // in, then, unless that took it, the rest (their Listeners of no target).
        let (mut nested, mut taken) = (std::mem::take(&mut self.nested), false);
        let inside = (focused, self.focus_copy);
        for first in [true, false] {
            for (node, copies) in &mut nested {
                let shown = self.shown(*node);
                for (c, child) in copies.iter_mut().enumerate().filter(|_| shown) {
                    if (inside == (Some(*node), c)) == first && !taken {
                        let (h, t) = child.key_in(key, down);
                        (heard, taken) = (heard || h, t);
                    }
                }
            }
        }
        self.nested = nested;
        self.adopt();
        if taken {
            return (heard, true);
        }
        for &n in &path {
            let mut took = false;
            for l in listeners.iter().filter(|l| !l.capture && l.target == Some(n) && hears(l)) {
                self.react(l);
                took = true;
            }
            if took {
                return (true, true);
            }
        }
        for l in listeners.iter().filter(|l| l.target.is_none() && hears(l)) {
            self.react(l);
            heard = true;
        }
        (heard, false)
    }

    /// A gamepad came: the host's number for it (`id`), whether it is laid out as the standard
    /// gamepad (W3C's), and its buttons' values (0 to 1; half or more is pressed) and its axes'
    /// (-1 to 1). `gamepad` Listeners that hear one connected hear it.
    pub fn gamepad_connected(&mut self, id: i32, standard: bool, buttons: &[f32], axes: &[f32]) {
        self.pads.retain(|pad| pad.0 != id);
        self.pads.push((id, standard, buttons.to_vec(), axes.to_vec()));
        self.pad_heard(id, 2, 0, 0.0, standard);
    }

    /// What changed on gamepad `id`: each (an axis?, which, its value now). All are taken in,
    /// then each is heard in turn, as Rive's. True where a `gamepad` Listener where the focus is
    /// hears one of those buttons or axes, as it goes down or up (as `key`'s: what none hears is
    /// the host's, and a button whose release is heard keeps its press too); false too where the
    /// gamepad never came, or a change names a button or an axis it has not (none is taken then).
    pub fn gamepad_update(&mut self, id: i32, changes: &[(bool, u32, f32)]) -> bool {
        let Some(at) = self.pads.iter().position(|pad| pad.0 == id) else { return false };
        let pad = &mut self.pads[at];
        if changes.iter().any(|&(axis, i, _)| i as usize >= if axis { pad.3.len() } else { pad.2.len() }) {
            return false;
        }
        for &(axis, i, value) in changes {
            let values = if axis { &mut pad.3 } else { &mut pad.2 };
            values[i as usize] = value;
        }
        let standard = pad.1;
        let mut heard = false;
        for &(axis, i, value) in changes {
            heard |= self.pad_heard(id, u32::from(axis), i, value, standard);
        }
        heard
    }

    /// Gamepad `id` went (one that never came, too): `gamepad` Listeners that hear one
    /// disconnected hear it.
    pub fn gamepad_disconnected(&mut self, id: i32) {
        let standard = self.pads.iter().find(|pad| pad.0 == id).is_some_and(|pad| pad.1);
        self.pads.retain(|pad| pad.0 != id);
        self.pad_heard(id, 3, 0, 0.0, standard);
    }

    /// A gamepad's event (`kind`: 0 a button, 1 an axis, 2 connected, 3 disconnected; `slot`,
    /// `value` of the button or axis), heard by the `gamepad` Listeners from the focus outwards
    /// (bubbling, as Rive's: no capture, and none takes it from those around it). With no focus,
    /// none hears it. True where one hears that button (down or up) or axis, or every event.
    // ponytail: not in nested artboards (Rive's sends them none either, but to scripts); pass
    // it on to the copy the focus is in, as `key_in` does, if a nested one's are wanted.
    fn pad_heard(&mut self, id: i32, kind: u32, slot: u32, value: f32, standard: bool) -> bool {
        let file = self.file.clone();
        let listeners = match self.player {
            Player::Machine { idx, .. } => &file.artboards[self.ab].machines[idx].listeners[..],
            _ => &[],
        };
        // (A button by the standard gamepad's place only where the gamepad is one: up to 16, an
        // axis up to 5; by `raw` the device's own. A press is half or more, as Rive's.)
        // (`now`: as it goes now; else down or up.)
        let matches = |&[gamepad, at, phase, raw]: &[u32; 4], now: bool| {
            let known = |most: u32| raw != 0 || (standard && at <= most);
            gamepad == kind
                && match kind {
                    0 => known(16) && at == slot && (!now || phase == 2 || (phase == 0) == (value >= 0.5)),
                    1 => known(5) && at == slot,
                    _ => true,
                }
        };
        let hears = |l: &Listener, now: bool| l.event == EVENT_GAMEPAD && (l.pads.is_empty() || l.pads.iter().any(|p| matches(p, now)));
        // (What an act's `padValue` reads: of the gamepad heard, as it is now; nothing of one that
        // went. Into a bool, 1 at half or more.)
        let (buttons, axes) = self.pads.iter().find(|pad| pad.0 == id).map(|pad| (pad.2.clone(), pad.3.clone())).unwrap_or_default();
        let read = |a: &crate::file::Act| match a.pad.0 {
            1 => f32::from(u8::from(buttons.get(a.pad.1 as usize).is_some_and(|v| *v >= 0.5))),
            2 => buttons.get(a.pad.1 as usize).copied().unwrap_or(0.0),
            3 => axes.get(a.pad.1 as usize).copied().unwrap_or(0.0),
            _ => value,
        };
        // (Those that hear it, found before any reacts: one that moves the focus moves no other.)
        let (mut heard, mut any) = (Vec::new(), false);
        let mut n = self.focused.filter(|f| self.shown(*f)).unwrap_or(NONE);
        while n != NONE {
            let on = || listeners.iter().filter(|l| l.target == Some(n));
            heard.extend(on().filter(|l| hears(l, true)));
            any |= on().any(|l| hears(l, false));
            n = self.def().nodes[n as usize].parent;
        }
        for l in heard {
            let acts: Vec<crate::file::Act> = l
                .acts
                .iter()
                .map(|a| match a.pad.0 {
                    0 => *a,
                    _ if self.def().vm[a.slot].ty == 1 => crate::file::Act { value: f32::from(u8::from(read(a) >= 0.5)), ..*a },
                    _ => crate::file::Act { value: read(a), ..*a },
                })
                .collect();
            self.react_with(l, &acts);
        }
        any
    }

    /// How far, in pixels of the surface, a press may go along a Layout that scrolls
    /// before it is a scroll and no longer a tap: 8 until set, and the host's to say (it
    /// knows the pointer and the screen). Less than nothing, without end, or not a number
    /// at all is not taken.
    pub fn set_drag_threshold(&mut self, pixels: f32) {
        if (0.0..f32::INFINITY).contains(&pixels) {
            self.slop = pixels;
        }
    }

    /// Feed a pointer event in surface pixels (the space of the last `render`), for a
    /// host that has one pointer with one button: `pointer_of` with both at 0.
    pub fn pointer(&mut self, kind: Pointer, x: f32, y: f32) {
        self.pointer_of(0, 0, kind, x, y);
    }

    /// Feed a pointer event in surface pixels (the space of the last `render`) from a
    /// host with several pointers (fingers, a mouse, a pen) and buttons: `pointer` is the
    /// host's number for the pointer, `button` the button that went down or up (0 is the
    /// primary one; a finger has only that). True when the event was the scene's.
    ///
    /// The scene has one pointer and one button. A press begins when a primary button
    /// goes down and ends when it goes up or its pointer leaves; what another button
    /// does is not the scene's. While a press is open no other pointer is the scene's,
    /// and one that came down beside it is not until it has been let go or has left, or
    /// presses again once the first is over.
    ///
    /// A press that moves a Layout that scrolls is a scroll: from then until the host
    /// reports `Up` or `Exit`, the Listeners hear nothing but that the pointer has left.
    /// The host has to report one of the two for every `Down`: until it does, the press
    /// is open, and the Layouts it holds follow every `Move`.
    pub fn pointer_of(&mut self, pointer: u32, button: u32, kind: Pointer, x: f32, y: f32) -> bool {
        // (Nowhere, by numbers that are none: it has left.)
        let (kind, x, y) = if (x - y).is_finite() { (kind, x, y) } else { (Pointer::Exit, 0.0, 0.0) };
        if button != 0 && matches!(kind, Pointer::Down | Pointer::Up) {
            return false;
        }
        let other = match self.press {
            Some(pressing) => pressing != pointer,
            None => kind != Pointer::Down && self.beside.contains(&pointer),
        };
        if kind != Pointer::Move {
            self.beside.retain(|p| *p != pointer);
        }
        if other {
            // ponytail: sixteen pointers beside a press are remembered; one more is taken
            // for a new pointer when the press is over (its moves and release are heard).
            if kind == Pointer::Down && self.beside.len() < 16 {
                self.beside.push(pointer);
            }
            return false;
        }
        // (What the wheel moved is looked at where the pointer is by then, if it is anywhere.)
        self.rolled = self.rolled.and((kind != Pointer::Exit).then_some((x, y)));
        self.press = match kind {
            Pointer::Down => Some(pointer),
            Pointer::Move => self.press,
            _ => None,
        };
        // What is under something opaque where the pointer is has none of it.
        self.look(x, y);
        // Then the Layouts that scroll, here and in what is nested, go with the pointer
        // (a pointer that is not pressing holds none: nothing to walk the tree for).
        // (`torn`: a drag is open on this press too, so a Layout has to be told from it.)
        let torn = kind == Pointer::Move && self.press.is_some() && self.dragging();
        let moved = (self.press.is_some() || kind != Pointer::Move) && self.drags(kind, x, y, self.slop, torn);
        // A press that has moved one is a scroll and no one's press any more: until it
        // is let go, for every Listener at every level, the pointer has left (which they
        // are told once). Let go, it is where it is again, on whatever is under it.
        let told = self.swiped;
        self.swiped = moved || (told && kind != Pointer::Down);
        // (`edge`: a press begins or is let go. A pointer that leaves the surface may
        // come back with the press still open.)
        let edge = matches!(kind, Pointer::Down | Pointer::Up);
        #[cfg(feature = "text")]
        let before = self.focused;
        match (self.swiped, told, kind) {
            (false, ..) => self.hear(kind, x, y, edge),
            (true, false, _) | (true, true, Pointer::Exit) => self.hear(Pointer::Exit, x, y, edge),
            (true, true, Pointer::Up) => self.hear(Pointer::Move, x, y, edge),
            _ => {} // the scroll goes on
        }
        // (A press on a TextInput, after the Listeners: a capture one may hold it. Its moves
        // select, till it is let go or a scroll takes it.)
        #[cfg(feature = "text")]
        match kind {
            Pointer::Down if !self.swiped => self.press_input(x, y, before),
            Pointer::Down => {}
            _ => self.select_to(if self.swiped || self.press.is_none() { Pointer::Exit } else { kind }, x, y, self.slop),
        }
        self.swiped &= self.press.is_some();
        // Let go of with something still going: that moves under the pointer from here on.
        if kind == Pointer::Up && self.going() {
            self.rolled = Some((x, y));
        }
        true
    }

    /// Marks what has something `opaque` over it at a point of the surface, here and
    /// (first) in what is nested: what is drawn is gone through from the top, each thing
    /// on its own, and once the point is on something opaque, all that comes after is
    /// under it. Nothing to do in a file that has nothing opaque.
    // ponytail: with anything opaque in the file, every nested instance is gone through
    // at every pointer event; a flag for each artboard (opaque here or in what it nests)
    // would pass most by. A Clip is not looked at: what one cuts off still shields.
    fn veil(&mut self, x: f32, y: f32) {
        if !self.file.veils {
            return;
        }
        let (kind, at) = self.seen(Pointer::Move, x, y);
        self.each_nested(kind, at, false, &mut |child, _| child.veil(x, y));
        let (mut under, mut covered) = (std::mem::take(&mut self.under), false);
        under.clear();
        under.resize(self.def().nodes.len(), false);
        self.inside = kind == Pointer::Move && self.within(at);
        // (What an artboard cuts off at its box is not there to be opaque.)
        if kind == Pointer::Move && self.open(at) {
            // In the order it is drawn (draw rules too), from the top: each over what comes
            // after it, and a group's own outline under what is in it.
            // ponytail: the list is made at every move of the pointer: keep it from the last
            // move if a scene with many opaque things lags.
            let mut marks = vec![None; self.def().nodes.len()];
            self.mark(0, false, at, &mut marks);
            for &n in self.painted(self.def(), 1.0).0.iter().rev() {
                if let Some(opaque) = marks[n as usize] {
                    under[n as usize] = covered;
                    covered = covered
                        || (opaque && self.hits(n, at))
                        || self.nested.iter().any(|(node, copies)| *node == n && copies.iter().any(|c| c.covers || (opaque && c.inside)));
                }
            }
        }
        // A nested artboard under something opaque has none of the pointer, at any level.
        for (node, copies) in &mut self.nested {
            if under[*node as usize] {
                copies.iter_mut().for_each(Instance::smother);
            }
        }
        (self.under, self.covers) = (under, covered);
    }
    /// What the pointer at surface `x`, `y` is in: the Clips by drawing there (`weigh`), then
    /// what is under something opaque (`veil`, which the weighing tells what is cut away).
    fn look(&mut self, x: f32, y: f32) {
        #[cfg(feature = "masks")]
        self.weigh(x, y);
        self.veil(x, y);
    }

    /// How much of each Clip by what its source draws is where the pointer is, here and in
    /// what is nested: its source drawn into the one pixel about the point, as the Clip would
    /// draw it (`drawn`), there where it covers half or more. (What drawing it asks of the
    /// host, and the views of what is nested in it, are as the last render left them.)
    #[cfg(feature = "masks")]
    fn weigh(&mut self, x: f32, y: f32) {
        if !self.file.weighs {
            return;
        }
        let (_, at) = self.seen(Pointer::Move, x, y);
        self.each_nested(Pointer::Move, at, false, &mut |child, _| child.weigh(x, y));
        let file = self.file.clone();
        let ab = &file.artboards[self.ab];
        let view = Mat { tx: 0.5 - at.x, ty: 0.5 - at.y, ..Mat::IDENTITY };
        let (asked, mut views) = (self.requests.len(), Vec::new());
        self.views(&mut views);
        let mut weighed = Vec::new();
        for c in 0..ab.nodes.len() as u32 {
            if ab.nodes[c as usize].ty != t::CLIP_NODE || self.u(c, p::CLIP) == 0 || self.u(c, p::BY) == 0 {
                continue;
            }
            let Some(src) = self.node_ref(c, p::SOURCE) else { continue };
            let cover = self.drawn(ab, src, &view, [0, 0, 1, 1], self.u(c, p::BY) == 2);
            weighed.push((c, cover[0] >= 128));
        }
        self.requests.truncate(asked);
        self.put_views(&mut views.into_iter());
        self.weighed = (at, self.steps, weighed);
    }

    /// The views of this instance and all nested in it, in a fixed order (`put_views` the same).
    #[cfg(feature = "masks")]
    fn views(&self, out: &mut Vec<Mat>) {
        out.push(self.view);
        self.nested.iter().flat_map(|(_, copies)| copies).for_each(|c| c.views(out));
    }
    #[cfg(feature = "masks")]
    fn put_views(&mut self, from: &mut impl Iterator<Item = Mat>) {
        self.view = from.next().unwrap_or(self.view);
        self.nested.iter_mut().flat_map(|(_, copies)| copies).for_each(|c| c.put_views(from));
    }
    fn smother(&mut self) {
        self.under.clear();
        self.under.resize(self.def().nodes.len(), true);
        self.nested.iter_mut().flat_map(|(_, copies)| copies).for_each(Instance::smother);
    }
    /// What can shield the pointer at `at` (`Some`, with whether it is in something opaque: a
    /// group's `opaque` is that of all in it): not what is cut away (scrolled out of its
    /// Layout), faded away, or not shown, nor what is in that.
    fn mark(&self, n: u32, mut opaque: bool, at: P, marks: &mut [Option<bool>]) {
        if self.cut(n, at) || (schema::is_drawable(self.def().nodes[n as usize].ty) && self.f(n, p::OPACITY) <= 0.0) {
            return;
        }
        opaque |= self.u(n, p::OPAQUE_TARGET) != 0;
        marks[n as usize] = Some(opaque);
        for &c in self.drawn_children(self.def(), n).iter() {
            self.mark(c, opaque, at, marks);
        }
    }

    /// Whether a point of the artboard is in its box.
    fn within(&self, at: P) -> bool {
        at.x >= 0.0 && at.y >= 0.0 && at.x <= self.width() && at.y <= self.height()
    }
    /// Whether what is at a point of the artboard is there to be touched: not cut off by
    /// its box (it clips unless told not to) or by an artboard around it. Only for where
    /// the pointer is, in a walk that came in through `each_nested`: see `off`.
    fn open(&self, at: P) -> bool {
        !self.off && (self.within(at) || self.u(0, p::CLIP) == 0)
    }
    fn veiled(&self, n: u32) -> bool {
        self.under.get(n as usize).is_some_and(|under| *under)
    }

    /// Where a point of the surface is in this artboard. Seen through a view that has
    /// no way back (scaled to nothing) the pointer is nowhere: it has left.
    fn seen(&self, kind: Pointer, x: f32, y: f32) -> (Pointer, P) {
        match self.view.invert() {
            Some(inv) => (kind, inv.apply(pt(x, y))),
            None => (Pointer::Exit, pt(0.0, 0.0)),
        }
    }

    /// Every artboard nested here with the pointer event that is for it, each seeing the
    /// surface through its own view. With `there`, one that is not there to touch has
    /// the pointer as gone: one that a `solo` hides, or that is scrolled out of the
    /// Layout it is in.
    fn each_nested(&mut self, kind: Pointer, at: P, there: bool, f: &mut dyn FnMut(&mut Instance, Pointer)) {
        let mut nested = std::mem::take(&mut self.nested);
        let cut = !self.open(at);
        for (node, copies) in &mut nested {
            // (One inside what a press holds as its own hears nothing of the pointer till it is let
            // go: see `claim`. A Layout in it that took the press before is told it ends.)
            if there && self.claim.is_some_and(|c| within_node(self.def(), *node, c)) {
                continue;
            }
            let kind = if there && !(self.shown(*node) && self.in_view(*node, at)) { Pointer::Exit } else { kind };
            // ponytail: every copy takes the event (most only to find that it is not for
            // them); pick the one under the pointer by its box when lists get long, minding
            // that a copy that does not clip can be touched outside its box.
            let (through, spots) = (self.view.mul(&self.world[*node as usize]), self.spots(*node, copies).collect::<Vec<_>>());
            for (child, at) in copies.iter_mut().zip(spots) {
                // Where a copy is on the surface, as it is drawn: also before it has been.
                child.view = through.mul(&at);
                child.off = cut;
                f(child, kind);
            }
        }
        self.nested = nested;
    }

    /// The Layouts that scroll, here and in what is nested, take hold, follow and let
    /// go. True when one of them moved.
    fn drags(&mut self, kind: Pointer, x: f32, y: f32, slop: f32, torn: bool) -> bool {
        let (kind, at) = self.seen(kind, x, y);
        let mut moved = self.scroll(kind, at, slop, torn);
        // Only a press has to find its Layout there: one that is held is followed
        // wherever the pointer goes, out of the box of the list around it too.
        self.each_nested(kind, at, kind == Pointer::Down, &mut |child, kind| moved |= child.drags(kind, x, y, slop, torn));
        moved
    }

    /// The Listeners, here and in what is nested, hear a pointer event. `edge`: with it
    /// a press began or was let go, also for those that are told something else (that
    /// the pointer has left them, or that it is back): what they were told in the press
    /// before does not last into the next.
    fn hear(&mut self, kind: Pointer, x: f32, y: f32, edge: bool) {
        let (kind, at) = self.seen(kind, x, y);
        let (within, there) = (self.within(at), self.open(at));
        let file = self.file.clone();
        let ab = &file.artboards[self.ab];
        let listeners = match self.player {
            Player::Machine { idx, .. } => &ab.machines[idx].listeners[..],
            _ => &[],
        };
        // (A new press holds nothing yet, whatever came before it.)
        if kind == Pointer::Down {
            self.claim = None;
        }
        // The capture Listeners first (Rive's capture phase: before what is inside their
        // targets, nested artboards too), then what is nested, then the rest.
        for capture in [true, false] {
            if !capture {
                // (What is nested and out of sight there is told that the pointer has left it;
                // not one in which a drag is open, which goes on wherever the pointer is: with
                // nothing else of it there to be touched, if it is out of sight.)
                self.each_nested(kind, at, true, &mut |child, told| {
                    let on = kind == Pointer::Move && child.dragging();
                    child.off |= on && told == Pointer::Exit;
                    child.hear(if on { kind } else { told }, x, y, edge)
                });
                self.adopt();
            }
            // (The capture Listeners outermost first: by their targets, a node's before what is in it.)
            let mut order: Vec<usize> = Vec::new();
            for (i, l) in listeners.iter().enumerate().filter(|l| l.1.capture == capture) {
                let at = l.target.unwrap_or(NONE);
                order.insert(if capture { order.partition_point(|o| listeners[*o].target.unwrap_or(NONE) <= at) } else { order.len() }, i);
            }
            for i in order {
                let l = &listeners[i];
                // (Inside what a press holds as its own, nothing hears the pointer, nor is told it
                // left; the target's own Listeners do.)
                if l.target.zip(self.claim).is_some_and(|(n, c)| n != c && within_node(ab, n, c)) {
                    continue;
                }
                let hit = kind != Pointer::Exit
                    && match l.target {
                        Some(n) => there && self.shown(n) && self.hit_node(n, at) && self.in_view(n, at),
                        None => there && within,
                    };
                let fire = match (l.event, kind) {
                    (0, _) => hit && !self.hover[i],
                    (1, _) => !hit && self.hover[i],
                    (2, Pointer::Down) | (5, Pointer::Move) => hit,
                    // A release must always be heard, or a press would stick: an `up` listener
                    // without a target fires wherever the pointer is released, and any `up`
                    // listener when the pointer leaves in the middle of a press that it saw
                    // begin (it left the surface, or the press became a scroll). That was the
                    // release: if the pointer comes back and is let go, it is not told again.
                    (3, Pointer::Up) => (hit || l.target.is_none()) && !self.let_go[i],
                    (3, Pointer::Exit) => self.pressed[i],
                    (4, Pointer::Up) => hit && self.pressed[i],
                    // A drag: the pointer moves in a press that began on the target, wherever it is by now.
                    (crate::file::EVENT_DRAG, Pointer::Move) => self.pressed[i],
                    _ => false,
                };
                self.hover[i] = hit;
                match kind {
                    Pointer::Down | Pointer::Up => (self.pressed[i], self.let_go[i]) = (hit && kind == Pointer::Down, false),
                    Pointer::Exit => (self.pressed[i], self.let_go[i]) = (false, self.let_go[i] || self.pressed[i]),
                    _ => {}
                }
                self.let_go[i] &= !edge;
                // What it moves to the pointer: where that is in the space the object's own `x` /
                // `y` are in, and how far the object is from there if it is to keep that
                // distance. (Not where the pointer left: it is nowhere then.)
                let grip = l.align.filter(|_| kind != Pointer::Exit).and_then(|(node, keep)| {
                    let to = self.frame(ab, node).invert()?.apply(at);
                    Some((node, to, if keep { (self.f(node, p::X) - to.x, self.f(node, p::Y) - to.y) } else { (0.0, 0.0) }))
                });
                if !fire {
                    // The distance that is kept: the one at a press on the target (where a
                    // drag begins), or else the one at the first firing; it lasts for as
                    // long as the pointer stays on the target.
                    if kind == Pointer::Down && self.pressed[i] {
                        self.held[i] = grip.map(|grip| grip.2);
                    } else if !hit {
                        self.held[i] = None;
                    }
                    continue;
                }
                if let Some((node, to, apart)) = grip {
                    let off = *self.held[i].get_or_insert(apart);
                    self.set(node, p::X, PVal::F(to.x + off.0));
                    self.set(node, p::Y, PVal::F(to.y + off.1));
                }
                // (A press that a `stopPropagation` one hears is its own, from here on: the
                // outermost's, for one inside it does not hear it.)
                if l.stop {
                    self.claim = l.target;
                }
                self.react(l);
            }
        }
        // (The press over, its hold is: let go of (also where a scroll took it), cancelled, or
        // the pointer gone.)
        if kind == Pointer::Exit || edge && kind != Pointer::Down {
            self.claim = None;
        }
    }

    /// A press on a Layout that scrolls takes hold of it, and once the pointer has gone
    /// further than the drag threshold along it, its content goes with the pointer, as far as it
    /// goes. A list in a list: the innermost under the pointer that scrolls sideways and
    /// the innermost that scrolls up and down are both held, each to move along its own
    /// way. True when a Layout moved.
    // ponytail: the wheel stops at the ends (no spring), leaves a Layout that
    // snaps where it turned it to, and a nested artboard's own scrolling Layout moves as
    // well as one around it that scrolls the same way: the innermost should have the drag first.
    fn scroll(&mut self, kind: Pointer, at: P, slop: f32, torn: bool) -> bool {
        // Whether it scrolls up and down, and where a point is in its own space: along
        // that, and across it.
        let place = |this: &Instance, l: u32, at: P| {
            let (own, tall) = (this.world[l as usize].invert()?.apply(at), this.way(l).0);
            Some(if tall { (tall, own.y, own.x) } else { (tall, own.x, own.y) })
        };
        let mut moved = false;
        // A scroll bar's thumb held goes with the pointer, and its Layout with it, as far as the
        // way along its track takes it; let go, it stays. (Before the Layouts: a press on one is
        // the bar's.)
        let along =
            |this: &Instance, track: u32, l: u32| this.world[track as usize].invert().map(|m| m.apply(at)).map(|own| if this.tall(l) { own.y } else { own.x });
        if let Some((track, l, mut grip, from, rate, gone)) = self.thumb {
            if kind == Pointer::Move {
                let Some(now) = along(self, track, l) else { return false };
                // (Once the pointer has gone further than the drag threshold: the hold moves by
                // that, so that nothing jumps. A tap is a press of what is there.)
                if !gone {
                    let (on, took) = (self.view.apply(at), self.view.apply(self.took));
                    let apart = (on.x - took.x).hypot(on.y - took.y);
                    if apart <= slop {
                        return false;
                    }
                    grip += (now - grip) * slop / apart;
                    self.thumb = Some((track, l, grip, from, rate, true));
                }
                let to = geom::within(from + (now - grip) * rate, 0.0, self.far[l as usize]);
                let moved = to != self.f(l, p::SCROLLED);
                self.scroll_to(l, to);
                return moved;
            }
            // (Let go: within its ends, from past one where it is `elastic`, and to a child's
            // start where it snaps. A press over one held, whose release was lost, begins afresh.)
            self.thumb = None;
            let ((lo, far), at) = (self.ends(l), self.f(l, p::SCROLLED));
            let rest = geom::within(at, lo, far);
            self.go(l, if self.u(l, p::SNAP) != 0 { self.snapped(l, rest) } else { rest }, at);
            if kind != Pointer::Down {
                return false;
            }
        }
        if kind == Pointer::Down {
            // (A press on its track beside it brings its middle there first.)
            for i in 0..self.bars.len() {
                let (t, l, start, way, long) = self.bars[i];
                let (track, far) = (self.def().nodes[t as usize].parent, self.far[l as usize]);
                let Some(now) = along(self, track, l)
                    .filter(|_| way > 0.0 && far > 0.0 && !self.driven(l) && self.u(l, p::INTERACTIVE) != 0 && self.shown(t) && self.pressable(track, at))
                else {
                    continue;
                };
                // (As a press on it does, a press on its bar stops what it was doing: going on
                // from a let go, coming to rest after the wheel.)
                self.glide.retain(|going| going.0 != l);
                for wheeled in &mut self.wheeled {
                    if wheeled.is_some_and(|w| w.0 == l) {
                        *wheeled = None;
                    }
                }
                if !self.hits(t, at) {
                    self.scroll_to(l, geom::within((now - start - long * 0.5) / way, 0.0, 1.0) * far);
                }
                // (A hold of a Layout whose release was lost is let go of.)
                (0..2).for_each(|i| self.let_go(i));
                // (From within its ends: one past an end, `elastic`, goes from the end the thumb shows.)
                let from = geom::within(self.f(l, p::SCROLLED), 0.0, far);
                (self.thumb, self.took) = (Some((track, l, now, from, far / way, false)), at);
                // (Not a scroll yet: the Listeners of what is pressed hear their press.)
                return false;
            }
        }
        match kind {
            Pointer::Down => {
                // (One that only bounces, all of it fitting, is held where no other is that way.)
                let (mut held, mut bounce) = ([None; 2], [None; 2]);
                let file = self.file.clone();
                for &l in file.artboards[self.ab].layouts.iter().rev() {
                    if self.scrolls(l, at) {
                        if let Some((tall, grip, _)) = place(self, l, at) {
                            // (Where the pointer would have it: past an end, further than it shows.)
                            let to = if self.far[l as usize] > 0.0 { &mut held } else { &mut bounce };
                            to[tall as usize].get_or_insert((l, grip, self.give(l, self.f(l, p::SCROLLED), true), false));
                            // A press on one that was still going stops it where it is, also
                            // where one inside it is what the press holds; not one that only
                            // bounces and is not held (below), which springs back on.
                            if self.far[l as usize] > 0.0 {
                                self.glide.retain(|going| going.0 != l);
                            }
                        }
                    }
                }
                for (held, bounce) in held.iter().zip(&bounce) {
                    if let (None, Some(bounce)) = (held, bounce) {
                        self.glide.retain(|going| going.0 != bounce.0);
                    }
                }
                let held = [held[0].or(bounce[0]), held[1].or(bounce[1])];
                self.drag = held;
                self.took = at;
                // (From where it shows: past an end of one that is `elastic`, not where the pointer would have it.)
                let shown = held.map(|held| held.map_or(0.0, |held| self.f(held.0, p::SCROLLED)));
                self.pace = shown.map(|at| (at, 0.0));
            }
            Pointer::Move => {
                for i in 0..2 {
                    let Some((l, mut grip, from, gone)) = self.drag[i] else { continue };
                    let Some((_, now, side)) = place(self, l, at) else { continue };
                    if !gone {
                        // How far the pointer has gone along it, on the surface: once that
                        // is more than the slop, the content follows from there on (the
                        // hold moves by the slop, so that nothing jumps). Against an end,
                        // where it cannot follow, the slop is not spent.
                        let (_, mx, my) = self.way(l);
                        let slop = slop / (mx * mx + my * my).sqrt();
                        // A press that a drag has too is the one's whose way the pointer
                        // sets off: across this Layout further than along it, it is the
                        // drag's, and the Layout lets go of it for good.
                        let across = place(self, l, self.took).map_or(0.0, |took| (side - took.2).abs());
                        // (Not where another Layout is held the other way: across this one is along that one.)
                        if torn && self.drag[1 - i].is_none() && across > slop && across > (grip - now).abs() {
                            self.let_go(i);
                            continue;
                        }
                        let held = grip - slop.copysign(grip - now);
                        if (grip - now).abs() <= slop || self.give(l, from + (held - now) * self.f(l, p::DRAG_RATE), false) == self.f(l, p::SCROLLED) {
                            continue;
                        }
                        grip = held;
                        self.drag[i] = Some((l, grip, from, true));
                    }
                    let to = self.give(l, from + (grip - now) * self.f(l, p::DRAG_RATE), false);
                    moved |= to != self.f(l, p::SCROLLED);
                    self.scroll_to(l, to);
                }
            }
            _ => (0..2).for_each(|i| self.let_go(i)),
        }
        moved
    }

    /// A Layout that scrolls is `to` along, which is within how far it can go (or past an end,
    /// one that is `elastic`: its `scrollProgress` stays at the end): both of the properties
    /// that say so are written, for what reads either in this step.
    fn scroll_to(&mut self, l: u32, to: f32) {
        let far = self.far[l as usize];
        self.part[l as usize] = if far > 0.0 { geom::within(to / far, 0.0, 1.0) } else { 0.0 };
        self.set(l, p::SCROLLED, PVal::F(to));
        self.set(l, p::SCROLL_PROGRESS, PVal::F(self.part[l as usize]));
    }

    /// The Layout held the `i`-th way is let go of. It goes on: as far as its speed takes
    /// it in its `momentum` (one that is `elastic`, past an end as a drag would show it), and
    /// to a child's start if it snaps (also when the press only stopped it); one that is past
    /// an end, back to it.
    fn let_go(&mut self, i: usize) {
        let Some((l, ..)) = self.drag[i].take() else { return };
        let (time, snap, at) = (self.f(l, p::MOMENTUM).max(0.0), self.u(l, p::SNAP) != 0, self.f(l, p::SCROLLED));
        let (lo, far) = self.ends(l);
        let past = !(lo..=far).contains(&at);
        if time > 0.0 || snap || past {
            let mut rest =
                if past { geom::within(at + self.pace[i].1 * time, lo, far) } else { self.give(l, self.give(l, at, true) + self.pace[i].1 * time, false) };
            if snap {
                rest = self.snapped(l, rest);
            }
            self.go(l, rest, at);
        }
    }

    /// A Layout at `at` goes on to `rest` (where it is that already, nothing is going), as each
    /// other one that is going goes on.
    fn go(&mut self, l: u32, rest: f32, at: f32) {
        self.glide.retain(|going| going.0 != l);
        if rest != at {
            self.glide.push((l, rest, at));
        }
    }

    /// Where a Layout that scrolls shows its content that the pointer would take to `raw`:
    /// within how far it can go, or, one that is `elastic`, past an end by what is past it to
    /// that power. `back`: the other way, where the pointer would have what shows at `raw`.
    fn give(&self, l: u32, raw: f32, back: bool) -> f32 {
        let ((lo, far), elastic) = (self.ends(l), self.f(l, p::ELASTIC).min(1.0));
        if elastic <= 0.0 {
            return geom::within(raw, lo, far);
        }
        let past = |by: f32| geom::pow(by, if back { 1.0 / elastic } else { elastic });
        if raw < lo {
            lo - past(lo - raw)
        } else if raw > far {
            far + past(raw - far)
        } else {
            raw
        }
    }

    /// Whether a Layout's content may be past its ends now: it is `elastic`, and a pointer
    /// holds it or it was let go of and is going.
    fn stretched(&self, l: u32) -> bool {
        self.f(l, p::ELASTIC) > 0.0
            && (self.drag.iter().flatten().any(|held| held.0 == l) || self.glide.iter().any(|going| going.0 == l) || self.thumb.is_some_and(|held| held.1 == l))
    }

    /// The nearest of where a Layout's children start to `rest` (none further than it can go;
    /// of one that goes round, in the time round nearest).
    fn snapped(&self, l: u32, rest: f32) -> f32 {
        let (far, lap) = (self.far[l as usize], self.laps[l as usize]);
        let placed = self.def().nodes[l as usize].draws.iter().map(|c| self.starts[*c as usize]);
        let stops = placed.filter(|start| start.is_finite()).map(|start| if lap > 0.0 { start + ((rest - start) / lap).round() * lap } else { start.min(far) });
        stops.min_by(|a, b| (a - rest).abs().total_cmp(&(b - rest).abs())).unwrap_or(rest)
    }

    /// Whether a Layout scrolls up and down (a column, or a row that wraps), and what one
    /// unit along the way it scrolls is on the surface.
    fn way(&self, l: u32) -> (bool, f32, f32) {
        let m = self.view.mul(&self.world[l as usize]);
        if self.tall(l) {
            (true, m.c, m.d)
        } else {
            (false, m.a, m.b)
        }
    }

    /// Where a Layout that scrolls can go: from its start to what does not fit, or, one that
    /// goes round, without end either way.
    fn ends(&self, l: u32) -> (f32, f32) {
        (if self.laps[l as usize] > 0.0 { f32::NEG_INFINITY } else { 0.0 }, self.far[l as usize])
    }

    /// Whether a Layout scrolls up and down: a column, or a row that wraps.
    fn tall(&self, l: u32) -> bool {
        (self.u(l, p::FLOW) == 1) != (self.u(l, p::WRAP) != 0)
    }

    /// Whether a Layout is there at `at` to be scrolled by hand: it has somewhere to go.
    fn scrolls(&self, l: u32, at: P) -> bool {
        // (One that is `elastic` bounces where it all fits, too.)
        let room = self.far.get(l as usize).is_some_and(|far| *far > 0.0 || (self.f(l, p::ELASTIC) > 0.0 && self.u(l, p::SCROLL) != 0));
        !self.driven(l) && room && self.u(l, p::INTERACTIVE) != 0 && self.pressable(l, at)
    }

    /// Whether a Layout's `scrolled` is where something else says: a Property bound to it one
    /// way, or what is playing keys it.
    fn driven(&self, l: u32) -> bool {
        self.def().binds.iter().any(|b| b.node == l && matches!(b.prop, p::SCROLLED | p::SCROLL_PROGRESS | p::SCROLL_INDEX) && b.dir == 0) || self.keyed(l)
    }

    /// Whether `n` is there at `at` for a press: shown, under it, not under something opaque,
    /// nor scrolled out of a Layout around it, nor where its artboard (or one around) cuts it off.
    fn pressable(&self, n: u32, at: P) -> bool {
        self.open(at) && !self.veiled(n) && self.shown(n) && self.hits(n, at) && self.in_view(n, at)
    }

    /// Whether what is playing keys a Layout's `scrolled`: the animation, or those of the
    /// states the machine's layers are in (and of the ones they are leaving).
    // ponytail: asked when a press begins and when the wheel turns. A Layout that is held
    // when a state begins to key it goes on following the pointer and is put back at
    // every step; and so is one that an animation posed by a joystick keys, always.
    fn keyed(&self, l: u32) -> bool {
        let ab = self.def();
        let keys = |a: usize| ab.anims[a].tracks.iter().any(|t| t.node == l && matches!(t.prop, p::SCROLLED | p::SCROLL_PROGRESS | p::SCROLL_INDEX));
        match &self.player {
            Player::None => false,
            Player::Anim { idx, .. } => keys(*idx),
            Player::Machine { idx, layers } => ab.machines[*idx].layers.iter().zip(layers).any(|(layer, at)| {
                let states = [Some(at.cur), at.from.map(|from| from.0)].into_iter().flatten().filter_map(|state| layer.states.get(state));
                states
                    .flat_map(|state| {
                        // (Of a blend, the two about its input: the second is never there at no weight. Of a direct state, all.)
                        let (first, second) = self.playing(state);
                        let direct = state.blend.iter().filter(|_| state.kind != 4).map(|blend| blend.0);
                        first.into_iter().chain(second.map(|second| second.0)).chain(direct)
                    })
                    .any(keys)
            }),
        }
    }

    /// The wheel was turned, or two fingers went over a trackpad, with the pointer at
    /// (`x`, `y`) on the surface: `dx` and `dy` are how far to scroll, in pixels of the
    /// surface, down and to the right being further into the content. The innermost
    /// Layout there that scrolls along it and has further to go that way goes by it; a
    /// Layout around it has what is across. True when one moved: where none did, the
    /// host lets what is around the scene scroll.
    pub fn wheel(&mut self, x: f32, y: f32, dx: f32, dy: f32) -> bool {
        self.look(x, y);
        let moved = self.roll(x, y, &mut (dx, dy));
        if moved {
            self.rolled = Some((x, y));
        }
        moved
    }
    /// Whether the wheel could ever scroll something here: a Layout whose `scroll` the
    /// file sets, binds or keys, in this artboard or in one nested in it. Where there
    /// is none the host need not pass the wheel on at all.
    pub fn can_scroll(&self) -> bool {
        fn any(file: &File, ab: usize, depth: u32) -> bool {
            let ab = &file.artboards[ab];
            ab.layouts.iter().any(|l| file.objects[ab.nodes[*l as usize].obj as usize].uint(p::SCROLL) == Some(1))
                || ab.binds.iter().any(|b| b.prop == p::SCROLL)
                || ab.anims.iter().flat_map(|a| &a.tracks).any(|t| t.prop == p::SCROLL)
                || depth < NEST_LEVELS && ab.nests.iter().any(|n| any(file, n.artboard, depth + 1))
        }
        any(&self.file, self.ab, 0)
    }
    /// `by` is what of the wheel is left for the Layouts further out.
    fn roll(&mut self, x: f32, y: f32, by: &mut (f32, f32)) -> bool {
        let (Pointer::Move, at) = self.seen(Pointer::Move, x, y) else { return false };
        // What is nested first: it is further in.
        let mut moved = false;
        self.each_nested(Pointer::Move, at, true, &mut |child, kind| moved |= kind == Pointer::Move && child.roll(x, y, by));
        let file = self.file.clone();
        for &l in file.artboards[self.ab].layouts.iter().rev() {
            if !self.scrolls(l, at) || self.u(l, p::WHEEL) == 0 {
                continue;
            }
            // It takes the part of the wheel that is along the way it scrolls (times its `dragRate`).
            let (_, mx, my) = self.way(l);
            let (was, part) = (self.f(l, p::SCROLLED), (by.0 * mx + by.1 * my) / (mx * mx + my * my));
            // (Past an end of one that is `elastic`, it brings it in, and takes it no further out.)
            let (lo, far) = self.ends(l);
            let to = geom::within(was + part * self.f(l, p::DRAG_RATE), was.min(lo), was.max(far));
            if part.is_finite() && to != was {
                self.scroll_to(l, to);
                *by = (by.0 - part * mx, by.1 - part * my);
                moved = true;
                if self.u(l, p::SNAP) != 0 {
                    self.wheeled[self.way(l).0 as usize] = Some((l, 0.0));
                }
                // A press that holds it goes on from where the wheel left it (as the pointer would
                // have it: past an end of one that is `elastic`, further than it showed).
                let by = self.give(l, to, true) - self.give(l, was, true);
                for held in self.drag.iter_mut().flatten().filter(|held| held.0 == l) {
                    held.2 += by;
                }
            }
        }
        moved
    }

    /// Whether `n` and what is in it are hidden at `at`: outside the box of a Layout
    /// that scrolls, or where one of its Clips cuts it away.
    // ponytail: a Clip's outline is tried by the usual rule, whatever `fillRule` it has,
    // and a group's outlines one by one: a hole that only the even-odd rule cuts, or that
    // two of them overlapping cut, can be touched; all of them as one path, if it matters.
    fn cut(&self, n: u32, at: P) -> bool {
        let ab = self.def();
        let node = &ab.nodes[n as usize];
        (node.ty == t::LAYOUT && self.u(n, p::SCROLL) != 0 && !self.hits(n, at))
            || node.children.iter().any(|c| {
                ab.nodes[*c as usize].ty == t::CLIP_NODE
                    && self.u(*c, p::CLIP) != 0
                    && self.node_ref(*c, p::SOURCE).is_some_and(|source| {
                        // (By what it draws: as `weigh` found it where the pointer is in this
                        // step; elsewhere, or after a step (the editor's picking, what moved under
                        // a pointer that did not), by all it draws, pictures and texts too.)
                        let drawn = cfg!(feature = "masks") && self.u(*c, p::BY) != 0;
                        #[cfg(feature = "masks")]
                        if drawn && self.weighed.0 == at && self.weighed.1 == self.steps {
                            if let Some(&(_, there)) = self.weighed.2.iter().find(|w| w.0 == *c) {
                                return there == (self.u(*c, p::INVERT) != 0);
                            }
                        }
                        self.outlined_by(source, drawn).iter().any(|o| self.hits(*o, at)) == (self.u(*c, p::INVERT) != 0)
                    })
            })
    }

    /// What a Clip whose `source` is `src` clips to: its own outline, or for a group (a
    /// Node or Bone, which has none) the outlines of all the Shapes drawn in it, as Rive's
    /// ClippingShape by what holds several. (Not what it clips: a Layout clipped to its
    /// own box is clipped to the box alone.)
    pub(crate) fn outlined(&self, src: u32) -> Vec<u32> {
        self.outlined_by(src, false)
    }

    /// `outlined`, or with `drawn` all that a group draws: its pictures and texts too.
    fn outlined_by(&self, src: u32, drawn: bool) -> Vec<u32> {
        let ty = |n: u32| self.def().nodes[n as usize].ty;
        if !matches!(ty(src), t::NODE | t::BONE) {
            return vec![src];
        }
        let (mut out, mut todo) = (Vec::new(), vec![src]);
        while let Some(n) = todo.pop() {
            if ty(n) == t::SHAPE || drawn && matches!(ty(n), t::IMAGE | t::TEXT_NODE) {
                out.push(n);
            }
            todo.extend(self.drawn_children(self.def(), n).iter());
        }
        out
    }

    /// Whether the Layouts that scroll around `n` show it at `at`: what is scrolled out
    /// of one is not there to touch.
    fn in_view(&self, n: u32, at: P) -> bool {
        let ab = self.def();
        let mut n = ab.nodes[n as usize].parent;
        while n != NONE {
            if self.cut(n, at) {
                return false;
            }
            n = ab.nodes[n as usize].parent;
        }
        true
    }

    /// A Listener heard its pointer event or its key: do what it says.
    fn react(&mut self, l: &Listener) {
        self.react_with(l, &l.acts);
    }

    /// `react`, with `acts` in place of its own (a gamepad's values in them: `padValue`).
    fn react_with(&mut self, l: &Listener, acts: &[crate::file::Act]) {
        self.act(acts, false);
        self.dirty = true;
        // Where its `focus` puts the focus (where it is, if nowhere else).
        let to = match l.focus {
            0 => return,
            crate::file::FOCUS_TARGET => l.target.filter(|n| self.focus_of(*n).is_some_and(|f| f.0) && self.shown(*n)).or(self.focused),
            // (As Tab: through what is nested too.)
            crate::file::FOCUS_NEXT | crate::file::FOCUS_PREVIOUS => {
                self.focus_next(l.focus == crate::file::FOCUS_PREVIOUS);
                return;
            }
            // (As the host's arrows: in a nested artboard, within the copy.)
            crate::file::FOCUS_LEFT..=crate::file::FOCUS_DOWN => {
                let way = [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)][(l.focus - crate::file::FOCUS_LEFT) as usize];
                self.focus_toward(way.0, way.1);
                return;
            }
            _ => None,
        };
        self.land(to, false);
    }

    // ---- the keyboard's focus (Rive's FocusData; docs/user/format.md, "Focus") ----------

    /// Node `n`'s Focus: whether it can have focus, whether Tab stops at it, its `edge`.
    fn focus_of(&self, n: u32) -> Option<(bool, bool, u32)> {
        self.def().focus.iter().find(|f| f.0 == n).map(|f| (f.1, f.2, f.3))
    }

    /// The focus goes to `to`: `blur` Listeners hear it leave what it was in and is no
    /// longer, then `focus` Listeners hear it come to what it is in and was not. (Neither
    /// moves the focus itself: a file cannot say so.)
    fn set_focus(&mut self, to: Option<u32>) {
        let from = std::mem::replace(&mut self.focused, to);
        if from == to {
            return;
        }
        self.dirty = true;
        // A TextInput that takes the focus is typed into from its end (Rive's); one that loses
        // it has no caret and nothing selected.
        #[cfg(feature = "text")]
        {
            self.editing = to.filter(|n| self.def().nodes[*n as usize].ty == t::TEXT_INPUT).map(|n| {
                let mut editing = crate::edit::Editing::new(self.s(n, p::TEXT));
                (editing.caret, editing.anchor) = (editing.text.len(), editing.text.len());
                (n, editing, self.time)
            });
            self.keep = self.editing.as_ref().map(|e| e.0);
            for n in [from, to].into_iter().flatten() {
                self.geo[n as usize] = None;
            }
        }
        // (Out of a nested artboard: what had it there hears it go.)
        let copy = self.focus_copy;
        if let Some(child) = from.and_then(|n| self.copy_mut(n, copy)) {
            child.set_focus(None);
        }
        let Player::Machine { idx, .. } = self.player else { return };
        let file = self.file.clone();
        for l in &file.artboards[self.ab].machines[idx].listeners {
            let Some(n) = l.target else { continue };
            let (was, is) = (from.is_some_and(|f| within_node(self.def(), f, n)), to.is_some_and(|t| within_node(self.def(), t, n)));
            if (l.event == EVENT_BLUR && was && !is) || (l.event == EVENT_FOCUS && is && !was) {
                self.react(l);
            }
        }
    }

    /// Where Tab goes from the focus (Shift-Tab with `back`): the next object in the
    /// document's order that Tab stops at and is shown, or the first if nothing has focus.
    /// Past the last of those inside a Focus, as its `edge` says: on to what follows it,
    /// back to the first inside it, or nowhere (None: the focus stays). Past the last of
    /// all, Some(None): the focus leaves the scene, for the host to move it on.
    fn next_stop(&self, back: bool) -> Option<Option<u32>> {
        let ab = self.def();
        let mut stops = self.stops();
        if back {
            stops.reverse();
        }
        let Some(at) = self.focused else { return Some(stops.first().copied()) };
        let mut next = stops.iter().copied().find(|n| if back { *n < at } else { *n > at });
        // The scopes the focus is in, innermost first (the focused object itself, where
        // others are inside it): where the next one is outside one, that one's `edge` says.
        let mut scope = at;
        while scope != NONE {
            let holds = scope != at || stops.iter().any(|n| *n != at && within_node(self.def(), *n, at));
            if let Some((.., edge)) = self.focus_of(scope).filter(|_| holds) {
                if next.is_some_and(|n| within_node(self.def(), n, scope)) {
                    break;
                }
                match edge {
                    1 => {
                        next = stops.iter().copied().find(|n| within_node(self.def(), *n, scope));
                        break;
                    }
                    2 => return None,
                    _ => {}
                }
            }
            scope = ab.nodes[scope as usize].parent;
        }
        Some(next)
    }

    /// The object Tab stops at (and that is shown) nearest to the focus the `way` (dx, dy) it
    /// goes on the screen: of those whose boxes lie past the focus's on that side, the one
    /// whose near edge is least far from it plus, counted twice, how far its middle is across
    /// (CSS's spatial navigation, as Rive's arrows have it); so never the focus, nor what
    /// holds it (its box holds the focus's). Within a scope around the focus whose `edge`
    /// keeps Tab in it (`loop`, `stop`). With
    /// nothing focused, the first in Tab's order. (Boxes are where the last step put them.)
    fn nearest(&self, way: (f32, f32)) -> Option<u32> {
        let ab = self.def();
        let mut scope = self.focused.map_or(NONE, |at| ab.nodes[at as usize].parent);
        while scope != NONE && !self.focus_of(scope).is_some_and(|f| f.2 != 0) {
            scope = ab.nodes[scope as usize].parent;
        }
        let stops = self.stops();
        let Some(at) = self.focused else { return stops.first().copied() };
        let (_, end, middle) = self.span(at, way);
        let mut best: Option<(f32, u32)> = None;
        for n in stops {
            let (near, far, across) = self.span(n, way);
            let score = (near - end).max(0.0) + 2.0 * (across - middle).abs();
            if near >= end - 0.5 && far > end && (scope == NONE || within_node(ab, n, scope)) && best.is_none_or(|b| score < b.0) {
                best = Some((score, n));
            }
        }
        best.map(|b| b.1)
    }

    /// Node `n`'s box as the least and the most of it along `way`, and its middle across it.
    fn span(&self, n: u32, way: (f32, f32)) -> (f32, f32, f32) {
        let m = self.world[n as usize];
        let b = self.bounds(self.def().nodes[n as usize].obj).unwrap_or([m.tx, m.ty, m.tx, m.ty]);
        let (x, y) = ((b[0] * way.0, b[2] * way.0), (b[1] * way.1, b[3] * way.1));
        (x.0.min(x.1) + y.0.min(y.1), x.0.max(x.1) + y.0.max(y.1), (b[0] + b[2]) * 0.5 * way.1 - (b[1] + b[3]) * 0.5 * way.0)
    }

    /// The objects Tab stops at that are shown, in the document's order; and the nested
    /// artboards with such an object in a copy, as Rive's focus goes on into them.
    fn stops(&self) -> Vec<u32> {
        let mut stops: Vec<u32> = self.def().focus.iter().filter(|f| f.1 && f.2 && self.shown(f.0)).map(|f| f.0).collect();
        // (Each where it is in the document's order: a sort would cost 2 KB of the lite.)
        for (n, copies) in &self.nested {
            if self.shown(*n) && copies.iter().any(|c| !c.stops().is_empty()) {
                stops.insert(stops.partition_point(|s| s < n), *n);
            }
        }
        stops
    }

    /// Copy `copy` of the nested artboard at node `n`.
    fn copy_mut(&mut self, n: u32, copy: usize) -> Option<&mut Instance> {
        self.nested.iter_mut().find(|nest| nest.0 == n)?.1.get_mut(copy)
    }

    /// The focus as what is nested has it after a press or a key there: on what took it in a
    /// copy (and off the rest), or, where it left the copy it was in, nowhere.
    // ponytail: a nested `next` past its last leaves the focus nowhere, not on the host's
    // next; walk on here if that matters.
    fn adopt(&mut self) {
        let (held, copy) = (self.focused, self.focus_copy);
        let mut took = None;
        for (n, copies) in &self.nested {
            for (c, child) in copies.iter().enumerate() {
                if child.focused.is_some() && (held, copy) != (Some(*n), c) {
                    took = Some((*n, c));
                }
            }
        }
        match took {
            Some((n, c)) => {
                for (m, copies) in &mut self.nested {
                    for (d, child) in copies.iter_mut().enumerate() {
                        if (*m, d) != (n, c) {
                            child.set_focus(None);
                        }
                    }
                }
                self.set_focus(Some(n));
                (self.focus_copy, self.dirty) = (c, true);
            }
            None if held.and_then(|n| self.copy_mut(n, copy)).is_some_and(|child| child.focused.is_none()) => self.set_focus(None),
            None => {}
        }
    }

    /// An arrow key: the focus goes to the nearest object Tab stops at the `way` (dx, dy) it
    /// points on the screen (see `nearest`), or with nothing focused to the first. False where
    /// there is none that way (the focus stays).
    pub fn focus_toward(&mut self, dx: f32, dy: f32) -> bool {
        // ponytail: in a nested artboard, within it only; out across its edge if that matters.
        let copy = self.focus_copy;
        if let Some(child) = self.focused.and_then(|n| self.copy_mut(n, copy)) {
            return child.focus_toward(dx, dy);
        }
        self.nearest((dx, dy)).map(|n| self.land(Some(n), false)).is_some()
    }

    /// Tab (or with `back`, Shift-Tab): the focus goes on to the next object in the
    /// document's order whose Focus Tab stops at (see `next_stop`). True while the focus is
    /// in the scene after it (it went on, or a scope's `stop` edge kept it); false where it
    /// left the scene, past the last of all (nothing has focus: the host moves its own on).
    pub fn focus_next(&mut self, back: bool) -> bool {
        // In a nested artboard: on within it, then into its next copy that has a stop (each
        // from its first, or with `back` its last), then on here.
        if let Some(c) = self.focused.and_then(|n| self.walk(n, self.focus_copy, back)) {
            self.focus_copy = c;
            return true;
        }
        let Some(to) = self.next_stop(back) else {
            // (A scope's `stop` past a nested artboard's last copy: back on that copy's last stop.)
            // (Or the nearest copy before it that has one: a `solo` may hide the last one's.)
            if let Some(n) = self.focused {
                let c = if back { 0 } else { self.copies(n).saturating_sub(1) };
                if let Some(c) = self.walk(n, c, !back) {
                    self.focus_copy = c;
                }
            }
            return true;
        };
        self.land(to, back);
        // (Tab into a TextInput selects all of it, as Rive's.)
        #[cfg(feature = "text")]
        if let Some((n, editing, since)) = &mut self.editing {
            (editing.anchor, editing.caret, *since) = (0, editing.text.len(), self.time);
            self.geo[*n as usize] = None;
        }
        to.is_some()
    }

    /// How many copies the nested artboard at `n` has (none for what is not one).
    fn copies(&self, n: u32) -> usize {
        self.nested.iter().find(|nest| nest.0 == n).map_or(0, |nest| nest.1.len())
    }

    /// The focus goes to `to`; on a nested artboard not already holding it, into its first copy
    /// that has a stop, or with `back` its last copy from its last (one of them has one: it is
    /// among the stops for that).
    // ponytail: an arrow into a nested artboard goes to its first stop, not its nearest.
    fn land(&mut self, to: Option<u32>, back: bool) {
        self.set_focus(to);
        let Some(n) = to else { return };
        let copy = self.focus_copy;
        if self.copy_mut(n, copy).is_some_and(|child| child.focused.is_some()) {
            return;
        }
        let last = self.copies(n).saturating_sub(1);
        if let Some(c) = self.walk(n, if back { last } else { 0 }, back) {
            self.focus_copy = c;
        }
    }

    /// Tab in the nested artboard at `n` from copy `c` on (back with `back`), nearest first:
    /// the copy in which the focus went on, if one.
    fn walk(&mut self, n: u32, mut c: usize, back: bool) -> Option<usize> {
        while let Some(child) = self.copy_mut(n, c) {
            if child.focus_next(back) {
                return Some(c);
            }
            c = if back { c.checked_sub(1)? } else { c + 1 };
        }
        None
    }

    /// The focus goes to the object named `name` (one that has a Focus that lets it, and is
    /// shown), or with None off everything. False where there is no such object.
    pub fn focus(&mut self, name: Option<&str>) -> bool {
        let Some(name) = name else {
            self.set_focus(None);
            return true;
        };
        let ab = self.def();
        let found =
            ab.focus.iter().find(|f| f.1 && self.shown(f.0) && self.file.objects[ab.nodes[f.0 as usize].obj as usize].str(p::NAME) == Some(name)).map(|f| f.0);
        if found.is_some() {
            self.set_focus(found);
        }
        found.is_some()
    }

    /// The name of the object that has the keyboard's focus ("" for one without a name).
    pub fn focused(&self) -> Option<&str> {
        // (Inside a nested artboard, what has it there.)
        let nested = self.focused.and_then(|n| self.nested.iter().find(|nest| nest.0 == n)?.1.get(self.focus_copy));
        match nested {
            Some(child) => child.focused(),
            None => self.focused.map(|n| self.file.objects[self.def().nodes[n as usize].obj as usize].str(p::NAME).unwrap_or("")),
        }
    }

    /// Outline of a Shape / Text / Artboard node in its own space.
    pub(crate) fn contours(&self, n: u32, tol: f32) -> Vec<Contour> {
        let mut out = Vec::new();
        let ab = self.def();
        match ab.nodes[n as usize].ty {
            t::ARTBOARD => {
                let (w, h) = (self.width(), self.height());
                out.push(Contour { pts: vec![pt(0.0, 0.0), pt(w, 0.0), pt(w, h), pt(0.0, h)], closed: true });
            }
            t::TEXT_NODE | t::RUN | t::TEXT_INPUT | t::CARET | t::SELECTION => geom::flatten(&self.geometry(n), &Mat::IDENTITY, tol, &mut out),
            // (One that measured nothing takes no room.)
            t::SCRIPTED_LAYOUT if self.sizes.get(n as usize).is_none_or(|s| *s == (0.0, 0.0)) => {}
            // A Layout's box, from its corner, at the size it came to (a ScriptedLayout's, its
            // script's measure).
            t::LAYOUT | t::SCRIPTED_LAYOUT => {
                let (w, h) = self.sizes.get(n as usize).copied().unwrap_or_default();
                geom::flatten(&geom::rect(w, h, [self.f(n, p::RADIUS); 4]), &Mat::trs(w * 0.5, h * 0.5, 0.0, 1.0, 1.0), tol, &mut out);
            }
            t::IMAGE | t::MODEL => {
                let (w, h) = self.box_size(n);
                geom::flatten(&geom::rect(w, h, [0.0; 4]), &Mat::IDENTITY, tol, &mut out);
            }
            _ => {
                for &g in &ab.nodes[n as usize].children {
                    if schema::is_geometry(ab.nodes[g as usize].ty) {
                        geom::flatten(&self.geometry(g), &self.local_matrix(g), tol, &mut out);
                    }
                }
            }
        }
        out
    }

    /// Width / height of an Image or Model node (an Image defaults to its pixel size).
    pub(crate) fn box_size(&self, n: u32) -> (f32, f32) {
        let (mut w, mut h) = (self.f(n, p::WIDTH), self.f(n, p::HEIGHT));
        if (w <= 0.0 || h <= 0.0) && self.def().nodes[n as usize].ty == t::IMAGE {
            let asset = self.u(n, p::ASSET);
            if let Some(img) = self.file.images.lock().unwrap_or_else(|e| e.into_inner()).get(&asset) {
                (w, h) = (img.w as f32, img.h as f32);
            } else {
                let a = self.file.objects.get(asset as usize);
                (w, h) = (a.and_then(|a| a.float(p::WIDTH)).unwrap_or(0.0), a.and_then(|a| a.float(p::HEIGHT)).unwrap_or(0.0));
            }
        }
        (w, h)
    }

    /// Local outline of a geometry or text node (cached by `render`).
    pub(crate) fn geometry(&self, n: u32) -> Arc<Path> {
        if let Some(g) = &self.geo[n as usize] {
            return g.clone();
        }
        let (w, h) = (self.f(n, p::WIDTH), self.f(n, p::HEIGHT));
        Arc::new(match self.def().nodes[n as usize].ty {
            // (A corner of no radius of its own has the first's.)
            t::RECTANGLE => {
                let r = self.f(n, p::RADIUS);
                // (One the file gives no radius of its own, which nothing keys nor binds: the
                // compiler gives one that is keyed or bound the first's, `json.rs`.)
                let own = |key| match self.get(n, key) {
                    Some(PVal::F(v)) => *v,
                    _ => r,
                };
                geom::rect(w, h, [r, own(p::RADIUS_TR), own(p::RADIUS_BR), own(p::RADIUS_BL)])
            }
            t::ELLIPSE => geom::ellipse(w, h),
            t::POLYGON => geom::star(self.u(n, p::POINTS), w, h, 1.0, false),
            t::STAR => geom::star(self.u(n, p::POINTS), w, h, self.f(n, p::INNER_RADIUS), true),
            t::PATH => match self.get(n, p::D) {
                Some(PVal::P(path)) => match self.skinned(n, path) {
                    Some(bent) => bent,
                    None => return path.clone(),
                },
                _ => Path::new(),
            },
            t::TEXT_NODE => self.text_outlines(n).0.concat(),
            // Its part of its Text. `draw` lays a Text out once for all of its Runs; this
            // is for a Run asked about before anything was drawn.
            t::RUN => {
                let text = self.def().nodes[n as usize].parent;
                let at = self.def().runs(text).position(|run| run == n);
                self.text_outlines(text).0.into_iter().nth(at.unwrap_or(0)).unwrap_or_default()
            }
            _ => Path::new(),
        })
    }

    /// The outline of Path `n` with each point where its bones carry it from the bind pose:
    /// the mean of the bones' answers, by weight. None when no Skin holds the path.
    fn skinned(&self, n: u32, path: &Path) -> Option<Path> {
        let inv = self.world[n as usize].invert()?;
        // Per Skin: out of the path's space, along with the bone since the bind pose, and back.
        let mut held = Vec::new();
        for (s, bind) in self.def().skins.iter().zip(&self.bind) {
            if let (true, Some(bind)) = (s.path == n, bind) {
                held.push((inv.mul(&self.world[s.bone as usize]).mul(bind), &s.weights[..]));
            }
        }
        if held.is_empty() {
            return None;
        }
        let (mut bent, mut i) = (path.clone(), 0);
        for el in &mut bent {
            for p in el.points().into_iter().flatten() {
                let (mut sum, mut x, mut y) = (0.0, 0.0, 0.0);
                for (m, weights) in &held {
                    // A point that `d` was keyed to add, beyond the weights, is not held.
                    let w = if weights.is_empty() { 1.0 } else { weights.get(i).copied().unwrap_or(0.0) };
                    let q = m.apply(*p);
                    (sum, x, y) = (sum + w, x + q.x * w, y + q.y * w);
                }
                // A point no bone holds stays where the path has it.
                if sum > 0.0 {
                    *p = pt(x / sum, y / sum);
                }
                i += 1;
            }
        }
        Some(bent)
    }

    /// Lay Text `n` out once, for itself and for each of its Runs, and keep the box of its lines.
    pub(crate) fn lay_text(&mut self, n: u32) {
        let (outlines, lines, tints) = self.text_outlines(n);
        let runs: Vec<u32> = self.def().runs(n).collect();
        for (run, outline) in runs.iter().zip(&outlines) {
            self.geo[*run as usize] = Some(Arc::new(outline.clone()));
        }
        self.tints.retain(|(node, ..)| *node != n && !runs.contains(node));
        self.tints.extend(tints.into_iter().map(|(span, alpha, outline)| (runs.get(span).copied().unwrap_or(n), alpha, Arc::new(outline))));
        self.geo[n as usize] = Some(Arc::new(outlines.concat()));
        if let Some(kept) = self.lines.get_mut(n as usize) {
            *kept = lines;
        }
    }

    /// The outlines of Text `text`, laid out: one per Run, or just its own without Runs.
    /// And the box of its lines.
    #[cfg(feature = "text")]
    pub(crate) fn text_outlines(&self, text: u32) -> crate::text::Laid {
        let ab = self.def();
        let mut runs: Vec<u32> = ab.runs(text).collect();
        // The Text's Modifiers and its Runs' (each for its Run alone), in the order of the document.
        let within = |n: u32| ab.nodes[n as usize].children.iter().copied().filter(|c| ab.nodes[*c as usize].ty == t::MODIFIER);
        // (A Modifier's own range, and its Ranges' (mode and clamp theirs alone; their `units`
        // the Modifier's unless they say).)
        let range = |r: u32, units: u32| crate::text::Range {
            // (As it is now, keyed or bound; else as the file has it; else the Modifier's.)
            units: match self.get(r, p::UNITS) {
                Some(PVal::U(u)) => *u,
                _ => self.file.objects[ab.nodes[r as usize].obj as usize].uint(p::UNITS).map_or(units, |u| u as u32),
            },
            by_index: self.u(r, p::BY_INDEX) != 0,
            range: [p::START, p::END, p::SHIFT].map(|key| self.f(r, key)),
            falloff: [p::FALLOFF_FROM, p::FALLOFF_TO].map(|key| self.f(r, key)),
            ease: (self.u(r, p::INTERP) == 2).then(|| [p::EASE_X1, p::EASE_Y1, p::EASE_X2, p::EASE_Y2].map(|key| self.f(r, key))),
            strength: self.f(r, p::STRENGTH),
            invert: self.u(r, p::INVERT) != 0,
            mode: self.u(r, p::RANGE_MODE),
            clamp: self.u(r, p::CLAMP) != 0,
        };
        let modifier = |span: Option<usize>, m: u32| crate::text::Modifier {
            span,
            units: self.u(m, p::UNITS),
            ranges: std::iter::once(m)
                .chain(ab.nodes[m as usize].children.iter().copied().filter(|c| ab.nodes[*c as usize].ty == t::RANGE))
                .map(|r| range(r, self.u(m, p::UNITS)))
                .collect(),
            by: [p::X, p::Y, p::ROTATION, p::SCALE_X, p::SCALE_Y].map(|key| self.f(m, key)),
            origin: [p::ORIGIN_X, p::ORIGIN_Y].map(|key| self.f(m, key)),
            opacity: self.f(m, p::OPACITY),
        };
        let mut modifiers = Vec::new();
        for &c in &ab.nodes[text as usize].children {
            match (ab.nodes[c as usize].ty, runs.iter().position(|run| *run == c)) {
                (t::MODIFIER, _) => modifiers.push(modifier(None, c)),
                (_, Some(span)) => modifiers.extend(within(c).map(|m| modifier(Some(span), m))),
                _ => {}
            }
        }
        if runs.is_empty() {
            runs.push(text);
        }
        let span = |run: &u32| {
            // A Run that names no font is set in its Text's.
            let asset = [*run, text].map(|n| self.u(n, p::ASSET)).into_iter().find(|a| *a != NONE).unwrap_or(NONE);
            crate::text::Span {
                font: self.file.objects.get(asset as usize).and_then(|o| o.bytes(p::BYTES)).unwrap_or(&[]),
                text: self.s(*run, p::TEXT),
                size: self.f(*run, p::SIZE),
                weight: self.f(*run, p::WEIGHT),
                axes: [if *run == text { "" } else { self.s(text, p::AXES) }, self.s(*run, p::AXES)],
                spacing: self.f(*run, p::LETTER_SPACING),
            }
        };
        let spans: Vec<_> = runs.iter().map(span).collect();
        let frame = crate::text::Frame {
            width: self.f(text, p::WIDTH),
            height: self.f(text, p::HEIGHT),
            align: self.u(text, p::ALIGN),
            vertical: self.u(text, p::VERTICAL_ALIGN),
            line_height: self.f(text, p::LINE_HEIGHT),
            paragraph: self.f(text, p::PARAGRAPH_SPACING),
            overflow: self.u(text, p::OVERFLOW),
            nowrap: self.u(text, p::NO_WRAP) != 0,
        };
        // Flat, unless it follows a Shape (and only a Shape: a file could name anything).
        let Some(shape) = self.node_ref(text, p::FOLLOW).filter(|shape| self.def().nodes[*shape as usize].ty == t::SHAPE) else {
            return crate::text::layout(&spans, frame, &modifiers, None);
        };
        // Text on a path: the Shape's outline, seen from where the Text is. With no
        // outline to stand on (a Shape scaled to nothing), there is no text.
        let (outline, length) = self.followed(text, shape).unwrap_or_default();
        // A closed outline goes round and round (so `position` wraps); an open one ends.
        let (position, round) = (self.f(text, p::POSITION), length > 0.0 && outline.iter().all(|c| c.closed));
        let start = if round { geom::wrap(position, 1.0) } else { position } * length;
        let along = |d: f32| geom::point_at(&outline, if round { geom::wrap(start + d, length) } else { start + d }).filter(|_| start + d >= 0.0 || round);
        // No box to wrap in or keep to: `align` sets the text from, about or up to `position`.
        crate::text::layout(&spans, crate::text::Frame { width: 0.0, height: 0.0, ..frame }, &modifiers, Some(&along))
    }

    /// The outline of `shape` in the space of Text `text`, and its length. None when
    /// there is none to speak of.
    #[cfg(feature = "text")]
    fn followed(&self, text: u32, shape: u32) -> Option<(Vec<Contour>, f32)> {
        let to_text = self.world[text as usize].invert()?.mul(&self.world[shape as usize]);
        // Flattened finely: a letter turns with the piece it stands on, and pieces as long
        // as a letter would turn it in steps.
        let mut outline = self.contours(shape, 0.01 / to_text.max_scale().max(1e-6));
        geom::transform_contours(&mut outline, &to_text);
        // Seen in a mirror (the Shape or the Text is flipped), the outline runs the other
        // way: walk it backwards, from the same start, so the text stays on its side of it.
        if to_text.a * to_text.d - to_text.b * to_text.c < 0.0 {
            for c in &mut outline {
                c.pts.reverse();
                if c.closed {
                    c.pts.rotate_right(1);
                }
            }
        }
        let length = geom::length(&outline);
        (length > 0.0).then_some((outline, length))
    }
    #[cfg(not(feature = "text"))]
    pub(crate) fn text_outlines(&self, _text: u32) -> (Vec<Path>, [f32; 4], Vec<(usize, f32, Path)>) {
        (Vec::new(), [0.0; 4], Vec::new())
    }

    /// Does artboard-space point `at` land on the outline of drawable node `n` itself?
    // ponytail: by the nonzero rule, whatever a Fill's or a Clip's rule (format.md says
    // so); each Fill's rule, as `draw` takes it, if a hole that takes presses matters.
    fn hits(&self, n: u32, at: P) -> bool {
        // (A TextInput by its box: an empty one is pressed too.)
        if self.def().nodes[n as usize].ty == t::TEXT_INPUT {
            let [x0, y0, x1, y1] = self.lines[n as usize];
            return self.world[n as usize].invert().map(|inv| inv.apply(at)).is_some_and(|p| p.x >= x0 && p.x <= x1 && p.y >= y0 && p.y <= y1);
        }
        matches!(self.def().nodes[n as usize].ty, t::SHAPE | t::TEXT_NODE | t::IMAGE | t::MODEL | t::LAYOUT | t::SCRIPTED_LAYOUT)
            && self.world[n as usize].invert().is_some_and(|inv| geom::contains(&self.contours(n, 0.25), inv.apply(at)))
    }

    /// The children of `n` that are drawn, bottom first: document order, rearranged by
    /// `order`, and only the `solo` child when the node has one (with `all`, every one).
    pub(crate) fn drawn_children<'a>(&self, ab: &'a Artboard, n: u32) -> Cow<'a, [u32]> {
        self.children_drawn(ab, n, false)
    }

    pub(crate) fn children_drawn<'a>(&self, ab: &'a Artboard, n: u32, all: bool) -> Cow<'a, [u32]> {
        let node = &ab.nodes[n as usize];
        let solo = if node.ty == t::NODE && !all { self.u(n, p::SOLO) as usize } else { 0 };
        let shown = if solo > 0 { node.draws.get(solo - 1..solo).unwrap_or(&[]) } else { &node.draws[..] };
        if shown.iter().all(|c| self.f(*c, p::ORDER) == 0.0) {
            return Cow::Borrowed(shown);
        }
        let mut keyed: Vec<(f32, u32)> = shown.iter().map(|c| (self.f(*c, p::ORDER), *c)).collect();
        geom::sort_keyed(&mut keyed); // stable: ties keep document order
        Cow::Owned(keyed.into_iter().map(|k| k.1).collect())
    }

    /// Is node `n` drawn, or does a `solo` above it leave it out?
    fn shown(&self, n: u32) -> bool {
        let ab = self.def();
        let mut n = n;
        loop {
            let parent = ab.nodes[n as usize].parent;
            if parent == NONE {
                return true;
            }
            if !self.drawn_children(ab, parent).contains(&n) {
                return false;
            }
            n = parent;
        }
    }

    /// Does artboard-space point `at` land on node `n` or anything drawn inside it, with
    /// nothing opaque over that?
    fn hit_node(&self, n: u32, at: P) -> bool {
        !self.cut(n, at) && ((self.hits(n, at) && !self.veiled(n)) || self.drawn_children(self.def(), n).iter().any(|c| self.hit_node(*c, at)))
    }

    /// The top-most drawable at artboard-space point `at`, in or under node `n`.
    fn top_hit(&self, n: u32, at: P) -> Option<u32> {
        if self.cut(n, at) {
            return None;
        }
        self.drawn_children(self.def(), n).iter().rev().find_map(|c| self.top_hit(*c, at)).or_else(|| self.hits(n, at).then_some(n))
    }

    /// File index of the top-most drawable under surface pixel `x, y` (editor picking).
    pub fn hit_test(&self, x: f32, y: f32) -> Option<u32> {
        let at = self.view.invert()?.apply(pt(x, y));
        self.top_hit(0, at).map(|n| self.def().nodes[n as usize].obj)
    }

    /// Artboard-space bounding box `[x0, y0, x1, y1]` of an object and its descendants.
    pub fn bounds(&self, obj: u32) -> Option<[f32; 4]> {
        let n = *self.def().local.get(&obj)?;
        let mut all = Vec::new();
        let mut stack = vec![n];
        while let Some(n) = stack.pop() {
            let node = &self.def().nodes[n as usize];
            if matches!(node.ty, t::ARTBOARD | t::SHAPE | t::TEXT_NODE | t::RUN | t::IMAGE | t::MODEL | t::LAYOUT | t::TEXT_INPUT | t::SCRIPTED_LAYOUT) {
                let mut cs = self.contours(n, 0.25);
                geom::transform_contours(&mut cs, &self.world[n as usize]);
                all.extend(cs);
            } else if schema::is_geometry(node.ty) {
                let mut cs = Vec::new();
                geom::flatten(&self.geometry(n), &self.world[n as usize], 0.25, &mut cs);
                all.extend(cs);
            }
            // Geometry and what is drawn inside; not what a `solo` leaves out.
            let drawn = self.drawn_children(self.def(), n);
            stack.extend(
                node.children.iter().filter(|c| schema::has_transform(self.def().nodes[**c as usize].ty) && (!node.draws.contains(c) || drawn.contains(c))),
            );
        }
        geom::bounds(&all)
    }

    /// Node -> artboard transform of an object (editor handles).
    pub fn world_matrix(&self, obj: u32) -> Option<Mat> {
        self.def().local.get(&obj).map(|n| self.world[*n as usize])
    }

    // ---- rendering -------------------------------------------------------------------

    /// The transform that fits this artboard into a `w` x `h` surface, placed at `ax`, `ay`
    /// of the room that is left over (or of the overflow): 0 = left / top, 0.5 = center,
    /// 1 = right / bottom.
    pub fn fit(&self, fit: Fit, ax: f32, ay: f32, w: f32, h: f32) -> Mat {
        let (aw, ah) = (self.width(), self.height());
        if aw <= 0.0 || ah <= 0.0 {
            return Mat::IDENTITY;
        }
        let (rx, ry) = (w / aw, h / ah);
        let (sx, sy) = match fit {
            Fit::Contain => (rx.min(ry), rx.min(ry)),
            Fit::Cover => (rx.max(ry), rx.max(ry)),
            Fit::Fill => (rx, ry),
            Fit::None => (1.0, 1.0),
            Fit::FitWidth => (rx, rx),
            Fit::FitHeight => (ry, ry),
            Fit::ScaleDown => (rx.min(ry).min(1.0), rx.min(ry).min(1.0)),
        };
        Mat { a: sx, b: 0.0, c: 0.0, d: sy, tx: (w - aw * sx) * ax, ty: (h - ah * sy) * ay }
    }

    /// Draw into a premultiplied RGBA8 surface of `w * h * 4` bytes. `view` maps artboard
    /// units to pixels (see `fit`). The surface is drawn over, not cleared.
    pub fn render(&mut self, raster: &mut Raster, px: &mut [u8], w: u32, h: u32, view: Mat) {
        if let Some(mut cpu) = crate::raster::Cpu::new(raster, px, w, h) {
            self.render_with(&mut cpu, view);
        }
    }

    /// Draw through `r`, a renderer of the host's own (see `raster::Renderer`), ready for
    /// the frame; `view` as `render`'s.
    pub fn render_with(&mut self, r: &mut impl crate::raster::Renderer, view: Mat) {
        self.requests.clear();
        // (A record's requests, only: the corners a host holds go with its next record, not a render.)
        if r.records() {
            self.model_requests.clear();
        }
        self.draw(r, view, 1.0);
    }

    /// Say the host draws 3D Models on the GPU (its compositor of the frame's stream), in textures
    /// of at most `most` texels a side (its GPU's): a recorded frame has each as an image of no
    /// pixels, and a request of its triangles (`model_requests`); one whose texture, its
    /// corners' (1024 texels a row), or its picture would pass `most` is in the stream as the CPU draws it, as
    /// all are with `most` 0. A render draws on the CPU either way. (A build without `model3d`,
    /// the lite, draws them on the CPU always.)
    pub fn set_models_drawn(&mut self, most: u32) {
        // (Not a change of the frame: the GPU draws it as the CPU would. A host may turn it on
        // around its own records alone.)
        self.models_drawn = most;
    }

    /// The Models the last record has drawn on the GPU (see `set_models_drawn`).
    pub fn model_requests(&self) -> &[ModelRequest] {
        &self.model_requests
    }

    /// Shader paints seen by the last `render`, with the pixel size each needs. The host
    /// renders each shader to RGBA and hands it back through `set_shader_texture`.
    pub fn shader_requests(&self) -> &[ShaderRequest] {
        &self.requests
    }

    /// Supply the pixels (straight-alpha RGBA8) for a ShaderPaint. Used from the next render.
    pub fn set_shader_texture(&mut self, paint: u32, w: u32, h: u32, rgba: &[u8]) -> bool {
        if w == 0 || h == 0 || rgba.len() != (w as usize) * (h as usize) * 4 {
            return false;
        }
        let mut px = rgba.to_vec();
        crate::raster::premultiply(&mut px);
        self.textures.insert(paint, Arc::new(Image { w, h, px }));
        self.dirty = true;
        true
    }

    /// Say the host draws a ShaderPaint itself, on the GPU, `w` by `h` (as its request asked),
    /// in place of handing its pixels back: a recorded frame (`raster::Stream`) has it as an
    /// image of no pixels, of that paint; `render` paints its own color. Used from the next frame.
    pub fn set_shader_drawn(&mut self, paint: u32, w: u32, h: u32) -> bool {
        if w == 0 || h == 0 {
            return false;
        }
        self.textures.insert(paint, Arc::new(Image { w, h, px: Vec::new() }));
        self.dirty = true;
        true
    }
}

/// Whether node `inner` is `outer` or inside it.
pub(crate) fn within_node(ab: &Artboard, inner: u32, outer: u32) -> bool {
    let mut n = inner;
    while n != outer {
        n = ab.nodes[n as usize].parent;
        if n == NONE {
            return false;
        }
    }
    true
}

/// What a number or a color that is not set is (as `get` reads it), for what it is set from.
fn unset(key: u16) -> Option<PVal> {
    match schema::prop(key)?.kind {
        Kind::Float => Some(PVal::F(schema::default(key))),
        Kind::Color => Some(PVal::C(schema::DEFAULT_COLOR)),
        _ => None,
    }
}

/// The runtime value of a property as the file stores it; None for what the runtime does not read.
fn pval(key: u16, raw: &Value) -> Option<PVal> {
    Some(match (schema::prop(key)?.kind, raw) {
        (Kind::Float, Value::Float(v)) if v.is_finite() => PVal::F(*v),
        (Kind::Color, Value::Color(c)) => PVal::C(*c),
        (Kind::Str, Value::Bytes(b)) => match std::str::from_utf8(b).ok()? {
            s if key == p::D => PVal::P(Arc::new(parse_svg_path(s).unwrap_or_default())),
            s => PVal::S(s.into()),
        },
        (Kind::Uint | Kind::Bool | Kind::Ref | Kind::PropKey | Kind::Enum(_), Value::Uint(v)) => PVal::U(*v as u32),
        _ => return None,
    })
}

/// `v` with `decimals` digits after the point, rounded. Written by hand: the standard
/// float formatter is several kilobytes of wasm.
// ponytail: the scaled value is kept within i64, so a number beyond about 9e18 / 10^decimals
// prints as that limit. An f32 has 7 significant digits; nobody formats one that large.
fn fixed(v: f32, decimals: u32) -> String {
    let n = (v as f64 * 10i64.pow(decimals) as f64).round().clamp(-9e18, 9e18) as i64;
    let (mut rest, mut out) = (n.unsigned_abs(), Vec::new());
    // The digits from the last one back, with the point after `decimals` of them.
    while rest > 0 || out.len() <= decimals as usize {
        out.extend((decimals > 0 && out.len() == decimals as usize).then_some(b'.'));
        out.push(b'0' + (rest % 10) as u8);
        rest /= 10;
    }
    out.extend((n < 0).then_some(b'-'));
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

/// The text of a Bind's value as the Bind finishes it: a number's (`number`) without
/// the zeros that end its decimals, and with its thousands set off; a string's without
/// what is blank at its ends; and either filled to the least length.
fn finished(text: &[u8], b: &crate::file::BindDef, number: bool) -> Vec<u8> {
    let mut text = if b.trim { text.trim_ascii() } else { text }.to_vec();
    // (A number has a point where it has decimals, and may begin with its sign.)
    if number && b.trim_zeros && b.decimals > 0 {
        while text.last() == Some(&b'0') {
            text.pop();
        }
        text.pop_if(|c| *c == b'.');
    }
    let sign = (number && text.starts_with(b"-")) as usize;
    if number && b.commas {
        // From the end of the whole part back, before every three digits but the first.
        let mut at = text.iter().position(|c| *c == b'.').unwrap_or(text.len());
        while at > sign + 3 {
            at -= 3;
            text.insert(at, b',');
        }
    }
    // Filled to the least length: zeros go in front of a number, after its sign, and
    // spaces anywhere else, unless the Bind says what with. (A character is as many
    // bytes as it is: the ones that go on from another are not counted.)
    let letter = |c: &&u8| **c & 0xc0 != 0x80;
    let zeros = number && !b.pad_end;
    let with = b.pad_with.as_deref().unwrap_or(if zeros { "0" } else { " " }).as_bytes();
    let short = (b.pad as usize).saturating_sub(text.iter().filter(letter).count());
    let mut fill = with.repeat(short.div_ceil(with.iter().filter(letter).count().max(1)));
    // (No more of it than was short: it is cut where its next character would begin.)
    fill.truncate(fill.iter().enumerate().filter(|(_, c)| letter(c)).nth(short).map_or(fill.len(), |(at, _)| at));
    let at = if b.pad_end { text.len() } else { sign * zeros as usize };
    [&text[..at], &fill, &text[at..]].concat()
}

/// `from` mixed toward `to` by `mix`: `to` itself at 1, not a float step off it.
fn lerp(from: f32, to: f32, mix: f32) -> f32 {
    if mix >= 1.0 {
        to
    } else {
        from + (to - from) * mix
    }
}

/// The key a fade's start pose (`pose`) gives a view-model Property, by its slot: no
/// property of a node has it.
const VM_KEY: u16 = u16::MAX;

/// `v` mixed over the current value `cur` of property `prop`: numbers, colors and paths
/// interpolate, the rest switches half-way.
fn mixed(cur: Option<&PVal>, v: PVal, mix: f32, prop: u16) -> PVal {
    match (cur, v) {
        (cur, PVal::F(b)) => {
            let a = if let Some(PVal::F(a)) = cur { *a } else { schema::default(prop) };
            PVal::F(a + (b - a) * mix)
        }
        (cur, PVal::C(b)) => PVal::C(lerp_color(if let Some(PVal::C(a)) = cur { *a } else { schema::DEFAULT_COLOR }, b, mix)),
        (Some(PVal::P(a)), PVal::P(b)) => PVal::P(Arc::new(lerp_path(a, &b, mix))),
        (Some(cur), _) if mix < 0.5 => cur.clone(),
        (_, v) => v,
    }
}

/// Weight of one animation of a `direct` state.
fn weight(vm: &[VmVal], &(_, value, slot): &(usize, f32, Option<usize>)) -> f32 {
    slot.map_or(value, |s| vm[s].num).clamp(0.0, 1.0)
}

/// Timeline position for an elapsed frame count, and whether playback has ended.
fn map_frame(a: &Anim, frames: f64, back: bool) -> (f32, bool) {
    let d = a.duration as f64;
    if d <= 0.0 {
        return (0.0, true);
    }
    // (Played `back`wards, by a negative speed, the elapsed frames go below 0: a one-shot
    // counts them from its end. A loop and a pingpong wrap them as they wrap the rest.)
    let (frame, finished) = match a.looping {
        0 if back => ((d + frames.min(0.0)).max(0.0), frames <= -d),
        0 => (frames.min(d), frames >= d),
        // The remainder by hand, as `geom::wrap` has it: `%` on floats is the math
        // library's exact one, with a 128-bit division behind it (2 KB of the wasm).
        1 => (frames - (frames / d).floor() * d, false),
        _ => {
            let m = frames - (frames / (2.0 * d)).floor() * 2.0 * d;
            (if m > d { 2.0 * d - m } else { m }, false)
        }
    };
    (frame as f32, finished)
}

/// Push the Events of the cues that playback from `from` to `to` (elapsed frames, before
/// looping is applied) passed: a cue on frame f is passed when `from <= f < to`, on every
/// lap of a loop, and in both directions of a pingpong.
// ponytail: a cue fires at most once per call, however many laps one long step covers,
// and not at all when time runs backwards (negative speed).
fn cues(a: &Anim, from: f64, to: f64, out: &mut Vec<u32>, fired: &mut Vec<u32>) {
    let d = a.duration as f64;
    for &(frame, event, slot) in &a.cues {
        let frame = frame as f64;
        let passed = |at: f64, lap: f64| {
            // The first time at or after `from` that the playhead is on `at`.
            let next = if lap > 0.0 && from > at { at + ((from - at) / lap).ceil() * lap } else { at };
            from <= next && next < to
        };
        // (A one-shot's last frame is passed by the step that lands on it, as it finishes.)
        let hit = match a.looping {
            0 if frame == d => from < d && to >= d,
            0 => passed(frame, 0.0),
            1 => passed(frame, d),
            _ => passed(frame, 2.0 * d) || passed(2.0 * d - frame, 2.0 * d),
        };
        if hit && (0.0..=d).contains(&frame) {
            if event != NONE {
                out.push(event);
            }
            if slot != NONE {
                fired.push(slot);
            }
        }
    }
}

fn lerp_color(a: u32, b: u32, t: f32) -> u32 {
    let ch = |shift: u32| {
        let (x, y) = (((a >> shift) & 0xff) as f32, ((b >> shift) & 0xff) as f32);
        ((x + (y - x) * t + 0.5) as u32).min(255) << shift
    };
    ch(24) | ch(16) | ch(8) | ch(0)
}

/// What an elastic Key eases by (`elastic_ease`), from its `amplitude` and `period` and
/// the way it swings: how far, how fast it turns (an angle per unit of the curve, which
/// both ways runs twice in the segment) and the shift that makes it start at 0 (a
/// quarter swing, under an amplitude of 1), as Rive's. (A period of 0 is 0.5, as Rive's.)
pub fn elastic_key(amplitude: f32, period: f32, way: u32) -> [f32; 4] {
    let turn = std::f32::consts::TAU * if way == 2 { 0.5 } else { 1.0 } / if period == 0.0 { 0.5 } else { period };
    [amplitude, turn, (1.0 / amplitude.max(1.0)).asin() / turn, 0.0]
}

/// Where an `absolute` Layout stands one way in its parent (`place`: from the start, against
/// the end, or where the parent's flow puts it: `by` that far into the room to spare): its box from
/// `lo` to `hi`, the parent `edge` long with `pad` before its content and `pads` in all, and
/// its own margins `lead` before it and `sum` in all.
#[inline(never)]
fn stands((place, by): (u32, f32), [lo, hi, edge, pad, pads, lead, sum]: [f32; 7]) -> f32 {
    match place {
        1 => edge - hi - (sum - lead),
        2 => pad + (edge - pads - (hi - lo) - sum) * by + lead - lo,
        _ => lead,
    }
}

/// Elastic easing, as Rive's `ElasticEase`: the value swings past the next key's and back,
/// each swing smaller (by 2^-10t), and has all but come to it at the end. `reach` is how
/// far a swing goes, `turn` how fast it turns and `shift` what makes it start at 0
/// (`elastic_key`); `way` is where it swings: on arriving (0, Rive's out), on leaving (1,
/// Rive's in), or both (2).
pub fn elastic_ease([reach, turn, shift, _]: [f32; 4], way: u32, t: f32) -> f32 {
    // Arriving is the curve itself; leaving is it turned around; both is half of each.
    let (t, from, by) = match way {
        0 => (t, 0.0, 1.0),
        1 => (1.0 - t, 1.0, -1.0),
        _ if t < 0.5 => (1.0 - 2.0 * t, 0.5, -0.5),
        _ => (2.0 * t - 1.0, 0.5, 0.5),
    };
    // (A reach under 1 starts at all of it and comes down to it over a quarter swing.)
    let q = t / shift.abs();
    let reach = if reach < 1.0 && q < 1.0 { 1.0 + (reach - 1.0) * q } else { reach };
    from + by * (1.0 + reach * geom::exp2(-10.0 * t) * geom::sin_cos((t - shift) * turn).0)
}

/// Cubic-bezier easing (CSS's): y where the curve's x is `x`, found as Rive's
/// `CubicInterpolatorSolver` finds it (rive-runtime 016761e), in its order of operations:
/// a guess from 11 samples of the curve, then 4 Newton steps, or halving where it is
/// nearly flat.
pub fn cubic_ease([x1, y1, x2, y2]: [f32; 4], x: f32) -> f32 {
    // The curve's coefficients on an axis, as Rive works them out, x(t) or y(t), and x's slope.
    let k = |a1: f32, a2: f32| [1.0 - 3.0 * a2 + 3.0 * a1, 3.0 * a2 - 6.0 * a1, 3.0 * a1];
    let at = |t: f32, [a, b, c]: [f32; 3]| ((a * t + b) * t + c) * t;
    let xs = k(x1.clamp(0.0, 1.0), x2.clamp(0.0, 1.0));
    let slope = |t: f32| 3.0 * xs[0] * t * t + 2.0 * xs[1] * t + xs[2];
    const STEP: f32 = 0.1;
    let (mut start, mut i) = (0.0f32, 1);
    while i != 10 && at(i as f32 * STEP, xs) <= x {
        start += STEP;
        i += 1;
    }
    let (v0, v1) = (at((i - 1) as f32 * STEP, xs), at(i as f32 * STEP, xs));
    // (Where the samples are the same, Rive divides by nothing: its start.)
    let mut t = start + if v1 > v0 { (x - v0) / (v1 - v0) * STEP } else { 0.0 };
    let first = slope(t);
    if first >= 0.001 {
        for _ in 0..4 {
            let s = slope(t);
            if s == 0.0 {
                break;
            }
            t -= (at(t, xs) - x) / s;
        }
    } else if first != 0.0 {
        let mut end = start + STEP;
        for _ in 0..10 {
            t = start + (end - start) / 2.0;
            let off = at(t, xs) - x;
            if off > 0.0 {
                end = t;
            } else {
                start = t;
            }
            if off.abs() <= 1e-7 {
                break;
            }
        }
    }
    at(t, k(y1, y2))
}

/// Value of a track at `frame`: a key eased by a script, by `scripted` (its use's place, and
/// how far it is from its key to the next).
fn sample(tr: &Track, frame: f32, mut scripted: impl FnMut(usize, f32) -> f32) -> Option<PVal> {
    let (first, last) = (tr.keys.first()?, tr.keys.last()?);
    // A frame that is not a number (a handle that overflowed, say) has the first key too.
    if frame <= first.frame || frame.is_nan() {
        return Some(first.val.clone());
    }
    if frame >= last.frame {
        return Some(last.val.clone());
    }
    let hi = tr.keys.partition_point(|k| k.frame <= frame);
    let (k0, k1) = (&tr.keys[hi - 1], &tr.keys[hi]);
    // At a key's own time, its own value, as Rive's (an elastic ease has not quite left it).
    if frame == k0.frame {
        return Some(k0.val.clone());
    }
    let t = (frame - k0.frame) / (k1.frame - k0.frame);
    let t = match k0.interp {
        1 => return Some(k0.val.clone()),
        2 => cubic_ease(k0.ease, t),
        0 => t,
        6 => scripted(k0.ease[0] as usize, t),
        way => elastic_ease(k0.ease, way - 3, t),
    };
    Some(match (&k0.val, &k1.val) {
        (PVal::F(a), PVal::F(b)) => PVal::F(a + (b - a) * t),
        (PVal::C(a), PVal::C(b)) => PVal::C(lerp_color(*a, *b, t.clamp(0.0, 1.0))),
        (PVal::P(a), PVal::P(b)) => PVal::P(Arc::new(lerp_path(a, b, t))),
        (a, _) => a.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_endpoints_and_shape() {
        let ease = [0.42, 0.0, 0.58, 1.0];
        assert!(cubic_ease(ease, 0.0).abs() < 1e-3);
        assert!((cubic_ease(ease, 1.0) - 1.0).abs() < 1e-3);
        assert!((cubic_ease(ease, 0.5) - 0.5).abs() < 1e-3);
        // Linear.
        assert!((cubic_ease([0.0, 0.0, 1.0, 1.0], 0.3) - 0.3).abs() < 1e-3);
        // Rive's values, to the bit (its solver, ported to float32 in Python): where the
        // curve is flat in the middle, and two others (ease-in-out starts slow).
        assert_eq!(cubic_ease([1.0, -0.5, 0.0, 1.5], 0.5), 0.5);
        assert_eq!(cubic_ease([0.42, 0.0, 0.58, 1.0], 0.25), 0.129_161_94);
        assert_eq!(cubic_ease([0.25, 0.1, 0.25, 1.0], 0.3), 0.513_315_26);
        // (Where it is nearly flat at the guess, by halving.)
        assert_eq!(cubic_ease([0.9995, 1.5, 0.0, -0.5], 0.5), 0.474_007_67);
        assert_eq!(cubic_ease([0.9999, 1.5, 0.0, -0.5], 0.49995), 0.510_673_1); // (halving stopped early)
    }

    #[test]
    fn elastic_easing_is_rives() {
        // Rive's `ElasticEase` (rive-runtime src/animation/elastic_ease.cpp, MIT), in f64:
        // in (0), out (1) and in-out (2), its amplitude and period.
        let rive = |easing: u32, a: f64, p: f64, factor: f64| {
            let pi2 = std::f64::consts::TAU;
            let s = if a < 1.0 { p / 4.0 } else { p / pi2 * (1.0 / a).asin() };
            let amp = |time: f64| if a < 1.0 && time.abs() < s.abs() { a * time.abs() / s.abs() + 1.0 - time.abs() / s.abs() } else { a };
            let out = |time: f64| amp(time) * 2f64.powf(-10.0 * time) * ((time - s) * pi2 / p).sin() + 1.0;
            let inn = |time: f64| -(amp(time) * 2f64.powf(10.0 * time) * ((-time - s) * pi2 / p).sin());
            match easing {
                0 => inn(factor - 1.0),
                1 => out(factor),
                _ => {
                    let time = factor * 2.0 - 1.0;
                    if time < 0.0 {
                        0.5 * inn(time)
                    } else {
                        0.5 * (out(time) - 1.0) + 1.0
                    }
                }
            }
        };
        // Zuri's Key from an amplitude and a period (Zuri's in-out period is over half the
        // way, Rive's over all of it): arriving is Rive's out.
        for (way, easing) in [(0, 1), (1, 0), (2, 2)] {
            for (amplitude, period) in [(1.0f32, 0.5f32), (2.5, 0.3), (0.4, 0.5), (0.0, 1.0), (1e3, 0.05)] {
                let zuri_period = if way == 2 { period / 2.0 } else { period };
                for i in 0..=100 {
                    let t = i as f32 / 100.0;
                    let (ours, theirs) =
                        (elastic_ease(elastic_key(amplitude, zuri_period, way), way, t), rive(easing, amplitude as f64, period as f64, t as f64));
                    assert!((ours as f64 - theirs).abs() < 2e-5 * amplitude.max(1.0) as f64, "way {way}, {amplitude} {period} at {t}: {ours} {theirs}");
                }
            }
        }
    }

    #[test]
    fn color_lerp_is_per_channel() {
        assert_eq!(lerp_color(0xff000000, 0xffffffff, 0.5), 0xff808080);
        assert_eq!(lerp_color(0x00102030, 0xff102030, 1.0), 0xff102030);
    }
}
