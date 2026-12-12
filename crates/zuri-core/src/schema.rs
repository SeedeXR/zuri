//! The schema: every object type and property Zuri knows, in one place.
//!
//! Everything else is driven by these two tables: the JSON twin, validation, `zuri schema`,
//! the editor inspector and the docs. To add a property: add one `props!` line, list it under
//! the types that carry it, and read it where it is used. Keys are permanent once shipped;
//! never reuse or renumber one (old files and old runtimes depend on them).

use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Uint,
    Bool,
    Float,
    Color,
    Str,
    Bytes,
    /// File index of another object (a name in JSON).
    Ref,
    /// A property key (a property name in JSON).
    PropKey,
    Enum(&'static [&'static str]),
}

pub struct PropDef {
    pub key: u16,
    /// Only the authoring build (feature `json`) reads names: the player has none.
    #[cfg(feature = "json")]
    pub name: &'static str,
    pub kind: Kind,
    /// Value used when the property is absent (numeric kinds only).
    pub default: f32,
    pub doc: &'static str,
}

pub struct TypeDef {
    pub key: u16,
    pub name: &'static str,
    /// Property groups this type carries.
    pub props: &'static [&'static [u16]],
    /// Types this one may be a child of. Empty = file root.
    pub parents: &'static [u16],
    pub doc: &'static str,
}

impl TypeDef {
    pub fn has(&self, key: u16) -> bool {
        self.props.iter().any(|g| g.contains(&key))
    }
}

pub const DEFAULT_COLOR: u32 = 0xff00_0000;

macro_rules! props {
    ($($id:ident = $key:literal, $name:literal, $kind:expr, $def:expr, $doc:literal;)*) => {
        /// Property keys.
        pub mod p { $(pub const $id: u16 = $key;)* }
        pub static PROPS: &[PropDef] = &[
            // Only the authoring build (feature `json`) reads the names and the docs: keep them out of the player.
            $(PropDef { key: $key, #[cfg(feature = "json")] name: $name, kind: $kind, default: $def, doc: if cfg!(feature = "json") { $doc } else { "" } }),*
        ];
    };
}

macro_rules! types {
    ($($id:ident = $key:literal, $name:literal, [$($g:expr),*], [$($par:expr),*], $doc:literal;)*) => {
        /// Type keys.
        pub mod t { $(pub const $id: u16 = $key;)* }
        pub static TYPES: &[TypeDef] = &[
            $(TypeDef { key: $key, name: $name, props: &[$($g),*], parents: &[$($par),*], doc: if cfg!(feature = "json") { $doc } else { "" } }),*
        ];
    };
}

use Kind::*;

/// The values an enum property takes. Only the authoring build reads their names; the
/// player has the number.
const fn names(values: &'static [&'static str]) -> &'static [&'static str] {
    if cfg!(feature = "json") {
        values
    } else {
        &[]
    }
}

