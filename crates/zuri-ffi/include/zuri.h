/*
 * Zuri runtime - C API (ABI version 3).
 *
 * One surface for every host: Unity (P/Invoke), Unreal (C++), the web (wasm exports).
 *
 * Conventions
 *  - Handles are opaque; release each with its _free function. NULL is always accepted.
 *  - Strings in:  UTF-8 pointer + byte length. No terminator needed.
 *  - Strings out: pass a buffer and its capacity. The full byte length is returned and at
 *                 most `cap` bytes are written, with no terminator. Pass cap = 0 to measure.
 *  - Failure is `false` / NULL; zuri_last_error() says why (per thread). A player build
 *    (without `json`) names only where it refused a malformed file: `zuri validate` says why.
 *  - Use a handle from one thread at a time. Different handles may be used concurrently.
 *  - Colors are 0xAARRGGBB. Pixels are RGBA8, rows top to bottom.
 *
 * Frame loop
 *      if (zuri_instance_advance(inst, dt))            // false = nothing changed, skip the draw
 *          zuri_instance_render(inst, pixels, w, h, ZURI_FIT_CONTAIN, 0, false);
 *
 * This header is checked against the Rust exports by crates/zuri-ffi/tests/abi.rs.
 */
#ifndef ZURI_H
#define ZURI_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct ZuriFile ZuriFile;
typedef struct ZuriInstance ZuriInstance;

#define ZURI_ABI_VERSION 3 /* what zuri_abi_version() returns for this header */
#define ZURI_NONE UINT32_MAX

/* How the artboard is scaled into the surface. FIT_WIDTH / FIT_HEIGHT match that side and
 * keep the aspect ratio; SCALE_DOWN is CONTAIN when the artboard is larger than the
 * surface and its own size otherwise. */
enum { ZURI_FIT_CONTAIN = 0, ZURI_FIT_COVER = 1, ZURI_FIT_FILL = 2, ZURI_FIT_NONE = 3, ZURI_FIT_WIDTH = 4, ZURI_FIT_HEIGHT = 5, ZURI_FIT_SCALE_DOWN = 6 };
/* Where the artboard sits in the room left over (or which part shows when it overflows).
 * OR one into the `fit` argument: ZURI_FIT_COVER | ZURI_ALIGN_TOP_LEFT. Default: center.
 * A fit or alignment this runtime does not know is treated as CONTAIN / CENTER. */
enum {
    ZURI_ALIGN_CENTER = 0 << 8, ZURI_ALIGN_TOP_LEFT = 1 << 8, ZURI_ALIGN_TOP_CENTER = 2 << 8, ZURI_ALIGN_TOP_RIGHT = 3 << 8,
    ZURI_ALIGN_CENTER_LEFT = 4 << 8, ZURI_ALIGN_CENTER_RIGHT = 5 << 8,
    ZURI_ALIGN_BOTTOM_LEFT = 6 << 8, ZURI_ALIGN_BOTTOM_CENTER = 7 << 8, ZURI_ALIGN_BOTTOM_RIGHT = 8 << 8
};
enum { ZURI_POINTER_MOVE = 0, ZURI_POINTER_DOWN = 1, ZURI_POINTER_UP = 2, ZURI_POINTER_EXIT = 3 };
enum { ZURI_NUMBER = 0, ZURI_BOOL = 1, ZURI_TRIGGER = 2, ZURI_COLOR = 3, ZURI_STRING = 4, ZURI_ENUM = 5 };
enum { ZURI_SHADER_WGSL = 0, ZURI_SHADER_GLSL = 1, ZURI_SHADER_HLSL = 2 };

/* A shader paint the host should draw (see zuri_instance_shader_request). */
typedef struct ZuriShaderRequest {
    uint32_t paint;     /* pass back to zuri_instance_set_shader_texture */
    uint32_t asset;     /* shader asset id, for zuri_file_shader_source */
    uint32_t width;     /* pixels */
    uint32_t height;
    float params[4];    /* the paint's p0..p3 */
    float time;         /* seconds since the instance started */
} ZuriShaderRequest;

/* A 3D Model the host draws on the GPU (see zuri_instance_set_models_drawn). */
typedef struct ZuriModelRequest {
    uint32_t key;       /* the recorded frame's image of no pixels has key + 1 as its third word */
    uint32_t width;     /* its texture: twice the model's box, supersampled as the CPU draws it */
    uint32_t height;
    uint32_t texture;   /* the image asset it is painted with (zuri_file_image_pixels), or UINT32_MAX */
    uint32_t corners;   /* how many corners zuri_instance_model_corners gives, 12 floats each */
} ZuriModelRequest;

/* ---- memory, version, errors ---- */
uint32_t zuri_abi_version(void);
uint8_t *zuri_alloc(size_t len);              /* zeroed, 8-byte aligned */
void zuri_free(uint8_t *ptr, size_t len);     /* len must be the length it was allocated with */
size_t zuri_last_error(char *buf, size_t cap);

/* ---- files ---- */
ZuriFile *zuri_file_load(const uint8_t *bytes, size_t len);
void zuri_file_free(ZuriFile *file);
uint32_t zuri_file_artboard_count(const ZuriFile *file);
size_t zuri_file_artboard_name(const ZuriFile *file, uint32_t index, char *buf, size_t cap);

/* Images are decoded by the host: read the encoded bytes, hand back RGBA8 (straight alpha).
 * Files may embed any format; PNG and JPEG are the ones every host can decode. An image
 * that is never supplied simply does not draw. zuri_file_image_bytes returns a pointer owned
 * by the file, or NULL with *out_len = 0 when `id` is not an image asset or has no bytes. */
uint32_t zuri_file_image_count(const ZuriFile *file);
uint32_t zuri_file_image_id(const ZuriFile *file, uint32_t index);
const uint8_t *zuri_file_image_bytes(const ZuriFile *file, uint32_t id, size_t *out_len);
bool zuri_file_set_image(const ZuriFile *file, uint32_t id, uint32_t width, uint32_t height, const uint8_t *rgba);

/* Which of a file's scripts may run (docs/dev/scripting.md, "Safety"): none, those from
 * source (the default), or only those signed (`zuri sign`) by a key the host trusts, given
 * as the 32 bytes of its public key (`zuri keygen` prints it as hex). For the instances made
 * after, and the scripts not yet run in those made before; a build without scripting runs
 * none whatever. set_scripts is false for another number, trust_script_key for NULL. */
#define ZURI_SCRIPTS_OFF 0u
#define ZURI_SCRIPTS_SOURCE 1u
#define ZURI_SCRIPTS_SIGNED 2u
bool zuri_file_set_scripts(const ZuriFile *file, uint32_t scripts);
bool zuri_file_trust_script_key(const ZuriFile *file, const uint8_t *key);
/* How long one call of a script may run (ms; 200 unless said), how long an instance's
 * scripts and those of all nested in it may run in one frame (ms; 0, the default, for no such limit: a call past it
 * waits for the next frame, its Bind keeping its value), and how many megabytes all the
 * file's instances' scripts may hold (64 unless said; each instance's 16 at most, nested ones
 * counted each). False,
 * changing nothing, for a call limit or a memory of 0. */
bool zuri_file_set_script_limits(const ZuriFile *file, uint32_t call_ms, uint32_t frame_ms, uint32_t memory_mb);

/* Sounds: the host plays them, the runtime makes none. Encoded bytes, as for images. */
uint32_t zuri_file_sound_count(const ZuriFile *file);
uint32_t zuri_file_sound_id(const ZuriFile *file, uint32_t index);
const uint8_t *zuri_file_sound_bytes(const ZuriFile *file, uint32_t id, size_t *out_len);
/* A FLAC sound of the file, decoded, for a host that has no decoder of it (Unity's libraries are
 * built with the `flac` feature; the web's and Unreal's are not: a browser and Unreal's importer
 * decode it): its samples, the
 * channels of each frame one after another, from -1 to 1, into out (up to cap; NULL to ask how
 * many), its rate in *out_rate and channels in *out_channels (either may be NULL). Returns the
 * number of samples: 0 for a sound that is no FLAC or does not decode. */