props! {
    PARENT = 1, "parent", Uint, 0.0, "File index of the parent object. Written by the compiler; not used in JSON.";
    NAME = 2, "name", Str, 0.0, "Name. Other objects refer to this one by it, so referenced names must be unique within an artboard.";
    X = 3, "x", Float, 0.0, "Horizontal position in the parent's space, in artboard units. Modifier: how far it moves a unit across.";
    Y = 4, "y", Float, 0.0, "Vertical position in the parent's space (y grows downward). Modifier: how far it moves a unit down.";
    ROTATION = 5, "rotation", Float, 0.0, "Rotation in degrees, clockwise. Modifier: how far it turns a unit.";
    SCALE_X = 6, "scaleX", Float, 1.0, "Horizontal scale. Modifier: how wide it makes a unit (1: as it is).";
    SCALE_Y = 7, "scaleY", Float, 1.0, "Vertical scale. Modifier: how tall it makes a unit.";
    OPACITY = 8, "opacity", Float, 1.0, "Opacity 0..1. Multiplies down to descendants. Modifier: how opaque it leaves a unit (1: as it is).";
    WIDTH = 9, "width", Float, 0.0, "Width in artboard units. Geometry is centered on its position; an Artboard and a Layout start at 0,0. A Layout with width (or height) 0 is as large as what it holds.";
    HEIGHT = 10, "height", Float, 0.0, "Height in artboard units.";
    RADIUS = 11, "radius", Float, 0.0, "Corner radius (Rectangle, Layout) or gradient radius (RadialGradient).";
    POINTS = 12, "points", Uint, 5.0, "Number of corners (Polygon) or tips (Star).";
    INNER_RADIUS = 13, "innerRadius", Float, 0.5, "Star inner radius as a fraction of the outer radius, 0..1.";
    D = 14, "d", Str, 0.0, "SVG path data. Keyframe it to morph between paths with the same command structure.";
    COLOR = 15, "color", Color, 0.0, "Color as #rrggbb or #rrggbbaa.";
    FILL_RULE = 16, "fillRule", Enum(names(&["nonzero", "evenodd", "clockwise"])), 0.0, "Which regions of a self-overlapping path are inside: where the outline winds round them at all (`nonzero`), an odd number of times (`evenodd`), or clockwise more than the other way (`clockwise`, as Rive's: an outline wound the other way is a hole, or nothing; the way round is the path's own, so a mirror does not change it).";
    FEATHER = 17, "feather", Float, 0.0, "Soft-edge blur radius in artboard units. Use it for glows and shadows.";
    THICKNESS = 18, "thickness", Float, 1.0, "Stroke width in artboard units.";
    CAP = 19, "cap", Enum(names(&["butt", "round", "square"])), 0.0, "Shape of open stroke ends.";
    JOIN = 20, "join", Enum(names(&["miter", "round", "bevel"])), 0.0, "Shape of stroke corners.";
    TRIM_START = 21, "trimStart", Float, 0.0, "Where the visible stroke (or fill) starts along the path, 0..1.";
    TRIM_END = 22, "trimEnd", Float, 1.0, "Where the visible stroke (or fill) ends along the path, 0..1.";
    TRIM_OFFSET = 23, "trimOffset", Float, 0.0, "Shifts the trimmed range along the path; wraps around.";
    X0 = 24, "x0", Float, 0.0, "Gradient start x (linear) or center x (radial), in the shape's space.";
    Y0 = 25, "y0", Float, 0.0, "Gradient start y (linear) or center y (radial).";
    X1 = 26, "x1", Float, 0.0, "Linear gradient end x.";
    Y1 = 27, "y1", Float, 0.0, "Linear gradient end y.";
    POSITION = 28, "position", Float, 0.0, "Gradient stop position, 0..1. `followPath` Constraint: where along the target's outline, 0..1 (it wraps, so it can be animated past 1). Text with `follow`: where along the outline the text sits.";
    BLEND_MODE = 29, "blendMode", Enum(names(&["normal", "multiply", "screen", "overlay", "darken", "lighten", "colorDodge", "colorBurn", "hardLight", "softLight", "difference", "exclusion", "hue", "saturation", "color", "luminosity"])), 0.0, "How the shape's paints combine with what is beneath.";
    CLIP = 30, "clip", Bool, 1.0, "Artboard: clip content to its bounds. Clip: whether it clips (off, what it is in is drawn whole, and has the pointer everywhere it is drawn); keyed, a clip that comes and goes.";
    SOURCE = 31, "source", Ref, 0.0, "Clip: the Shape (or Text, Image, Model) whose outline clips, or a group whose Shapes do. Bind: the view-model Property to read. ScriptInput: the view-model Property whose value it is.";
    ASSET = 32, "asset", Ref, 0.0, "The ImageAsset, FontAsset, MeshAsset or ShaderAsset this object uses, or the AudioAsset an Event plays.";
    TEXT = 33, "text", Str, 0.0, "The text to display. Newlines start new lines.";
    SIZE = 34, "size", Float, 16.0, "Font size in artboard units.";
    ALIGN = 35, "align", Enum(names(&["left", "center", "right", "justify"])), 0.0, "Horizontal text alignment. `justify`: each line of a paragraph but its last (and one an ellipsis ends) as wide as the box, the room shared among its spaces before its last letter (whose letter spacing is left at the end, as Rive's).";
    LINE_HEIGHT = 36, "lineHeight", Float, 1.2, "Line height as a multiple of the font size.";
    FPS = 37, "fps", Float, 60.0, "Frames per second the animation's key frames are expressed in.";
    DURATION = 38, "duration", Float, 60.0, "Animation length in frames.";
    LOOP = 39, "loop", Enum(names(&["oneshot", "loop", "pingpong"])), 0.0, "What happens when the animation reaches its end. Event with a sound: other than `oneshot`, the host plays it over and over, until an Event that `stops` it.";
    SPEED = 40, "speed", Float, 1.0, "Playback speed multiplier (an Animation's, or a State's on its animation). Below 0 it plays backwards: a one-shot from its end to its start, where it ends; a State's exit time counts what has been played either way. NestedArtboard: how fast time goes in it, for what it plays and all else in it; 0 holds it where it is (an animation at the frame it is at, its first until it has played), and below 0 is 0. Key it to start, stop or speed up what a nested artboard plays. Play: how fast its animation goes, times its NestedArtboard's; 0 holds it, below 0 it goes back from where it is.";
    TARGET = 41, "target", Ref, 0.0, "Track: the object to animate, or a view-model Property (its `value`). Listener: the shape or node that receives the pointer (omit for the whole artboard); an `event` Listener's, the NestedArtboard whose Event it hears. Constraint: the object to follow. Skin: the Bone that holds the path. DrawTarget: what the moved things are drawn over or under.";
    PROPERTY = 42, "property", PropKey, 0.0, "Name of the property to animate or bind.";
    FRAME = 43, "frame", Float, 0.0, "Frame this Key or Cue sits on.";
    VALUE = 44, "value", Float, 0.0, "Number value. In JSON, `value` may also be a #color or a string; the compiler files it under colorValue or textValue.";
    COLOR_VALUE = 45, "colorValue", Color, 0.0, "Color value of a Key, a Property, a Start, a ScriptInput or a Condition.";
    TEXT_VALUE = 46, "textValue", Str, 0.0, "String value of a Key, a Property, a Start, a ScriptInput or a Condition (also path data for `d` tracks).";
    INTERP = 47, "interp", Enum(names(&["linear", "hold", "cubic", "elastic", "elasticIn", "elasticInOut"])), 0.0, "How the value moves from this key to the next: at a constant rate, not at all until the next key (`hold`), along a `cubic` curve, or swinging past the next key's value like a spring, on arriving (`elastic`), on leaving (`elasticIn`) or both (`elasticInOut`). On a Transition: how the cross-fade progresses (`linear`, `hold`, which switches at the end, or `cubic`). On a Modifier: how its change comes and goes over the falloff (`linear` or `cubic`).";
    EASE_X1 = 48, "easeX1", Float, 0.42, "Cubic easing control point 1 x (as in CSS cubic-bezier).";
    EASE_Y1 = 49, "easeY1", Float, 0.0, "Cubic easing control point 1 y.";
    EASE_X2 = 50, "easeX2", Float, 0.58, "Cubic easing control point 2 x.";
    EASE_Y2 = 51, "easeY2", Float, 1.0, "Cubic easing control point 2 y.";
    KIND = 52, "kind", Enum(names(&["animation", "entry", "any", "exit", "blend", "direct"])), 0.0, "What a state does. `blend` mixes its BlendAnimation children along `input`; `direct` lays each of them over the design values, at its own weight.";
    ANIMATION_REF = 53, "animation", Ref, 0.0, "The Animation a State or BlendAnimation plays.";
    TO = 54, "to", Ref, 0.0, "The State a Transition leads to.";
    BLEND = 55, "blend", Float, 0.0, "Seconds over which a Transition cross-fades from the old state to the new one.";
    EXIT_TIME = 56, "exitTime", Float, 0.0, "Fraction of the source animation (0..1) that must have played before the Transition may fire. 0 disables the wait.";
    INPUT = 57, "input", Ref, 0.0, "The view-model Property a Condition tests, a Listener or Action changes, or a blend State is driven by, or a Cue fires. On a BlendAnimation of a `direct` State: the number (0..1) that is its weight.";
    OP = 58, "op", Enum(names(&["eq", "ne", "lt", "le", "gt", "ge"])), 0.0, "Comparison a Condition applies between its input and `value`. Ignored for triggers.";
    EVENT = 59, "event", Enum(names(&["enter", "exit", "down", "up", "click", "move", "change", "keyDown", "keyUp", "drag", "focus", "blur", "event", "gamepad"])), 0.0, "What a Listener reacts to: a pointer event on its `target`; `drag`: each move of the pointer after it was pressed on the `target`, wherever it has gone since, until it is let go; `change`: the Property named by `with` got a new value (or, for a trigger, fired); `keyDown` / `keyUp`: the host reported a key (see `key`), with a `target` (which has a Focus) only while the focus is on it or inside it; `focus` / `blur`: the focus came onto its `target` (or inside it) or left it; `event`: the Event named by `hears` was reported in this step by its `target` (a NestedArtboard) or this artboard; `gamepad`: the host reported a gamepad's button, axis or connection that one of its GamepadInputs matches (any, with none), while the focus is on its `target` (which has a Focus) or inside it.";
    ACTION = 60, "action", Enum(names(&["set", "toggle", "fire", "add"])), 0.0, "What a Listener or Action does to its input: set it to `value`, toggle a bool, fire a trigger, or add `value`.";
    EMIT = 61, "emit", Ref, 0.0, "An Event to report to the host when this Transition or Listener fires (its own, then each of its Emits', in order), or this Cue is passed.";
    VALUE_TYPE = 62, "valueType", Enum(names(&["number", "bool", "trigger", "color", "string", "enum"])), 0.0, "Type of a view-model Property. An `enum` holds one of its Option children: `value` is the Option's position, counting from 0.";
    MUL = 63, "mul", Float, 1.0, "Bind: multiply the source number by this before writing it; of a color, its alpha, where the Bind writes only to the object (a stop of a faded gradient).";
    ADD = 64, "add", Float, 0.0, "Bind: add this after multiplying.";
    BYTES = 65, "bytes", Bytes, 0.0, "Asset payload. In JSON: base64, or \"@relative/path\" to embed a file at build time.";
    WGSL = 66, "wgsl", Str, 0.0, "Shader source in WGSL. `zuri build` validates it and fills in `glsl` and `hlsl`.";
    GLSL = 67, "glsl", Str, 0.0, "GLSL ES 3.00 translation of `wgsl`, generated at build time.";
    HLSL = 68, "hlsl", Str, 0.0, "HLSL translation of `wgsl`, generated at build time.";
    ROTATION_X = 69, "rotationX", Float, 0.0, "3D model pitch in degrees.";
    ROTATION_Y = 70, "rotationY", Float, 0.0, "3D model yaw in degrees.";
    ROTATION_Z = 71, "rotationZ", Float, 0.0, "3D model roll in degrees.";
    FOV = 72, "fov", Float, 35.0, "3D camera vertical field of view in degrees.";
    ARTBOARD_REF = 73, "artboard", Ref, 0.0, "The Artboard a NestedArtboard instantiates.";
    P0 = 74, "p0", Float, 0.0, "Shader parameter 0 (animatable, bindable).";
    P1 = 75, "p1", Float, 0.0, "Shader parameter 1.";
    P2 = 76, "p2", Float, 0.0, "Shader parameter 2.";
    P3 = 77, "p3", Float, 0.0, "Shader parameter 3.";
    WEIGHT = 78, "weight", Float, 400.0, "Font weight (100..900) for variable fonts; ignored by static fonts. Animatable.";
    DASH = 79, "dash", Float, 0.0, "Length of each dash along a stroke. 0 draws a solid line.";
    GAP = 80, "gap", Float, 0.0, "Stroke: length of the gap between dashes (0 uses the dash length). Layout: the space between one child and the next. NestedArtboard with a `count`: the space between one copy and the next.";
    DASH_OFFSET = 81, "dashOffset", Float, 0.0, "Shifts the dash pattern along the path (see `dashRound` for where it starts). Animate it for marching ants.";
    PLAY = 82, "play", Str, 0.0, "Name of the StateMachine or Animation of the nested artboard to play. Omit to play its first state machine, or failing that its first animation; `\"\"` plays nothing (it stands as its artboard has it). Play: the Animation of its NestedArtboard's artboard that it plays.";
    INTO = 83, "into", Str, 0.0, "Bind inside a NestedArtboard: name of the nested artboard's view-model Property (of the same type) to write the source into, every frame (or to take back from it: `direction`). Triggers fire through. Start: the Property it starts.";
    ORDER = 84, "order", Float, 0.0, "Draw order among siblings: higher is drawn later (on top); equal values keep document order. Animatable.";
    PAUSE = 86, "pause", Bool, 0.0, "Freeze the state being left for the length of the cross-fade. By default it keeps playing underneath.";
    CHANCE = 87, "chance", Float, 0.0, "Random choice: when the first Transition that could fire has a `chance`, one of those that could fire and have a `chance` is picked at random, in proportion. 0 = no randomness.";
    WITH = 88, "with", Ref, 0.0, "Condition: compare `input` against this view-model Property instead of against `value`. Listener with event `change`: the Property to watch.";
    FEATHER_INNER = 89, "featherInner", Bool, 0.0, "Feather inward from the edge instead of outward: the paint hugs the inside of the outline and fades toward the middle, like an inner shadow or a vignette.";
    FEATHER_X = 90, "featherX", Float, 0.0, "Shifts the feathered paint horizontally, in the shape's units (the artboard's, with `featherWorld`): a drop shadow's offset, or which edge an inner shadow leans on.";
    FEATHER_Y = 91, "featherY", Float, 0.0, "Shifts the feathered paint vertically (in the artboard's units, with `featherWorld`).";
    TRIM_MODE = 92, "trimMode", Enum(names(&["sequential", "synced"])), 0.0, "With several paths in a shape: `sequential` trims them as one long path, one after another; `synced` trims each by the same fraction.";
    CONSTRAIN = 93, "constrain", Enum(names(&["translation", "rotation", "scale", "transform", "distance", "followPath", "ik"])), 0.0, "What a Constraint takes from its target: its position, rotation, scale or all three; a `distance` to keep from it; a place along its outline (`followPath`); or, on a Bone, `ik`: turn this bone and its parents so that its far end reaches the target.";
    STRENGTH = 94, "strength", Float, 1.0, "How much of the constraint applies, 0..1. Animate it to blend a constraint in and out. Modifier: how much of its change applies.";
    DISTANCE = 95, "distance", Float, 0.0, "The distance a `distance` Constraint keeps from its target, in artboard units.";
    LIMIT = 96, "limit", Enum(names(&["closer", "further", "exact"])), 0.0, "`distance` Constraint: stay no further than `distance` (`closer`), no nearer (`further`), or exactly at it.";
    ORIENT = 97, "orient", Bool, 1.0, "`followPath` Constraint: turn to face along the path.";
    DIRECTION = 98, "direction", Enum(names(&["toTarget", "toSource", "twoWay"])), 0.0, "Which way a Bind copies: the view-model Property into the object's property (`toTarget`), the object's property into the Property (`toSource`, to read or test an animated value), or whichever of the two changed (`twoWay`; the Property wins a tie). A number written either one way is shaped by `mul`, `add`, `min`, `max` and `round` (`format` is for `toTarget` alone); `twoWay` hands the value on as it is. A Bind `into` a nested artboard: down into its Property (`toTarget`), back up from it (`toSource`), or both (`twoWay`): what the nested artboard writes there itself (a Listener's or Transition's action, a Cue, a key, a Bind back) comes up before the next frame's state machine here looks, a trigger fired there firing here, as a Rive nested artboard shares its host's view model.";
    FORMAT = 99, "format", Str, 0.0, "Bind of a Property onto a string property: the text to write, with `{}` standing for the value. A number is written with `decimals` digits after the point.";
    DECIMALS = 100, "decimals", Uint, 0.0, "Bind of a number onto a string property: digits after the decimal point.";
    GLYPHS = 101, "glyphs", Str, 0.0, "Subset the font when `zuri build` or the editor's export writes the file: keep the glyphs for the characters the document's texts in this font can show, plus the characters listed here (\"\" keeps only the document's). Without `glyphs` the whole font is embedded. Text set at run time can only show characters that were kept.";
    KEY_NAME = 102, "key", Str, 0.0, "Listener with event `keyDown` or `keyUp`: the key to react to, named as the web's KeyboardEvent.key names it (\"Enter\", \"ArrowLeft\", \" \", \"a\"). Omit to react to any key.";
    SLICE_LEFT = 103, "sliceLeft", Float, 0.0, "Nine-slice: how many pixels of the picture (of its ImageAsset's `width` x `height`) at the left keep their size when the Image is drawn wider or narrower than the picture. With any slice set, corners keep their size, edges stretch along their length and the middle stretches both ways (a panel or button background).";
    SLICE_TOP = 104, "sliceTop", Float, 0.0, "Nine-slice: image pixels at the top that keep their size.";
    SLICE_RIGHT = 105, "sliceRight", Float, 0.0, "Nine-slice: image pixels at the right that keep their size.";
    SLICE_BOTTOM = 106, "sliceBottom", Float, 0.0, "Nine-slice: image pixels at the bottom that keep their size.";
    LENGTH = 107, "length", Float, 0.0, "Length of a Bone, along its x axis. A Bone inside a Bone starts at its parent's far end.";
    BONES = 108, "bones", Uint, 2.0, "`ik` Constraint: how many bones turn to reach the target, counting the bone the Constraint is on and then its parents.";
    WEIGHTS = 109, "weights", Str, 0.0, "Skin: how firmly the bone holds each point of the Path, from 0 to 1, as numbers separated by spaces: one per point, in the order of the path data. A line (`M`, `L`, `H`, `V`) has one point; every curve has three, its two handles and then its end (`C`; `S`, `Q` and `T` each become one such curve, an arc `A` one per quarter turn). A point goes with its bones in proportion to their weights. Without `weights` the bone holds every point alike. `auto`, in the source: the numbers are worked out when the file is built, each point held by the Path's Skins, which are then all `auto`, the more the nearer their bones are to it (as the document's own values place them, before Constraints).";
    AXIS = 110, "axis", Enum(names(&["both", "x", "y"])), 0.0, "`translation` and `scale` Constraints: the axis to take from the target. The other keeps its own value.";
    MIN = 111, "min", Float, -1e9, "`translation`, `rotation` and `scale` Constraints: the least that what is copied may be, after `factor` and `offset`: a position, a rotation in degrees, or a size (a mirrored target stays mirrored), measured on the artboard or, with `minMaxSpace`, within the object's parent. Bind of a number: the least it writes, after `mul` and `add`. The default is far below anything in a scene, which is no limit.";
    MAX = 112, "max", Float, 1e9, "`translation`, `rotation` and `scale` Constraints: the most that what is copied may be, after `factor` and `offset`. Bind of a number: the most it writes. The default is no limit (for a Bind, so is anything a billion or more from 0); if `min` is above `max`, `max` wins.";
    FOLLOW = 113, "follow", Ref, 0.0, "Text: a Shape whose outline the text is set along, its baseline on the line, each letter turned to it. `position` says where along the outline (0..1) the text starts (or is centered, or ends: `align`), and can be animated. A closed outline wraps; letters past the end of an open one are not drawn.";
    FLOW = 114, "flow", Enum(names(&["row", "column"])), 0.0, "Layout: whether its children stand side by side (`row`) or one under the other (`column`). NestedArtboard with a `count`: the same for its copies.";
    PADDING = 115, "padding", Float, 0.0, "Layout: the space between its edge and its children, on every side.";
    JUSTIFY = 116, "justify", Enum(names(&["start", "center", "end", "spaceBetween"])), 0.0, "Layout: where the children go along the flow when there is room to spare: at the start, in the middle, at the end, or spread out with the room between them.";
    ALIGN_ITEMS = 117, "alignItems", Enum(names(&["start", "center", "end", "stretch"])), 0.0, "Layout: where each child goes across the flow: at the start (the top of a row), in the middle, at the end; `stretch` also makes child Layouts as large as the room.";
    GROW = 118, "grow", Float, 0.0, "A Layout inside a Layout: its share of the room left over along the parent's flow (0 keeps its own size). Two children with `grow` 1 and 2 take a third and two thirds of it.";
    VOLUME = 119, "volume", Float, 1.0, "Event with a sound: how loud the host plays it, 0..1.";
    PADDING_LEFT = 120, "paddingLeft", Float, 0.0, "Layout: more padding on its left side, added to `padding` (less, with a negative number).";
    PADDING_TOP = 121, "paddingTop", Float, 0.0, "Layout: more padding on its top side, added to `padding` (less, with a negative number).";
    PADDING_RIGHT = 122, "paddingRight", Float, 0.0, "Layout: more padding on its right side, added to `padding` (less, with a negative number).";
    PADDING_BOTTOM = 123, "paddingBottom", Float, 0.0, "Layout: more padding on its bottom side, added to `padding` (less, with a negative number).";
    WRAP = 124, "wrap", Bool, 0.0, "Layout: a child that does not fit along the flow starts a further line (a row below, or a column to the right), `gap` away; each line is as large across as its largest child. `justify`, `alignItems` and `grow` then work line by line. The room is its size along the flow: its own, one given by `grow` or `stretch`, or for one that fits its content its `maxWidth` (`maxHeight` in a column).";
    X_ANIMATION = 125, "xAnimation", Ref, 0.0, "Joystick: the Animation its `handleX` scrubs through.";
    Y_ANIMATION = 126, "yAnimation", Ref, 0.0, "Joystick: the Animation its `handleY` scrubs through.";
    HANDLE_X = 127, "handleX", Float, 0.0, "Joystick: where its handle is across, from -1 to 1.";
    HANDLE_Y = 128, "handleY", Float, 0.0, "Joystick: where its handle is up and down, from -1 to 1.";
    AMPLITUDE = 129, "amplitude", Float, 1.0, "Elastic Key: how far the value swings past the next key's, as a part of the way (under 1, the first swing still goes all the way, the rest so far).";
    PERIOD = 130, "period", Float, 0.5, "Elastic Key: how long one swing takes, as a part of the way to the next key (0 is 0.5).";
    FACTOR = 131, "factor", Float, 1.0, "`translation`, `rotation` and `scale` Constraints (not `transform`): what is copied is multiplied by this. 0.5 follows at half the rate, -1 goes the other way.";
    OFFSET = 132, "offset", Bool, 0.0, "`translation`, `rotation` and `scale` Constraints (not `transform`): the object's own `x` / `y` or `rotation` is added to what is copied, and its own scale multiplied in, so it sits that far from the target instead of on it. `followPath` Constraint: the object's own `x` / `y` is added to the place on the path.";
    ROUND = 133, "round", Enum(names(&["none", "nearest", "down", "up"])), 0.0, "Bind of a number: make it a whole number after `mul`, `add` and the limits: the `nearest` one (a half goes away from 0), the next `down` or the next `up`.";
    MIN_WIDTH = 134, "minWidth", Float, 0.0, "Layout: the least it is wide, whatever it holds or is given.";
    MAX_WIDTH = 135, "maxWidth", Float, 1e9, "Layout: the most it is wide, whatever it holds or is given (the default is far above anything in a scene, which is no limit). One that wraps and fits its content breaks its lines there. Where it is under `minWidth`, this wins. NestedArtboard with a `count` in a row: a copy that would end past this starts the next line (a grid that fills a width: key it, or bind it to a number the host sets).";
    MIN_HEIGHT = 136, "minHeight", Float, 0.0, "Layout: the least it is tall.";
    MAX_HEIGHT = 137, "maxHeight", Float, 1e9, "Layout: the most it is tall (no limit by default). Keyed down to 0 it folds the Layout away. NestedArtboard with a `count` in a column: a copy that would end past this starts the next column.";
    SCROLL = 138, "scroll", Bool, 0.0, "Layout: its children show inside its box only, and what does not fit along the flow (across it, in one that wraps) is brought in by scrolling: a drag with the pointer, or `scrolled`.";
    SCROLLED = 139, "scrolled", Float, 0.0, "Layout that scrolls: how far its content has gone, in its own units, between 0 and what does not fit. A drag sets it; key it, or bind it (`twoWay` to read where a drag left it).";
    COUNT = 140, "count", Float, 1.0, "NestedArtboard: how many copies of the artboard there are, one after the other along `flow` with `gap` between them: a list. Key it, or bind it to a number Property that the host sets. Each copy has a view model of its own, which the host reaches by the copy's position, from 0: `rows/2/title`. A part of one is none (default 1). An instance holds 4096 nested instances in all: a list stops growing there until there is room, and one that does not fit when the file is instantiated is an error.";
    INDEX = 141, "index", Bool, 0.0, "Bind with `into`, inside a NestedArtboard: write the copy's position in the list, from 0, into that Property (a number), in place of a `source`. With it a file gives the copies of a list different content.";
    INVERT_X = 142, "invertX", Bool, 0.0, "Joystick: `handleX` runs the other way: 1 is `xAnimation`'s first frame and -1 its last.";
    INVERT_Y = 143, "invertY", Bool, 0.0, "Joystick: `handleY` runs the other way: 1 is `yAnimation`'s first frame and -1 its last.";
    ABSOLUTE = 144, "absolute", Bool, 0.0, "Inside a Layout: it takes no room there and is not placed with the rest; it stays where its own `x` and `y` put it, from the Layout's corner, or, a Layout, from where its `placeX` and `placeY` stand it (a badge on a card, a header over a list that scrolls under it). A Layout that scrolls still cuts it to its box.";
    OPAQUE_TARGET = 145, "opaque", Bool, 0.0, "Where the pointer is on it (or, for a group, on anything in it; for a NestedArtboard, in its box), nothing drawn under it has the pointer: Listeners there hear it leave, nested artboards there too, and a Layout there is not scrolled. Without it a pointer event is for everything under the pointer. What is not drawn (faded to nothing, or cut off by its artboard) shields nothing.";
    URL = 146, "url", Str, 0.0, "Event: an address the host is asked to open each time the event is reported (a host opens one only where it was told it may). Letters, digits and the marks of an address only: a space is `%20`.";
    URL_TARGET = 147, "urlTarget", Enum(names(&["blank", "self", "parent", "top"])), 0.0, "Event with a `url`: where a browser opens it. `blank` is a new tab.";
    SMOOTH = 148, "smooth", Float, 0.0, "Bind of a number or a color to the object: seconds over which the object's value goes to the Property's when that changes, in place of jumping there.";
    PAD = 149, "pad", Uint, 0.0, "Bind onto a string property: the least number of characters (256 at the most); a shorter text is filled with `padWith`, in front unless `padEnd`.";
    PAD_WITH = 150, "padWith", Str, 0.0, "Bind with `pad`: what a short text is filled with, as much of it as is short. Unless set: `0` in front of a number (after its sign), a space anywhere else.";
    PAD_END = 151, "padEnd", Bool, 0.0, "Bind with `pad`: fill after the text.";
    TRIM = 152, "trim", Bool, 0.0, "Bind of a string onto a string property: without the spaces and line ends at its two ends.";
    COMMAS = 153, "commas", Bool, 0.0, "Bind of a number onto a string property: a comma before every three digits of the whole part (1,234,567).";
    TRIM_ZEROS = 154, "trimZeros", Bool, 0.0, "Bind of a number onto a string property: without the zeros that end its decimals, and the point where none is left (2.50 is 2.5, and 3.00 is 3).";
    VERTICAL_ALIGN = 155, "verticalAlign", Enum(names(&["top", "middle", "bottom"])), 0.0, "Text, or TextInput, with a `height`: where its lines are in the box.";
    OVERFLOW = 156, "overflow", Enum(names(&["visible", "hidden", "clipped", "ellipsis", "fit"])), 0.0, "Text with a `height`: what becomes of what does not fit its box. `hidden` leaves out the lines that do not fit; `clipped` cuts the text off at the box; `ellipsis` leaves the lines out and ends the last one in an ellipsis (as it does a line too wide for the box); `fit` sets the text smaller until it fits.";
    LETTER_SPACING = 157, "letterSpacing", Float, 0.0, "Text or Run: more room after each letter but the last of a line, in artboard units (less, with a negative number).";
    PARAGRAPH_SPACING = 158, "paragraphSpacing", Float, 0.0, "Text: more room after each line that a newline ends, in artboard units.";
    NO_WRAP = 159, "noWrap", Bool, 0.0, "Text with a `width`: its lines are not broken to fit (the width is still what `align` and `overflow` work within).";
    MOMENTUM = 160, "momentum", Float, 0.0, "Layout that scrolls: let go of in a drag, its content goes on the way it was going and slows to rest. It goes as far again as its speed would take it in this many seconds, covering about two thirds of what is left in each such time (0.5 is like a phone's list; 0, the default, stops it where it is let go).";
    SNAP = 161, "snap", Bool, 0.0, "Layout that scrolls: let go of in a drag, or still under the wheel for 0.15 s, its content comes to rest with a child at its start: the one nearest to where it would have stopped.";
    SCROLL_PROGRESS = 162, "scrollProgress", Float, 0.0, "Layout that scrolls: how far its content has gone as a part of how far it can go, from 0 to 1 (0 where everything fits). It says what `scrolled` says: key or bind either (a scroll bar's thumb, a line that fills as one reads).";
    SOURCE_SPACE = 163, "sourceSpace", Enum(names(&["world", "local"])), 0.0, "`translation`, `rotation`, `scale` and `transform` Constraints: where the target is read. `world`: where it is on the artboard, with everything its parents do to it. `local`: its own place, turn and size within its parent.";
    DEST_SPACE = 164, "destSpace", Enum(names(&["world", "local"])), 0.0, "`translation`, `rotation`, `scale` and `transform` Constraints: where what is copied is put. `world`: on the artboard (the object ends up where the target is, whatever its own parent does). `local`: within the object's parent, as if written into its own `x`, `y`, `rotation` and scale (so `offset` and a parent that is turned or scaled go together; a Bone in a Bone still starts at its parent's far end, and a Layout's child at its place there).";
    MIN_MAX_SPACE = 165, "minMaxSpace", Enum(names(&["world", "local"])), 0.0, "`translation`, `rotation` and `scale` Constraints: where `min` and `max` are measured: on the artboard, or within the object's parent (a slider's thumb kept between the ends of a track that is itself turned). With one `axis` copied, the limits are on that axis of this space.";
    ORIGIN_X = 166, "originX", Float, 0.5, "`transform` Constraint: which point of the target the object is put at, across the target's own box (a Text's is the box of its lines): 0 its left edge, 0.5 the middle, 1 its right edge. Given neither this nor `originY` in the document, it is the target's own position (keying or binding one that the document does not give changes nothing). Joystick with a `handleSource`: which point of its box is at its `x` (0.5: the box is about it). Modifier: the point of a unit's box that it turns and is sized about, across.";
    ORIGIN_Y = 167, "originY", Float, 0.5, "`transform` Constraint: which point of the target the object is put at, down the target's own box: 0 its top, 0.5 the middle, 1 its bottom. Joystick with a `handleSource`: which point of its box is at its `y`. Modifier: the same point, down the unit's line.";
    INVERT = 168, "invert", Bool, 0.0, "`ik` Constraint: the chain bends the other way. Modifier: it changes what is outside its range and leaves what is inside. Clip: it cuts to all but the outline of its `source` (a hole in the shape of it).";
    ALIGN_TARGET = 169, "alignTarget", Ref, 0.0, "Listener for a pointer event: an object that is moved to where the pointer is each time the Listener fires (its `x` and `y` are set, within its parent): a cursor of your own with `move`, something to drag about with `drag`. Not where the pointer leaves: it is nowhere then.";
    PRESERVE_OFFSET = 170, "preserveOffset", Bool, 0.0, "Listener with `alignTarget`: the object keeps the distance it had from the pointer when the Listener began to fire, instead of jumping to it (a thumb that is taken hold of by its edge is not pulled to its middle).";
    HANDLE_SOURCE = 171, "handleSource", Ref, 0.0, "Joystick: an object whose place moves the handle. Where it is drawn (with what its parents, a Layout and its Constraints do to it) in the Joystick's box (its `x`, `y`, `width`, `height`, with `originX` / `originY`, in the space of what holds it: in a group, the box goes with the group as it moves, turns or is sized) is where the handle is: -1 at the left or the top edge, 1 at the right or the bottom, and no further. With a Listener that moves that object to the pointer, the pointer steers the joystick. An axis the box has no size along is left as it is.";
    WRAP_AFTER = 172, "wrapAfter", Uint, 0.0, "NestedArtboard with a `count`: how many copies go on a line along `flow` before the next line starts across it, `gap` away (a grid of cards: 3 makes rows of three, or with a column `flow`, columns of three). Each line is as large across as its largest copy. 0, the default: all on one line.";
    START = 173, "start", Float, 0.0, "Modifier: where its range starts, as a part of the text's units from 0 to 1 (0.5: half way through), or with `byIndex` as a count of them from 0. A range that ends before it starts holds nothing.";
    END = 174, "end", Float, 1.0, "Modifier: where its range ends, as `start` is said. With `byIndex`, `start` 1 and `end` 2 is the second unit alone.";
    SHIFT = 175, "shift", Float, 0.0, "Modifier: moves the range along the text, in what `start` and `end` are said in. Key it, or bind it, to run an effect through the text (letters that come in one by one).";
    UNITS = 176, "units", Enum(names(&["characters", "letters", "words", "lines"])), 0.0, "Modifier: what its range counts, and what is moved, turned and sized as one: every character of the text as it is written (a space and a newline too, wherever the lines break), the `letters` alone (no spaces), words, or lines as the text is broken (the Text's lines, in a Run too). A Range that says none counts its Modifier's.";
    BY_INDEX = 177, "byIndex", Bool, 0.0, "Modifier: `start`, `end` and `shift` count units (the third letter) in place of parts of the text.";
    FALLOFF_FROM = 178, "falloffFrom", Float, 0.0, "Modifier: how far into its range the change has come to its whole, from 0 to 1 of the range: 0.25 lets it grow over the first quarter. 0, the default: at once.";
    FALLOFF_TO = 179, "falloffTo", Float, 1.0, "Modifier: how far into its range the change begins to go again, from 0 to 1 of the range: 0.75 lets it go over the last quarter. 1, the default: it ends at once. Where the two cross (`falloffFrom` above `falloffTo`) a unit gets the lesser of the two. With `interp` `cubic` and the `ease` numbers, it comes and goes along that curve.";
    BIND_POSE = 180, "bind", Str, 0.0, "Skin: how the Path was bound to the bone: six numbers, `a b c d tx ty`, of the matrix that takes a point of the Path, in its own space as it was then, into the bone's space as it was then (a point is at `a·x + c·y + tx`, `b·x + d·y + ty`). The Path's points are where they were then, and each goes with its bones from there. Without it the Path is bound as the document's own values pose it.";
    COPY = 183, "copy", Uint, 0.0, "Start: the copy of a list it starts, 1 the first, 2 the second; 0 (the default) every copy.";
    CODE = 184, "code", Str, 0.0, "ScriptAsset: its Luau source, compiled when the file is loaded.";
    SCRIPT = 185, "script", Ref, 0.0, "Bind: the ScriptAsset (a converter) its value goes through: the script's `convert` is called with the Property's value when that changes, and what it gives back is written to the object; on a Bind that writes back, its `reverseConvert` with what the object holds, and what that gives back goes into the Property. Condition: the ScriptAsset (a condition, as Rive's) whose `evaluate()` says whether it holds, called each time its transition is weighed: only `true` holds (an error, a script past its time limit, a build that runs no scripts: it does not). Action: the ScriptAsset whose `performAction()` runs when its Transition or Listener fires: it reads and writes the view model's Properties by name through its context (`context:viewModel():getNumber(name).value`, and `getString`, `getBoolean`, `getColor`, `getEnum`, `getTrigger(name):fire()`, as Rive's), and what it wrote is written after it to the (first) Property of that name, where it can hold it. Key or Transition: the ScriptAsset (an interpolator, as Rive's) that eases it, in place of its `interp`: its `transform(t)`, with how far it has gone from 0 to 1, gives how far its value (or a Transition's fade) is; anything but a number, or a build that runs no scripts, is at a constant rate. ScriptedNode: the ScriptAsset whose `advance(seconds)` and `draw(renderer)` draw it each frame. ScriptedPathEffect: the ScriptAsset whose `update(path)` gives back the outline its paint paints. ScriptedLayout: a ScriptedNode's, with `measure()` and `resize(size)`.";
    QUANTIZE = 186, "quantize", Bool, 0.0, "Animation: plays a whole frame at a time (of its `fps`), as a flipbook does, not smoothly between them.";
    STACK = 187, "stack", Enum(names(&["none", "frame", "design"])), 0.0, "A blend or direct State: how its animations are laid together. `none` (Zuri's): a blend mixes the two around its input, a direct lays each over the design values. `frame` (Rive's): each in turn, at its weight, over what is there, which the frame before left: the result hangs on their order and settles over frames. `design` (Rive's 1D blend with its Reset): the same, over the design values.";
    SIGNATURE = 188, "signature", Bytes, 0.0, "ScriptAsset: an Ed25519 signature (64 bytes) of `ZuriScript/1`, a zero byte, the length of its name (4 bytes, little-endian), its name and its `code`, which a host that runs only signed scripts checks against the keys it trusts (`zuri sign` writes it; docs/dev/scripting.md).";
    CAN_FOCUS = 189, "canFocus", Bool, 1.0, "Focus: its object can have the keyboard's focus (a Listener's `focus` action, the host's `focus`). Off, it is only a scope for what is inside it.";
    TRAVERSE = 190, "traverse", Bool, 1.0, "Focus: Tab (the host's `focus_next`) stops at its object. Off, only a Listener's `focus: target` or the host gives it focus.";
    EDGE = 191, "edge", Enum(names(&["parent", "loop", "stop"])), 0.0, "Focus with others inside it: what Tab does past the last of them (or Shift-Tab past the first). `parent`: goes on to what follows it; `loop`: back to the first of them; `stop`: stays on the last.";
    FOCUS_MOVE = 192, "focus", Enum(names(&["none", "target", "next", "previous", "clear", "left", "right", "up", "down"])), 0.0, "Listener: also moves the keyboard's focus when it fires: to its `target` (which needs a Focus), to the next or previous object in Tab's order, off everything, or to the nearest object that way on the screen (`left` ... `down`: an arrow key's, with a key Listener).";
    FOCUSED = 193, "focused", Ref, 0.0, "Condition, in place of an `input`: holds while the keyboard's focus is on this object (which has a Focus) or inside it; with `op` `ne`, while it is not. Rive's focus condition.";
    DRAW_AT = 194, "drawAt", Uint, 0.0, "Drawn: where what is in it is drawn, by its DrawTargets: 0 in its place, 1 by the first DrawTarget it holds, 2 by the second, and so on (Rive's draw rules). What a DrawTarget moves is all that is drawn in it, but what is in a smaller one that holds DrawTargets of its own: that one says for it. Key it to switch.";
    PLACE = 195, "place", Enum(names(&["over", "under"])), 0.0, "DrawTarget: whether what it moves is drawn just over its `target` (and what is in it) or just under.";
    MARGIN = 196, "margin", Float, 0.0, "A Layout inside a Layout: room kept clear about it, on every side: it takes that much more room in its parent's flow and stands that far in from where it is placed (as CSS's margin; less, with a negative number).";
    MARGIN_LEFT = 197, "marginLeft", Float, 0.0, "More margin on its left side, added to `margin`.";
    MARGIN_TOP = 198, "marginTop", Float, 0.0, "More margin on its top side, added to `margin`.";
    MARGIN_RIGHT = 199, "marginRight", Float, 0.0, "More margin on its right side, added to `margin`.";
    MARGIN_BOTTOM = 200, "marginBottom", Float, 0.0, "More margin on its bottom side, added to `margin`.";
    PLACE_X = 201, "placeX", Enum(names(&["start", "end", "flow"])), 0.0, "A Layout that is `absolute` in a Layout: where it stands across: from its parent's left edge (`start`), against its right edge (`end`: `x` moves it back from there with a negative number), or where its parent's `justify` (in a row) or `alignItems` (in a column) puts what it holds (`flow`); its margins kept, and `x` moving it from there.";
    RADIUS_TR = 205, "radiusTR", Float, 0.0, "Rectangle: the radius of its top right corner, where it is not `radius` (which is the top left's, and every corner's that has none of its own).";
    RADIUS_BR = 206, "radiusBR", Float, 0.0, "Rectangle: the radius of its bottom right corner, where it is not `radius`.";
    RADIUS_BL = 207, "radiusBL", Float, 0.0, "Rectangle: the radius of its bottom left corner, where it is not `radius`.";
    FEATHER_WORLD = 208, "featherWorld", Bool, 0.0, "Fill or Stroke: its `featherX` / `featherY` are in the artboard's space, not the shape's: the offset stays as it is while the shape turns or is sized (Rive's feather in world space).";
    DASH_ROUND = 209, "dashRound", Bool, 0.0, "Stroke with dashes: the pattern starts `dashOffset` back along each path and goes round it once from there, the end of the pattern before that point, and a dash across a closed path's start is one (Rive's). Otherwise it runs from the path's start, shifted by `dashOffset` (SVG's stroke-dashoffset).";
    CAPTURE = 212, "capture", Bool, 0.0, "Key or pointer Listener with a `target`: heard before what is inside its target, outermost first (Rive's capture phase). A key one naming its key takes the key, and nothing inside its target nor around it hears it (one of any key only watches); otherwise a key goes from the focus outwards, and the first object with a Listener that hears it takes it. A pointer one is heard before the rest; with `stopPropagation`, a press it hears is its own.";
    STOP_PROPAGATION = 215, "stopPropagation", Bool, 0.0, "`capture` Listener of `down`: a press it hears is its own until it is let go: nothing inside its target, nor in a nested artboard there, hears the pointer till then (Rive's).";
    MULTILINE = 216, "multiline", Bool, 0.0, "TextInput: Enter makes a new line, and a line break typed or pasted is one; else it is a space, and Enter goes on to what holds the input (Rive's `multiline`).";
    OBSCURED = 217, "obscured", Bool, 0.0, "TextInput: what is typed shows as bullets, as a password does (Rive's `obscured`).";
    MAX_CHARACTERS = 218, "maxCharacters", Uint, 0.0, "TextInput: no more characters than this can be typed or pasted in (0: any).";
    GAMEPAD = 219, "gamepad", Enum(names(&["button", "axis", "connected", "disconnected"])), 0.0, "GamepadInput: what of a gamepad it matches: a `button` pressed or let go, an `axis` moved (each change: Rive's have no dead zone), a gamepad `connected` or `disconnected`.";
    SLOT = 220, "slot", Uint, 0.0, "GamepadInput: which button or axis, by its place in the standard gamepad's (W3C's: buttons 0 south, 1 east, 2 west, 3 north, 4 and 5 the shoulders, 6 and 7 the triggers, 8 back (select), 9 start, 10 and 11 the sticks pressed, 12 to 15 the pad's up, down, left and right, 16 home; axes 0 and 1 the left stick across and down, 2 and 3 the right, 4 and 5 the triggers); with `raw`, the device's own.";
    PHASE = 221, "phase", Enum(names(&["down", "up", "both"])), 0.0, "GamepadInput of a `button`: its press or its release, as Rive's judges them: each change the host reports at half or more is a press, each below half a release (send changes only; an analog trigger moving within one half is heard each time); or both.";
    RAW = 222, "raw", Bool, 0.0, "GamepadInput: `slot` is the device's own number for it, not the standard gamepad's (which a device that is not standard has none of).";
    PAD_VALUE = 223, "padValue", Enum(names(&["none", "pressed", "button", "axis", "changed"])), 0.0, "A `gamepad` Listener's, or an Action's in one: what its `set` or `add` takes in place of its `value`, of the gamepad it heard (Rive's): whether its button `padIndex` is pressed (1 or 0), that button's value (0 to 1), its axis `padIndex` (-1 to 1), or the value that `changed`; into a bool, 1 at half or more. (A runtime from before it sets `value`.)";
    PAD_INDEX = 224, "padIndex", Uint, 0.0, "With a `padValue` of `pressed`, `button` or `axis`: which button or axis, by the device's own number.";
    SCROLL_BAR = 226, "scrollBar", Ref, 0.0, "Layout inside a Layout (its track): a scroll bar's thumb for the Layout that scrolls that this names. Along the way that one scrolls, it is placed in its track's box, inside its padding, as far along as that one has scrolled, and is as long as the part of its content that shows (unless `ownLength`). It takes room in its track as any child does: keep it the only one there, or make it `absolute`.";
    SCROLL_INDEX = 228, "scrollIndex", Float, 0.0, "Layout that scrolls: which of its children is at its start, and how far it has gone toward the next (1.5: halfway from the second to the third; the children of one line count as its first). It says what `scrolled` says: set it, or bind it, to bring a child to the start (the way to a page by its number).";
    PITCH = 230, "pitch", Float, 1.0, "Event with a sound: how fast the host plays it, which raises its pitch as much (2 an octave up and twice as fast, 0.5 an octave down), from 0.25 to 4.";
    STOPS = 231, "stops", Bool, 0.0, "Event with a sound: reported, it stops that sound wherever the host is playing it (each time it was started), instead of starting it.";
    MAX_LINES = 232, "maxLines", Uint, 0.0, "TextInput: what is typed or pasted that would set its text in more lines than this (each line it wraps to counts) does not go in (0: any). What is in it already, or deleted, is left as it is.";
    DRAG_RATE = 233, "dragRate", Float, 1.0, "Layout that scrolls: how far it goes for each unit the pointer drags it or the wheel turns it (Rive's `dragMultiplier`): 2 twice as far, 0 not at all, less than 0 the other way.";
    INTERACTIVE = 234, "interactive", Bool, 1.0, "Layout that scrolls: the pointer and the wheel move it (off: only what sets `scrolled`, `scrollProgress` or `scrollIndex` does, as Rive's `interactive`).";
    WHEEL = 235, "wheel", Bool, 1.0, "Layout that scrolls: the wheel and a trackpad move it (off: only the pointer's drag, as Rive's `wheelInteractive`).";
    TEXTURE = 236, "texture", Ref, 0.0, "Model: the ImageAsset its mesh is painted with, by the mesh's texture coordinates (a mesh imported with them), times its colors and light. Not in the lite web build, which paints the colors alone.";
    TAKE = 237, "take", Uint, 0.0, "Model: which of its mesh's own animations (a skinned or morphed glTF's or FBX's, imported) poses it, 0 its first; one it does not have leaves it at rest. Not in the lite web build, which shows it as it was bound.";
    TAKE_TIME = 238, "takeTime", Float, 0.0, "Model: how far into its `take` it is posed, in seconds (held at its ends). Key it, or bind it, to play the take.";
    BY = 239, "by", Enum(names(&["outline", "alpha", "brightness"])), 0.0, "Clip: what it clips by. `outline`: the outline of its `source`. `alpha`: as much as its source draws, pixel by pixel (its coverage times its alpha), the source drawn as itself with its own opacity taken as 1 (a source kept at opacity 0 still clips). `brightness`: as much as the source is bright there (Rec. 709) times its alpha. `invert` takes the rest. A build without masks (the web's lite) clips by the outline.";
    LOOPS = 229, "loops", Bool, 0.0, "Layout that scrolls, not wrapping: its content goes round (a carousel). Past its last child comes its first again, a gap on, and it scrolls on either way without end; it snaps to its children's starts, and its `scrollIndex` goes round with it (its `scrollProgress` stays 0). Each child shows once, so give it enough to fill its box. A `scrollBar` of it is left where it is.";
    OWN_LENGTH = 227, "ownLength", Bool, 0.0, "Layout with a `scrollBar`: it keeps its own length, and is only placed along its track.";
    ELASTIC = 225, "elastic", Float, 0.0, "Layout that scrolls: dragged past an end (or carried there by its `momentum`), its content goes on, less and less (what is past the end, to this power: 0.66 is Rive's, 1 goes with the pointer), and let go, it springs back. Its content bounces so where it all fits too. 0, the default: it stops at its ends. Not the wheel's.";
    RANGE_MODE = 213, "mode", Enum(names(&["add", "subtract", "multiply", "min", "max", "difference"])), 0.0, "Range: how what it holds comes into its Modifier's, after the Modifier's own range and the Ranges before it (Rive's range modes): added, taken away, multiplied, the lesser, the greater, or how far apart the two are.";
    CLAMP = 214, "clamp", Bool, 0.0, "Range, or a Modifier's own range: what the Modifier holds is kept within 0 and 1 after it comes in.";
    STRAIGHT = 211, "straight", Bool, 0.0, "Gradient: its stops are mixed as they are and premultiplied after (Rive's, as a browser's canvas and SVG do, and lottie-web; the importers of those set it), so toward a transparent stop the color goes toward that stop's own color (a transparent white, white). Otherwise premultiplied, which has no dark fringe toward a transparent black.";
    WHEN_CHANGED = 210, "whenChanged", Bool, 0.0, "Bind to the object: writes only when what it writes changes (at first, and after a play or a seek), and before the keys, as Rive's bind writes when its Property changes and before its layers apply, so that what an animation keys wins and stays. Otherwise it writes every frame.";
    HEARS = 204, "hears", Str, 0.0, "Listener with event `event`: the name of the Event it hears, reported by its `target` (a NestedArtboard: an Event of what it plays, as Rive's event listener on a nested artboard) or, with no `target`, by this artboard (a Cue, a Transition or a Listener of its).";
    SHRINK = 203, "shrink", Float, 0.0, "A Layout inside a Layout: its share of what its parent's line is too long by, as its size weighs (0 keeps its own size). Children of `shrink` 1 that do not fit take it back each by its size, as a flexbox shrinks them, line by line (not in a Layout that scrolls).";
    PLACE_Y = 202, "placeY", Enum(names(&["start", "end", "flow"])), 0.0, "A Layout that is `absolute` in a Layout: where it stands down: from its parent's top edge, against its bottom edge, or where its parent puts what it holds (`flow`), as `placeX` across.";
    AXES = 182, "axes", Str, 0.0, "Text, Run: where a variable font is set on its axes other than the weight (`weight` is that), each a four-letter tag and a number: `opsz 14 slnt -10`. An axis it does not name, or the font has not, is as the font is; a `wght` here is set after `weight`, and wins. A Run's are set over its Text's (what it names is its own, the rest its Text's), but for the Text's `wght`: a Run has its own `weight`.";
    ALIGN_CONTENT = 181, "alignContent", Enum(names(&["start", "center", "end"])), 0.0, "Layout that wraps: where its lines go across the room: from the start (the top of a row), in the middle, or against the end.";
    SOLO = 85, "solo", Uint, 0.0, "Draw only this child: 1 is the first drawable child, 2 the second, and so on. 0 draws all. Key it to switch between children.";
}