size_t zuri_file_sound_flac(const ZuriFile *file, uint32_t id, float *out, size_t cap, uint32_t *out_rate, uint32_t *out_channels);

/* Shader assets: how many, and the id of each (UINT32_MAX past the last), for an engine that
 * makes a shader of each as the file is imported. Not in a build without the stream (the lite wasm). */
uint32_t zuri_file_shader_count(const ZuriFile *file);
uint32_t zuri_file_shader_id(const ZuriFile *file, uint32_t index);
size_t zuri_file_shader_source(const ZuriFile *file, uint32_t asset, uint32_t language, char *buf, size_t cap);

/* ---- instances ---- */
ZuriInstance *zuri_instance_new(const ZuriFile *file, uint32_t artboard);
void zuri_instance_free(ZuriInstance *inst);
float zuri_instance_width(const ZuriInstance *inst);
float zuri_instance_height(const ZuriInstance *inst);

uint32_t zuri_instance_animation_count(const ZuriInstance *inst);
size_t zuri_instance_animation_name(const ZuriInstance *inst, uint32_t index, char *buf, size_t cap);
uint32_t zuri_instance_state_machine_count(const ZuriInstance *inst);
size_t zuri_instance_state_machine_name(const ZuriInstance *inst, uint32_t index, char *buf, size_t cap);
bool zuri_instance_play_animation(ZuriInstance *inst, uint32_t index);
bool zuri_instance_play_state_machine(ZuriInstance *inst, uint32_t index);
void zuri_instance_autoplay(ZuriInstance *inst);
/* Jump the animation started with play_animation to `seconds` on its timeline; the next
 * advance (0 is fine) shows it. Nested artboards restart and run to the same time.
 * False when no animation is playing directly. */
bool zuri_instance_seek(ZuriInstance *inst, float seconds);
/* The State object each layer of the playing state machine is in (ZURI_NONE if none). */
uint32_t zuri_instance_layer_count(const ZuriInstance *inst);
uint32_t zuri_instance_layer_state(const ZuriInstance *inst, uint32_t layer);
bool zuri_instance_advance(ZuriInstance *inst, float dt);

/* ---- view model (data binding) ----
 * Booleans are numbers (0 = false, 1 = true): use set_number / get_number for them.
 * An enum is one of its Options: set_number / get_number work with the Option's position
 * (from 0), set_string / get_string with its name; zuri_instance_property_option_* list them.
 * Accessors are type-checked: set_number on a color property fails, and so on.
 * A name can be a path into a nested artboard: "card/title" is the property `title` of
 * the artboard nested under the name `card`, "card/badge/count" two levels down. Where
 * the nested artboard is a list (it has a `count`), a number says which copy, from 0:
 * "rows/2/title"; a list whose `count` is bound to a property has its new length when
 * zuri_instance_set_number returns. A nested property that
 * the artboard around it binds `into` (or gives a copy's place in its list) is written from
 * there on every advance: its setters return false, as for a property that is not there,
 * and the outer property is the one to set. A trigger so bound can still be fired.
 * zuri_instance_property_count / _name / _type list the properties of an artboard, by
 * its path, with the type of each: "" is the instance's own, "card" the one nested under
 * that name, "rows" what every copy of a list has, "rows/2" its third copy. What a list's
 * copies have is told from the file, whatever copies it has just now: an empty list's
 * rows can be listed, and zuri_instance_property_option_* answers for their enums. With a
 * copy's number a path lists that copy, and nothing where it is not there.
 * zuri_instance_property_type_of asks the other question, whether there is such a
 * property to read and to write: ZURI_NONE where there is none, which in a list is where
 * the copy is not there ("rows/title" is the first copy's). So it tells an empty string
 * from a missing one, for which zuri_instance_get_string returns 0 alike. */
uint32_t zuri_instance_property_count(const ZuriInstance *inst, const char *artboard, size_t artboard_len);
size_t zuri_instance_property_name(const ZuriInstance *inst, const char *artboard, size_t artboard_len, uint32_t index, char *buf, size_t cap);
/* The type of property `index` of that artboard; ZURI_NONE if there is none. */
uint32_t zuri_instance_property_type(const ZuriInstance *inst, const char *artboard, size_t artboard_len, uint32_t index);
/* The type of the property a name or path refers to; ZURI_NONE if there is none. */
uint32_t zuri_instance_property_type_of(const ZuriInstance *inst, const char *name, size_t name_len);
/* The Options of the enum property a name or path refers to; none for the other types. */
uint32_t zuri_instance_property_option_count(const ZuriInstance *inst, const char *name, size_t name_len);
size_t zuri_instance_property_option_name(const ZuriInstance *inst, const char *name, size_t name_len, uint32_t option, char *buf, size_t cap);
bool zuri_instance_set_number(ZuriInstance *inst, const char *name, size_t name_len, float value);
bool zuri_instance_get_number(const ZuriInstance *inst, const char *name, size_t name_len, float *out);
bool zuri_instance_set_color(ZuriInstance *inst, const char *name, size_t name_len, uint32_t argb);
bool zuri_instance_get_color(const ZuriInstance *inst, const char *name, size_t name_len, uint32_t *out);
bool zuri_instance_set_string(ZuriInstance *inst, const char *name, size_t name_len, const char *value, size_t value_len);
size_t zuri_instance_get_string(const ZuriInstance *inst, const char *name, size_t name_len, char *buf, size_t cap);
bool zuri_instance_fire(ZuriInstance *inst, const char *name, size_t name_len);

/* ---- input and events ---- */
/* A pointer event at a pixel of the last render: kind 0 move, 1 down, 2 up, 3 the pointer
 * left the surface. A press that moves a Layout that scrolls is a scroll: until it is let
 * go the scene's Listeners hear only that the pointer has left. Report an up or a leaving
 * for every down: until then the press is open and the Layouts it holds follow every move.
 *
 * `pointer` is the host's number for the pointer and `button` the button that went down or
 * up (0 is the primary one; a finger has only that): a host with one pointer and one button
 * passes 0 for both, a host with several passes every event on. The scene has one pointer
 * and one button, and the runtime keeps to them: a press begins when a primary button goes
 * down and ends when it goes up or its pointer leaves; what another button does is not the
 * scene's, nor is another pointer while a press is open, nor one that came down beside the
 * press until it is let go or leaves (or presses again once the press is over). Returns
 * whether the event was the scene's. */
bool zuri_instance_pointer(ZuriInstance *inst, uint32_t kind, float x, float y, uint32_t pointer, uint32_t button);
/* How far, in pixels of the last render, a press may go along a Layout that scrolls before
 * the Layout goes with it and the press is a scroll, no longer a tap. 8 until set. The
 * host knows the pointer and the screen: give a finger more than a mouse, and a dense
 * screen more pixels (the web player gives a mouse 4 CSS pixels and any other pointer 10,
 * times the canvas's pixels per CSS pixel). A negative number, an infinite one or NaN is
 * not taken. */
void zuri_instance_set_drag_threshold(ZuriInstance *inst, float pixels);
/* The wheel was turned, or two fingers went over a trackpad, with the pointer at (x, y):
 * dx and dy are how far to scroll, in pixels of the last render, down and to the right
 * being further into the content. The innermost Layout there that scrolls along it and
 * has further to go that way goes by it; one around it has what is across. True when a
 * Layout moved: where none did, let what is around the scene scroll. The host turns its
 * own wheel into pixels (a notch, a line, a page). */