use p::*;
const NAMED: &[u16] = &[NAME];
const XF: &[u16] = &[X, Y, ROTATION, SCALE_X, SCALE_Y];
// What anything drawn has: how it fades and where it is among its siblings, its place in a
// Layout (`absolute`), whether it keeps the pointer from what is under it (`opaque`), and
// where what is in it is drawn (`drawAt`).
const DRAWN: &[u16] = &[OPACITY, ORDER, ABSOLUTE, OPAQUE_TARGET, DRAW_AT];
const SIZED: &[u16] = &[WIDTH, HEIGHT];

use t::*;

types! {
    ARTBOARD = 1, "Artboard", [NAMED, SIZED, &[CLIP]], [], "A canvas with its own size, content, animations, state machines and view model. Fill children paint its background.";
    NODE = 2, "Node", [NAMED, XF, DRAWN, &[SOLO]], [ARTBOARD, NODE, SHAPE, BONE, LAYOUT], "A group: transforms and fades everything inside it. With `solo` it shows one child at a time.";
    SHAPE = 3, "Shape", [NAMED, XF, DRAWN, &[BLEND_MODE]], [ARTBOARD, NODE, SHAPE, BONE, LAYOUT], "Geometry children (Rectangle, Ellipse, Polygon, Star, Path) painted by Fill and Stroke children, in order.";
    RECTANGLE = 4, "Rectangle", [NAMED, XF, SIZED, &[RADIUS, RADIUS_TR, RADIUS_BR, RADIUS_BL]], [SHAPE], "Rectangle centered on its position.";
    ELLIPSE = 5, "Ellipse", [NAMED, XF, SIZED], [SHAPE], "Ellipse centered on its position.";
    POLYGON = 6, "Polygon", [NAMED, XF, SIZED, &[POINTS]], [SHAPE], "Regular polygon inscribed in width x height.";
    STAR = 7, "Star", [NAMED, XF, SIZED, &[POINTS, INNER_RADIUS]], [SHAPE], "Star inscribed in width x height.";
    PATH = 8, "Path", [NAMED, XF, &[D]], [SHAPE], "Free-form path from SVG path data.";
    FILL = 9, "Fill", [NAMED, &[COLOR, FILL_RULE, FEATHER, FEATHER_INNER, FEATHER_X, FEATHER_Y, FEATHER_WORLD, TRIM_START, TRIM_END, TRIM_OFFSET, TRIM_MODE]], [SHAPE, ARTBOARD, TEXT_NODE, RUN, LAYOUT, TEXT_INPUT, CARET, SELECTION], "Fills the parent's geometry with a color, or with a gradient / shader child; trimmed, what is left of each path is filled as if closed (Rive's).";
    STROKE = 10, "Stroke", [NAMED, &[COLOR, THICKNESS, CAP, JOIN, TRIM_START, TRIM_END, TRIM_OFFSET, TRIM_MODE, DASH, GAP, DASH_OFFSET, DASH_ROUND, FEATHER, FEATHER_X, FEATHER_Y, FEATHER_WORLD]], [SHAPE, ARTBOARD, TEXT_NODE, RUN, LAYOUT, TEXT_INPUT, CARET, SELECTION], "Outlines the parent's geometry.";
    LINEAR_GRADIENT = 11, "LinearGradient", [NAMED, &[X0, Y0, X1, Y1, STRAIGHT]], [FILL, STROKE], "Gradient along a line. Needs GradientStop children.";
    RADIAL_GRADIENT = 12, "RadialGradient", [NAMED, &[X0, Y0, RADIUS, STRAIGHT]], [FILL, STROKE], "Gradient outward from a center. Needs GradientStop children.";
    GRADIENT_STOP = 13, "GradientStop", [NAMED, &[COLOR, POSITION]], [LINEAR_GRADIENT, RADIAL_GRADIENT], "One color along a gradient.";
    FOCUS = 58, "Focus", [&[CAN_FOCUS, TRAVERSE, EDGE]], [NODE, SHAPE, IMAGE, TEXT_NODE, MODEL, BONE, LAYOUT, TEXT_INPUT], "Its parent can have the keyboard's focus: Tab goes from one to the next in the document's order, a key Listener on it hears keys while it has focus, and `focus` / `blur` Listeners hear focus come and go. One with others inside it is a scope for them (`edge`). Rive's FocusData.";
    DRAW_TARGET = 59, "DrawTarget", [NAMED, &[TARGET, PLACE]], [NODE, SHAPE, IMAGE, TEXT_NODE, NESTED_ARTBOARD, MODEL, BONE, LAYOUT], "Where its parent's `drawAt` can draw what is in the parent: just over (or under) another object of the artboard, wherever that is, instead of in its own place. What is moved keeps its own place on screen, its clips and its fading. Rive's DrawTarget.";
    CLIP_NODE = 14, "Clip", [NAMED, &[SOURCE, FILL_RULE, INVERT, CLIP, BY]], [NODE, SHAPE, IMAGE, TEXT_NODE, NESTED_ARTBOARD, MODEL, BONE, LAYOUT], "Clips its parent (and everything inside it) to the outline of `source`: a Shape, a Text, or the box of an Image or Model; a group (a Node or Bone) clips to all the Shapes drawn in it, each where it stands, as one (none: all is clipped away, as Rive's). With `fillRule` `evenodd`, to where an odd number of the outline's paths overlap: one path in another cuts a hole; `clockwise`, to what is wound clockwise (the path's own way round). With `invert`, to everything but the outline.";
    IMAGE = 15, "Image", [NAMED, XF, DRAWN, SIZED, &[ASSET, SLICE_LEFT, SLICE_TOP, SLICE_RIGHT, SLICE_BOTTOM]], [ARTBOARD, NODE, SHAPE, BONE, LAYOUT], "A bitmap from an ImageAsset, centered on its position. Width/height 0 = the image's own size.";
    TEXT_NODE = 16, "Text", [NAMED, XF, DRAWN, &[TEXT, ASSET, SIZE, WIDTH, HEIGHT, ALIGN, VERTICAL_ALIGN, OVERFLOW, NO_WRAP, LINE_HEIGHT, LETTER_SPACING, PARAGRAPH_SPACING, WEIGHT, AXES, FOLLOW, POSITION]], [ARTBOARD, NODE, SHAPE, BONE, LAYOUT], "Text set in a FontAsset, painted by its Fill/Stroke children. `width` > 0 wraps lines.";
    NESTED_ARTBOARD = 17, "NestedArtboard", [NAMED, XF, DRAWN, &[ARTBOARD_REF, PLAY, SPEED, COUNT, FLOW, GAP, WRAP_AFTER, MAX_WIDTH, MAX_HEIGHT]], [ARTBOARD, NODE, SHAPE, BONE, LAYOUT], "A live instance of another artboard (a reusable component). Bind children with `into` pass it data. With a `count` it is a list: that many copies in a row or a column, or in a grid: with `wrapAfter` so many to a line, with `maxWidth` (`maxHeight` in a column) as many as fit.";
    MODEL = 18, "Model", [NAMED, XF, DRAWN, SIZED, &[ASSET, ROTATION_X, ROTATION_Y, ROTATION_Z, FOV, TEXTURE, TAKE, TAKE_TIME]], [ARTBOARD, NODE, SHAPE, BONE, LAYOUT], "A 3D mesh (imported from OBJ, glTF/GLB or FBX) rendered inside a width x height viewport.";
    SHADER_PAINT = 19, "ShaderPaint", [NAMED, &[ASSET, P0, P1, P2, P3]], [FILL, STROKE], "Paints with a ShaderAsset. Where no GPU is available the parent paint's color is used.";
    ANIMATION = 20, "Animation", [NAMED, &[FPS, DURATION, LOOP, SPEED, QUANTIZE]], [ARTBOARD], "A timeline of Tracks.";
    TRACK = 21, "Track", [&[TARGET, PROPERTY]], [ANIMATION], "Animates one property of one object through its Key children.";
    CONSTRAINT = 24, "Constraint", [NAMED, &[CONSTRAIN, TARGET, STRENGTH, AXIS, FACTOR, OFFSET, MIN, MAX, SOURCE_SPACE, DEST_SPACE, MIN_MAX_SPACE, ORIGIN_X, ORIGIN_Y, DISTANCE, LIMIT, POSITION, ORIENT, BONES, INVERT]], [NODE, SHAPE, IMAGE, TEXT_NODE, NESTED_ARTBOARD, MODEL, BONE, LAYOUT], "Makes its parent follow another object: its position, rotation or scale, a distance from it, or a place along its outline. Applied after animation; several apply in order. A copy is on the artboard unless `sourceSpace`, `destSpace` or `minMaxSpace` says `local`.";
    BONE = 25, "Bone", [NAMED, XF, DRAWN, &[LENGTH]], [ARTBOARD, NODE, SHAPE, BONE, LAYOUT], "A joint of a skeleton: it carries what is inside it, as a Node does, and a Bone inside it starts at its far end (`length` along its x axis). Chains of bones can be posed by an `ik` Constraint.";
    SKIN = 26, "Skin", [&[TARGET, WEIGHTS, BIND_POSE]], [PATH], "Binds its parent Path to a Bone, so that the outline bends when the bone moves: one Skin per bone, each with `weights`. The path fits its bones in the pose the document's own values describe (before Constraints, animation and Binds), or as its `bind` says.";
    RUN = 27, "Run", [NAMED, &[TEXT, ASSET, SIZE, WEIGHT, AXES, LETTER_SPACING]], [TEXT_NODE], "A stretch of a Text in its own style. A Text with Runs shows them one after another as one text (its own `text` is not shown). A Run has its own `size` and `weight`, and its Text's font unless it names an `asset`; with Fill or Stroke children it is painted by those, on top of what the Text's paints paint.";
    MODIFIER = 44, "Modifier", [NAMED, &[UNITS, START, END, SHIFT, BY_INDEX, FALLOFF_FROM, FALLOFF_TO, INTERP, EASE_X1, EASE_Y1, EASE_X2, EASE_Y2, STRENGTH, INVERT, CLAMP, X, Y, ROTATION, SCALE_X, SCALE_Y, ORIGIN_X, ORIGIN_Y, OPACITY]], [TEXT_NODE, RUN], "Changes some of the letters of its Text (in a Run: of that Run alone). Its range (`start`, `end`, `shift`, in `units`) says which; each unit in it is moved by `x` / `y`, turned by `rotation`, sized by `scaleX` / `scaleY` about a point of its own box, and faded to `opacity`. Where the range comes in and goes out (`falloffFrom`, `falloffTo`) a unit gets a part of the change. Several apply in order. The text keeps its lines and its box: a Modifier moves ink, not room.";
    LAYOUT = 28, "Layout", [NAMED, XF, DRAWN, SIZED, &[MIN_WIDTH, MAX_WIDTH, MIN_HEIGHT, MAX_HEIGHT, SCROLL, SCROLLED, MOMENTUM, SNAP, SCROLL_PROGRESS, SCROLL_INDEX, LOOPS, ELASTIC, SCROLL_BAR, OWN_LENGTH, DRAG_RATE, INTERACTIVE, WHEEL, FLOW, GAP, PADDING, PADDING_LEFT, PADDING_TOP, PADDING_RIGHT, PADDING_BOTTOM, WRAP, JUSTIFY, ALIGN_ITEMS, ALIGN_CONTENT, GROW, SHRINK, RADIUS, MARGIN, MARGIN_LEFT, MARGIN_TOP, MARGIN_RIGHT, MARGIN_BOTTOM, PLACE_X, PLACE_Y]], [ARTBOARD, NODE, LAYOUT, BONE], "A box that arranges what is inside it in a row or a column, like a CSS flex container: Shapes, Texts, Images, Nodes and other Layouts, each taking the room of its own box unless it is `absolute`. Fill and Stroke children paint the box. Inside a Layout, a child's `x` and `y` move it from the place the Layout gives it.";
    JOYSTICK = 29, "Joystick", [NAMED, &[HANDLE_X, HANDLE_Y, X_ANIMATION, Y_ANIMATION, INVERT_X, INVERT_Y, HANDLE_SOURCE, X, Y, WIDTH, HEIGHT, ORIGIN_X, ORIGIN_Y]], [ARTBOARD, NODE, SHAPE, BONE], "A handle that poses the scene: `handleX` and `handleY`, each from -1 to 1, say how far into `xAnimation` and `yAnimation` the scene is (-1 is the animation's first frame, 0 its middle, 1 its last). Key them, or bind them to the view model. What the joystick poses is applied after the state machine or animation that is playing; an animation that is itself being played is left to play.";
    CUE = 23, "Cue", [&[FRAME, EMIT, INPUT]], [ANIMATION], "Each time playback passes `frame`: reports the `emit` Event to the host, and fires the trigger `input` (for the whole of the next frame, as a Transition's Action does; a Bind takes it into a nested artboard).";
    KEY = 22, "Key", [&[FRAME, VALUE, COLOR_VALUE, TEXT_VALUE, INTERP, EASE_X1, EASE_Y1, EASE_X2, EASE_Y2, AMPLITUDE, PERIOD, SCRIPT]], [TRACK], "A key frame.";
    STATE_MACHINE = 30, "StateMachine", [NAMED], [ARTBOARD], "Interactive logic: Layers of States joined by Transitions, plus pointer Listeners.";
    LAYER = 31, "Layer", [NAMED], [STATE_MACHINE], "An independent state graph. Layers run together; later layers override earlier ones. Needs one `entry` State.";
    STATE = 32, "State", [NAMED, &[KIND, ANIMATION_REF, SPEED, INPUT, STACK]], [LAYER], "A node of the state graph.";
    BLEND_ANIMATION = 33, "BlendAnimation", [&[ANIMATION_REF, VALUE, INPUT]], [STATE], "One animation of a `blend` State, placed at `value` on the input's axis; or of a `direct` State, where `value` (or `input`) is its weight.";
    TRANSITION = 34, "Transition", [&[TO, BLEND, EXIT_TIME, EMIT, INTERP, EASE_X1, EASE_Y1, EASE_X2, EASE_Y2, PAUSE, CHANCE, SCRIPT]], [STATE], "Leaves the parent State for `to` when all its Condition children hold. Action children run when it fires.";
    CONDITION = 35, "Condition", [&[INPUT, OP, VALUE, COLOR_VALUE, TEXT_VALUE, WITH, FOCUSED, SCRIPT]], [TRANSITION], "A test on a view-model Property (or, with `focused`, on where the keyboard's focus is; or, with `script`, what a script says). One of a string or a color is `eq` or `ne` its `value` (a string, a #color) or its `with`; other tests of them are false, as in Rive.";
    ACTION_NODE = 38, "Action", [&[INPUT, ACTION, VALUE, PAD_VALUE, PAD_INDEX, SCRIPT]], [TRANSITION, LISTENER], "Changes a view-model Property when the Transition or Listener it is in fires; or, with `script`, runs that script's `performAction()`.";
    RANGE = 61, "Range", [NAMED, &[UNITS, START, END, SHIFT, BY_INDEX, FALLOFF_FROM, FALLOFF_TO, INTERP, EASE_X1, EASE_Y1, EASE_X2, EASE_Y2, STRENGTH, INVERT, RANGE_MODE, CLAMP]], [MODIFIER], "A further range of its Modifier, of its own `units` or else its Modifier's: how much of the change a unit gets is the Modifier's own range, then each Range's in order, by its `mode` (Rive's TextModifierRanges of one group). (A runtime from before it skips it.)";
    TEXT_INPUT = 62, "TextInput", [NAMED, XF, DRAWN, &[TEXT, ASSET, SIZE, WIDTH, HEIGHT, ALIGN, VERTICAL_ALIGN, LINE_HEIGHT, LETTER_SPACING, WEIGHT, AXES, MULTILINE, OBSCURED, MAX_CHARACTERS, MAX_LINES]], [ARTBOARD, NODE, SHAPE, BONE, LAYOUT], "Text that can be typed into (Rive's TextInput): set as a Text is, painted by its Fill/Stroke children; with a Focus child it takes the keyboard's focus (a press on it gives it, a press elsewhere takes it away), and then what is typed, the arrows, Home, End, Backspace and Delete, Shift to select. Its `text` is what is in it: a Bind both ways gives it to the view model. Its Caret and Selection children draw those. In a Layout that scrolls (its way: across for one line, down for many), that Layout keeps its caret in view. A `height` is the box `verticalAlign` sets its lines in. (A runtime from before it skips it.)";
    CARET = 63, "Caret", [NAMED], [TEXT_INPUT], "Where typing goes in its TextInput, drawn by its own Fill/Stroke children while the input has focus: a bar a unit wide, as tall as the line, blinking every half second (Rive's TextInputCursor).";
    GAMEPAD_INPUT = 65, "GamepadInput", [&[GAMEPAD, SLOT, PHASE, RAW]], [LISTENER], "What a `gamepad` Listener hears (Rive's GamepadInput): a button, an axis, or a gamepad connected or disconnected. A Listener with several hears what any of them matches. (A runtime from before it skips it.)";
    SCRIPTED_NODE = 66, "ScriptedNode", [NAMED, XF, DRAWN, &[SCRIPT]], [ARTBOARD, NODE, SHAPE, BONE, LAYOUT], "What a script draws (Rive's scripted drawable): each frame its `advance(seconds)`, then its `draw(renderer)`, whose `renderer:drawPath(path, paint)` draws a `Path` (`Path.new()`, `moveTo`, `lineTo`, `quadTo`, `cubicTo`, `close`, of `Vector.xy(x, y)`) with a `Paint` (`Paint.with{ style = \"fill\" or \"stroke\", color = 0xAARRGGBB, thickness, cap, join }`), in its own place. Its ScriptInput children are its inputs. A build that runs no scripts draws nothing of it.";
    SCRIPTED_PATH_EFFECT = 67, "ScriptedPathEffect", [&[SCRIPT]], [FILL, STROKE], "What a script makes of the outline its Fill or Stroke paints (Rive's scripted path effect): its `update(path)` is given the outline as a `Path` (curves as the lines they are drawn with) and gives back the `Path` that is painted; given nothing back, or failing, the outline is painted as it is. Asked again where the outline changes. Its ScriptInput children are its inputs. A build that runs no scripts paints the outline as it is.";
    SCRIPTED_LAYOUT = 68, "ScriptedLayout", [NAMED, XF, DRAWN, &[SCRIPT]], [LAYOUT], "A ScriptedNode in a Layout that is laid out as its script says (Rive's scripted layout): its box, from its own place, is the size its `measure()` gives back (a `Vector`; none, or a failure, is no room), asked whenever its Layout is arranged; its `resize(size)` is told the size it came to when that changes. It is drawn as a ScriptedNode is, and is pressed within its box. A build that runs no scripts gives it no room.";
    SELECTION = 64, "Selection", [NAMED], [TEXT_INPUT], "What is selected in its TextInput, drawn by its own Fill/Stroke children behind the text: a box along each line it is on (Rive's TextInputSelection).";
    EMIT_NODE = 60, "Emit", [&[EMIT]], [TRANSITION, LISTENER], "Reports its `emit` Event when the Transition or Listener it is in fires: after that one's own, in order. (A runtime from before it skips it, and so the Event, and loads the file all the same.)";
    LISTENER = 36, "Listener", [NAMED, &[TARGET, EVENT, INPUT, ACTION, VALUE, EMIT, WITH, KEY_NAME, ALIGN_TARGET, PRESERVE_OFFSET, FOCUS_MOVE, HEARS, CAPTURE, STOP_PROPAGATION, PAD_VALUE, PAD_INDEX]], [STATE_MACHINE], "Turns a pointer event on `target`, a key, an Event reported, or a change of a view-model Property, into changes of view-model Properties and an Event for the host.";
    EVENT_NODE = 37, "Event", [NAMED, &[ASSET, VOLUME, LOOP, PITCH, STOPS, URL, URL_TARGET]], [ARTBOARD], "A named signal reported to the host application. With an `asset` (an AudioAsset) the host also plays that sound each time the event is reported; with a `url` it is asked to open that address.";
    VIEW_MODEL = 40, "ViewModel", [NAMED], [ARTBOARD], "The artboard's data contract with the host: a set of typed Properties.";
    PROPERTY_NODE = 41, "Property", [NAMED, &[VALUE_TYPE, VALUE, COLOR_VALUE, TEXT_VALUE]], [VIEW_MODEL], "A typed value the host, listeners and state machines read and write.";
    OPTION = 43, "Option", [NAMED], [PROPERTY_NODE], "One of the values an `enum` Property can take, by name.";
    BIND = 42, "Bind", [&[SOURCE, PROPERTY, MUL, ADD, MIN, MAX, ROUND, INTO, INDEX, DIRECTION, FORMAT, DECIMALS, SMOOTH, PAD, PAD_WITH, PAD_END, TRIM, COMMAS, TRIM_ZEROS, SCRIPT, WHEN_CHANGED]], [NODE, SHAPE, RECTANGLE, ELLIPSE, POLYGON, STAR, PATH, FILL, STROKE, LINEAR_GRADIENT, RADIAL_GRADIENT, GRADIENT_STOP, IMAGE, TEXT_NODE, NESTED_ARTBOARD, MODEL, SHADER_PAINT, CONSTRAINT, BONE, RUN, LAYOUT, JOYSTICK, MODIFIER, RANGE, TEXT_INPUT, SCRIPTED_NODE, SCRIPTED_LAYOUT], "Writes a view-model Property into `property` of the parent object every frame, or only when that changes with `whenChanged` (or `into` a nested artboard's Property).";
    IMAGE_ASSET = 50, "ImageAsset", [NAMED, SIZED, &[BYTES]], [], "An encoded image (PNG, JPEG, WebP). The host decodes it.";
    FONT_ASSET = 51, "FontAsset", [NAMED, &[BYTES, GLYPHS]], [], "A TTF or OTF font. `glyphs` keeps the file small.";
    MESH_ASSET = 52, "MeshAsset", [NAMED, &[BYTES]], [], "A 3D mesh in Zuri's packed format. Produced by `zuri import`.";
    AUDIO_ASSET = 54, "AudioAsset", [NAMED, &[BYTES]], [], "An encoded sound (WAV, MP3, OGG...). The host decodes and plays it when an Event that names it is reported; the runtime itself makes no sound.";
    START_NODE = 55, "Start", [&[INTO, VALUE, COLOR_VALUE, TEXT_VALUE, COPY]], [NESTED_ARTBOARD], "A value the nested artboard's view-model Property `into` starts with, once, when it is made (each copy of a list, as it is made: all of them, or the one `copy` says): a number, a bool, an enum's position or name, a #color or a string, in `value`. After that it is the nested artboard's own, to change; a Bind `into` writes every frame instead, and the two do not go together. A `copy` the list never makes starts nothing.";
    SCRIPT_ASSET = 56, "ScriptAsset", [NAMED, &[CODE, SIGNATURE]], [], "A Luau script (see docs/dev/scripting.md): its top level gives back a function that makes the script's `self`, on which the runtime calls `init`, then `convert` for a converter. Only in a build with scripting.";
    SCRIPT_INPUT = 57, "ScriptInput", [NAMED, &[SOURCE, VALUE, COLOR_VALUE, TEXT_VALUE]], [BIND, CONDITION, ACTION_NODE, KEY, TRANSITION, SCRIPTED_NODE, SCRIPTED_PATH_EFFECT, SCRIPTED_LAYOUT], "An input of the script of the Bind (or Condition, Action, Key, Transition, ScriptedNode, ScriptedPathEffect or ScriptedLayout) it is in: a field of the script's `self` by its `name`, set before `init`; a number, a #color (as `0xAARRGGBB`) or a string in `value`, or the view-model Property `source` names, whose changes set it again (and call the script's `update`, and convert the Bind's value afresh).";
    PLAY_NODE = 69, "Play", [NAMED, &[PLAY, SPEED]], [NESTED_ARTBOARD], "One more Animation its NestedArtboard plays, laid over what that one's own `play` plays (and the Plays before it), from its start, on a clock of its own: at its `speed`, which can be keyed, times the NestedArtboard's. A one-shot stays at its end, or at its start going back.";
    SHADER_ASSET = 53, "ShaderAsset", [NAMED, &[WGSL, GLSL, HLSL]], [], "A fragment shader.";
}