bool zuri_instance_wheel(ZuriInstance *inst, float x, float y, float dx, float dy);
/* Whether the wheel could ever scroll something: the scene has a Layout whose `scroll`
 * is set, bound or keyed, in its artboard or in one nested in it. Where it has none the
 * host need not take the wheel at all (a web page then keeps its own scrolling free of a
 * handler). */
bool zuri_instance_can_scroll(const ZuriInstance *inst);
/* A key went down or up, for the scene's keyDown / keyUp Listeners. `key` is the key's name
 * as the web's KeyboardEvent.key gives it: "Enter", "Escape", "Tab", "ArrowLeft", " " (space),
 * or the character typed ("a", "A", "1"). Returns true when a Listener reacted, or a TextInput
 * that has the focus took it. */
bool zuri_instance_key(ZuriInstance *inst, const char *key, size_t key_len, bool down);
/* Text input (a TextInput with a Focus; these four only in builds with text, not the web's
 * lite one, which has no TextInput; edit_key with them). typing: one has the focus, so what is typed is its
 * (and a keyboard on the screen shows). type_text: text typed or pasted (UTF-8) in place of
 * what is selected there; false where none has the focus or none of it fits. selected_text:
 * what is selected there, for a copy, into buf: its length (0 for none, or where it is
 * obscured). */
bool zuri_instance_typing(const ZuriInstance *inst);
/* edit_key: a key's press for that TextInput alone, with the keys held (mods as Rive's
 * KeyModifiers: shift 1, ctrl 2, alt 4, meta 8; system the one that is the system's: meta 8 on
 * Apple's systems, ctrl 2 elsewhere): true where it took it. The Listeners are not told: send a
 * key it did not take with zuri_instance_key (Tab with focus_next), as with no TextInput. */
bool zuri_instance_edit_key(ZuriInstance *inst, const char *key, size_t key_len, uint8_t mods, uint8_t system);
bool zuri_instance_type_text(ZuriInstance *inst, const char *text, size_t text_len);
size_t zuri_instance_selected_text(ZuriInstance *inst, char *buf, size_t cap);
/* Where the caret of the TextInput that has the focus is on the surface, as last drawn (before a
 * frame is drawn, in the artboard's units): its top's x and y and its height, in the surface's
 * pixels (where a host puts an input method's window). False where none has the focus, or it is
 * not shown; any of the three may be NULL. */
bool zuri_instance_caret(ZuriInstance *inst, float *out_x, float *out_y, float *out_height);
/* Gamepads, for the scene's `gamepad` Listeners (heard from the focus outwards, as Rive's).
 * gamepad_connected: one came, by the host's number for it (id), whether it is laid out as the
 * standard gamepad (W3C's), its buttons' values (0 to 1) and axes' (-1 to 1). gamepad_update:
 * count changes, each an axis or a button (axis[i]), which (index[i]) and its value now
 * (value[i]); all are taken in, then each is heard; true where a `gamepad` Listener hears one
 * of those buttons (down or up) or axes (as zuri_instance_key's), false too where the gamepad never came or a change names what it
 * has not (none is taken). Send changes only: a button at half or more is
 * a press each time (Rive's). gamepad_disconnected: it went. */
void zuri_instance_gamepad_connected(ZuriInstance *inst, int32_t id, bool standard, const float *buttons, size_t button_count, const float *axes, size_t axis_count);
bool zuri_instance_gamepad_update(ZuriInstance *inst, int32_t id, const bool *axis, const uint32_t *index, const float *value, size_t count);
void zuri_instance_gamepad_disconnected(ZuriInstance *inst, int32_t id);
/* The keyboard's focus (objects with a Focus). focus_next is Tab (back: Shift-Tab): true
 * while the focus is in the scene after it (a `stop` edge may keep it), false where it left
 * the scene (nothing has focus), and the host moves its own focus on. focus gives it to the object named (NULL: off
 * everything); false where none can have it. focused writes the name of what has it into buf
 * and returns its length: 0 for nothing, or for one without a name. */
bool zuri_instance_focus_next(ZuriInstance *inst, bool back);
/* An arrow key: the focus goes to the nearest object Tab stops at the way (dx, dy) points
 * on the screen (y down; with nothing focused, the first). False where none is that way. */
bool zuri_instance_focus_toward(ZuriInstance *inst, float dx, float dy);
bool zuri_instance_focus(ZuriInstance *inst, const char *name, size_t name_len);
size_t zuri_instance_focused(const ZuriInstance *inst, char *buf, size_t cap);
/* The events poll_events can report: the artboard's own and those of artboards nested in it. */
uint32_t zuri_instance_declared_event_count(const ZuriInstance *inst);
size_t zuri_instance_declared_event_name(const ZuriInstance *inst, uint32_t index, char *buf, size_t cap);
/* poll_events moves the events fired since the last poll into a list read by event_name. */
uint32_t zuri_instance_poll_events(ZuriInstance *inst);
size_t zuri_instance_event_name(const ZuriInstance *inst, uint32_t index, char *buf, size_t cap);
/* Which nested artboard reported the index-th polled event, as a path the view-model
 * functions take, always with the copy's number: "rows/2" is the third copy of the list
 * `rows`, "card/0/badge/0" one further down; its length is returned, 0 for the instance's
 * own artboard. What a row reports can so be answered in that row: set "rows/2/title"; a
 * path may begin with "/", so the path, "/" and a name is right for the instance's own
 * too. A NestedArtboard without a name has no path: what it reports counts as the
 * artboard's own that it is nested in. */
size_t zuri_instance_event_from(const ZuriInstance *inst, uint32_t index, char *buf, size_t cap);
/* poll_script_messages moves what the instance's scripts said since the last poll (an
 * error, a call past its time limit, what one printed) into a list read by script_message.
 * A build without scripting has none: 0. */
uint32_t zuri_instance_poll_script_messages(ZuriInstance *inst);
size_t zuri_instance_script_message(const ZuriInstance *inst, uint32_t index, char *buf, size_t cap);
/* The audio asset the index-th polled event plays, and how loud (0..1) in *out_volume
 * (which may be NULL). UINT32_MAX when the event has no sound. */
uint32_t zuri_instance_event_sound(const ZuriInstance *inst, uint32_t index, float *out_volume);
/* How the index-th polled event plays its sound: how fast in *out_pitch (may be NULL; 0.25 to
 * 4, which raises the pitch as much), and bits: 1 over and over (until an event stops it), 2
 * it stops that sound wherever it plays (each time it was started) instead of starting it. */
uint8_t zuri_instance_event_sound_how(const ZuriInstance *inst, uint32_t index, float *out_pitch);
/* The address the index-th polled event asks the host to open (its length is returned, as
 * for a name: 0 when the event has none), and in *out_target (which may be NULL) where a
 * browser opens it: 0 a new tab, 1 the same one, 2 the frame around, 3 the whole window.
 * The runtime opens nothing: a host does, where it was told it may, and should open only
 * what it would let a file open (the web player: http and https). */
size_t zuri_instance_event_url(const ZuriInstance *inst, uint32_t index, char *buf, size_t cap, uint32_t *out_target);

/* ---- rendering ---- */
bool zuri_instance_render(ZuriInstance *inst, uint8_t *rgba, uint32_t width, uint32_t height, uint32_t fit, uint32_t background, bool premultiplied);
bool zuri_instance_render_view(ZuriInstance *inst, uint8_t *rgba, uint32_t width, uint32_t height, const float *view, uint32_t background, bool premultiplied);

/* Record a frame of width by height, fit as zuri_instance_render's, as a stream of rows and
 * paints for a compositor of the host's (its bytes: raster::Stream::encode in zuri-core).
 * Gives the bytes and their length in *len; they are the instance's until it records again
 * or is freed. NULL for a NULL instance or len, or a size of 0 or over 16384. A build without
 * the stream (the lite wasm) has no such function. */