pub fn prop(key: u16) -> Option<&'static PropDef> {
    PROPS.iter().find(|p| p.key == key)
}
#[cfg(feature = "json")]
pub fn prop_by_name(name: &str) -> Option<&'static PropDef> {
    PROPS.iter().find(|p| p.name == name)
}
pub fn type_def(key: u16) -> Option<&'static TypeDef> {
    TYPES.iter().find(|t| t.key == key)
}
pub fn type_by_name(name: &str) -> Option<&'static TypeDef> {
    TYPES.iter().find(|t| t.name == name)
}

/// Default of a numeric property. O(1); used on the render path.
pub fn default(key: u16) -> f32 {
    static TABLE: OnceLock<Vec<f32>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        // As long as the largest key asks for (it was a fixed 128 until key 128 came).
        let mut t = Vec::new();
        for p in PROPS {
            if t.len() <= p.key as usize {
                t.resize(p.key as usize + 1, 0.0);
            }
            t[p.key as usize] = p.default;
        }
        t
    });
    table.get(key as usize).copied().unwrap_or(0.0)
}

/// Objects that live in the scene tree of an artboard instance.
pub fn is_scene(ty: u16) -> bool {
    (ARTBOARD..=SHADER_PAINT).contains(&ty)
        || (SCRIPTED_NODE..=SCRIPTED_LAYOUT).contains(&ty)
        || matches!(ty, CONSTRAINT | BONE | RUN | LAYOUT | JOYSTICK | MODIFIER | RANGE | TEXT_INPUT | CARET | SELECTION | PLAY_NODE)
}
/// Objects that are drawn in their own right, in sibling order (the rest paint or shape their parent).
pub fn is_drawable(ty: u16) -> bool {
    matches!(ty, NODE | SHAPE | IMAGE | TEXT_NODE | NESTED_ARTBOARD | MODEL | BONE | LAYOUT | TEXT_INPUT | SCRIPTED_NODE | SCRIPTED_LAYOUT)
}
/// Objects with x / y / rotation / scale.
pub fn has_transform(ty: u16) -> bool {
    is_drawable(ty) || is_geometry(ty)
}
pub fn is_geometry(ty: u16) -> bool {
    matches!(ty, RECTANGLE | ELLIPSE | POLYGON | STAR | PATH)
}