const uint8_t *zuri_instance_record(ZuriInstance *inst, uint32_t width, uint32_t height, uint32_t fit, size_t *len);

uint32_t zuri_instance_shader_request_count(const ZuriInstance *inst);
bool zuri_instance_shader_request(const ZuriInstance *inst, uint32_t index, ZuriShaderRequest *out);
/* A scene with shader paints keeps asking for frames only once the host has supplied a
 * shader texture; hosts that never do get the paint's fallback color and normal settling. */
bool zuri_instance_set_shader_texture(ZuriInstance *inst, uint32_t paint, uint32_t width, uint32_t height, const uint8_t *rgba);
/* A shader paint the host draws itself on the GPU, width by height (as its request asked),
 * in place of handing its pixels back: a recorded frame has it as an image of no pixels, of
 * that paint (zuri_instance_record); a render paints the paint's own color. False for a NULL instance or a
 * size of 0. Not in a build without the stream (the lite wasm). */
bool zuri_instance_set_shader_drawn(ZuriInstance *inst, uint32_t paint, uint32_t width, uint32_t height);
/* 3D Models drawn on the GPU by the host's compositor: a recorded frame has each as an image of
 * no pixels (its third word a request's key + 1, as a shader paint's) and a request of its
 * triangles, three RGBA texels a corner (clip position, x and y across its box, 1 at the top, w
 * its depth; lit color, straight; texture coordinates), drawn into a texture of the request's
 * size with a depth buffer, premultiplied, painted with its texture's pixels (decoded, mixed from
 * the four nearest, repeating) times the color. `most`: the largest texture side the host's GPU
 * makes (0: models drawn on the CPU); one whose texture, its corners' texture (1024 texels a
 * row), or its picture would pass it is drawn on the CPU, in the stream as pixels. A render
 * draws them on the CPU either way, and leaves the record's requests and corners as they were.
 * Not in a build without the stream (the lite wasm). */
bool zuri_instance_set_models_drawn(ZuriInstance *inst, uint32_t most);
uint32_t zuri_instance_model_request_count(const ZuriInstance *inst);
bool zuri_instance_model_request(const ZuriInstance *inst, uint32_t index, ZuriModelRequest *out);
const float *zuri_instance_model_corners(const ZuriInstance *inst, uint32_t index);
/* A decoded image's pixels (premultiplied RGBA8), as zuri_file_set_image gave them: the file's
 * until that image is set again; NULL for one not decoded. */
const uint8_t *zuri_file_image_pixels(const ZuriFile *file, uint32_t id, uint32_t *out_width, uint32_t *out_height);

/* ---- editor helpers ---- */
uint32_t zuri_instance_hit_test(const ZuriInstance *inst, float x, float y);
bool zuri_instance_bounds(const ZuriInstance *inst, uint32_t object, float *out);
bool zuri_instance_world_matrix(const ZuriInstance *inst, uint32_t object, float *out);
/* The value an object currently draws with (after animation and binds) for a schema
 * property key: numbers, booleans and enums as float; colors as 0xAARRGGBB. */
bool zuri_instance_get_property(const ZuriInstance *inst, uint32_t object, uint32_t key, float *out);
bool zuri_instance_get_property_color(const ZuriInstance *inst, uint32_t object, uint32_t key, uint32_t *out);

/* ---- authoring: exported only by builds with the "json" feature (the editor and CLI).
 * Define ZURI_JSON before including this header to declare them. ---- */
#ifdef ZURI_JSON
uint8_t *zuri_json_to_zur(const char *json, size_t len, size_t *out_len);
uint8_t *zuri_zur_to_json(const uint8_t *bytes, size_t len, size_t *out_len);
uint8_t *zuri_schema_json(size_t *out_len);
#endif

#ifdef __cplusplus
}
#endif

#endif /* ZURI_H */