/// Names are resolved per class, so a State and an Animation may share a name.
/// 0 = drawable object, 1 = State, 2 = Animation, 3 = Property, 4 = Event, 5 = asset, 6 = Artboard,
/// 7 = Option or ScriptInput (nothing refers to one, so their names may be any others' too).
pub fn ref_class(ty: u16) -> u8 {
    match ty {
        STATE => 1,
        ANIMATION => 2,
        PROPERTY_NODE => 3,
        EVENT_NODE => 4,
        IMAGE_ASSET | FONT_ASSET | MESH_ASSET | SHADER_ASSET | AUDIO_ASSET | SCRIPT_ASSET => 5,
        ARTBOARD => 6,
        OPTION | SCRIPT_INPUT => 7,
        _ => 0,
    }
}
/// The class a reference property of an `owner` object must point at.
pub fn expected_class(owner: u16, prop: u16) -> u8 {
    match prop {
        TO => 1,
        ANIMATION_REF | X_ANIMATION | Y_ANIMATION => 2,
        INPUT | WITH => 3,
        SOURCE if owner == BIND || owner == SCRIPT_INPUT => 3,
        EMIT => 4,
        ASSET | SCRIPT | TEXTURE => 5,
        ARTBOARD_REF => 6,
        _ => 0,
    }
}
/// The types a reference must point at when its class alone is too wide: each `asset`
/// wants one kind of asset, a Listener hears only what the pointer can hit, and a Clip
/// needs something with an outline. Empty = anything of the class.
pub fn ref_types(owner: u16, prop: u16) -> &'static [u16] {
    match (owner, prop) {
        (IMAGE, ASSET) => &[IMAGE_ASSET],
        (TEXT_NODE | RUN, ASSET) => &[FONT_ASSET],
        (MODEL, ASSET) => &[MESH_ASSET],
        (MODEL, TEXTURE) => &[IMAGE_ASSET],
        (SHADER_PAINT, ASSET) => &[SHADER_ASSET],
        (EVENT_NODE, ASSET) => &[AUDIO_ASSET],
        (BIND | CONDITION | ACTION_NODE | KEY | TRANSITION | SCRIPTED_NODE | SCRIPTED_PATH_EFFECT | SCRIPTED_LAYOUT, SCRIPT) => &[SCRIPT_ASSET],
        (CLIP_NODE, SOURCE) | (CONDITION, FOCUSED) => &[NODE, SHAPE, TEXT_NODE, IMAGE, MODEL, BONE, LAYOUT],
        // (A Listener's NestedArtboard is an `event` Listener's only: `File::from_objects` says.)
        (CONSTRAINT, TARGET) | (LISTENER, ALIGN_TARGET) | (JOYSTICK, HANDLE_SOURCE) | (DRAW_TARGET, TARGET) | (LISTENER, TARGET) => {
            &[NODE, SHAPE, IMAGE, TEXT_NODE, NESTED_ARTBOARD, MODEL, BONE, LAYOUT]
        }
        (TEXT_NODE, FOLLOW) => &[SHAPE],
        (SKIN, TARGET) => &[BONE],
        _ => &[],
    }
}
/// Hosts play and set these by name, so a name may be used once per artboard (Artboards: once per file).
pub fn host_named(ty: u16) -> bool {
    matches!(ty, ARTBOARD | ANIMATION | STATE_MACHINE | PROPERTY_NODE | EVENT_NODE | NESTED_ARTBOARD)
}
pub const CLASS_NAMES: [&str; 8] = ["drawable object", "State", "Animation", "view-model Property", "Event", "asset", "Artboard", "Option"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_names_are_unique_and_in_range() {
        for (i, a) in PROPS.iter().enumerate() {
            assert!(a.key != 0);
            for b in &PROPS[i + 1..] {
                assert!(a.key != b.key, "{} twice", a.key);
                #[cfg(feature = "json")]
                assert!(a.name != b.name, "{} twice", a.name);
            }
        }
        for (i, a) in TYPES.iter().enumerate() {
            assert!(a.key != 0);
            for b in &TYPES[i + 1..] {
                assert!(a.key != b.key && a.name != b.name, "{} / {}", a.name, b.name);
            }
            for g in a.props {
                for k in *g {
                    assert!(prop(*k).is_some(), "{} lists unknown property {k}", a.name);
                }
            }
            for par in a.parents {
                assert!(type_def(*par).is_some());
            }
        }
        assert_eq!(p::PARENT, crate::format::PARENT);
        assert_eq!(default(p::SCALE_X), 1.0);
    }
}
