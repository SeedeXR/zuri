//! Zuri's C ABI. One surface for every host: Unity (P/Invoke), Unreal (C++), the web
//! (raw wasm exports) and anything else that can call C.
//!
//! Conventions (also documented in `include/zuri.h`, which a test keeps in sync):
//! - Handles are opaque pointers; free each with its `_free`. NULL is always accepted.
//! - Strings in are UTF-8 pointer + byte length (no terminator needed).
//! - Strings out: pass a buffer and its capacity; the full byte length is returned and at
//!   most `cap` bytes are written (no terminator). Call with `cap = 0` to measure.
//! - Functions return `false` / NULL on failure; `zuri_last_error` explains why.
//! - A handle must be used from one thread at a time. Panics never cross the boundary.

#![allow(clippy::missing_safety_doc)]

use std::cell::RefCell;
use std::sync::Arc;
use zuri_core::geom::Mat;
use zuri_core::schema::{p, t};
use zuri_core::{raster, File, Fit, Instance, Pointer, Raster};

pub struct ZuriFile(Arc<File>);

pub struct ZuriInstance {
    inst: Instance,
    raster: Raster,
    /// The events of the last poll, each with the path of the nested artboard that reported it.
    events: Vec<(u32, String)>,
    /// What the scripts said, as of the last poll (none in a build without scripting).
    said: Vec<String>,
    /// The last frame recorded (`zuri_instance_record`), and its bytes.
    #[cfg(feature = "stream")]
    stream: (raster::Stream, Vec<u8>),
}

/// `ZuriShaderRequest` in zuri.h; the core struct is `#[repr(C)]` with that layout.
pub use zuri_core::instance::ShaderRequest as ZuriShaderRequest;

thread_local! {
    static LAST_ERROR: RefCell<String> = const { RefCell::new(String::new()) };
}

fn fail<T>(msg: impl ToString, value: T) -> T {
    LAST_ERROR.with(|e| *e.borrow_mut() = msg.to_string());
    value
}

/// Pass `ok` through, recording `why` when it is false, so `zuri_last_error` always
/// describes the call that just failed.
fn or_fail(ok: bool, why: impl FnOnce() -> String) -> bool {
    if !ok {
        fail(why(), false);
    }
    ok
}

/// Run `f`, turning a panic into `default` so unwinding never reaches foreign frames.
fn guard<T>(default: T, f: impl FnOnce() -> T) -> T {
    #[cfg(panic = "unwind")]
    {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
            Ok(v) => v,
            Err(_) => fail("internal error: the runtime panicked", default),
        }
    }
    #[cfg(not(panic = "unwind"))]
    {
        let _ = &default;
        f()
    }
}

/// `len` of what `ptr` points at (none for NULL).
unsafe fn bytes_in<'a, T>(ptr: *const T, len: usize) -> &'a [T] {
    if ptr.is_null() || len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(ptr, len)
    }
}
unsafe fn str_in<'a>(ptr: *const u8, len: usize) -> &'a str {
    std::str::from_utf8(bytes_in(ptr, len)).unwrap_or("")
}
unsafe fn str_out(s: &str, buf: *mut u8, cap: usize) -> usize {
    if !buf.is_null() {
        let n = s.len().min(cap);
        std::ptr::copy_nonoverlapping(s.as_ptr(), buf, n);
    }
    s.len()
}
/// Write `v` through `out`. False when there is no value or `out` is NULL.
unsafe fn put<T>(v: Option<T>, out: *mut T) -> bool {
    match v {
        Some(v) if !out.is_null() => {
            out.write(v);
            true
        }
        _ => false,
    }
}
/// Hand a buffer to the caller; it is released with `zuri_free(ptr, len)`.
#[cfg(feature = "json")]
unsafe fn give(bytes: Vec<u8>, out_len: *mut usize) -> *mut u8 {
    let ptr = zuri_alloc(bytes.len());
    if ptr.is_null() {
        return fail("out of memory", ptr);
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
    if !out_len.is_null() {
        *out_len = bytes.len();
    }
    ptr
}

/// Every buffer crossing the ABI is 8-byte aligned, so hosts can view it as floats or ints.
fn layout(len: usize) -> Option<std::alloc::Layout> {
    std::alloc::Layout::from_size_align(len.max(1), 8).ok()
}

// ---- memory, version, errors ---------------------------------------------------------

#[no_mangle]
pub extern "C" fn zuri_abi_version() -> u32 {
    3
}

#[no_mangle]
pub extern "C" fn zuri_alloc(len: usize) -> *mut u8 {
    match layout(len) {
        Some(l) => unsafe { std::alloc::alloc_zeroed(l) },
        None => std::ptr::null_mut(),
    }
}

#[no_mangle]
pub unsafe extern "C" fn zuri_free(ptr: *mut u8, len: usize) {
    if let (false, Some(l)) = (ptr.is_null(), layout(len)) {
        std::alloc::dealloc(ptr, l);
    }
}

#[no_mangle]
pub unsafe extern "C" fn zuri_last_error(buf: *mut u8, cap: usize) -> usize {
    LAST_ERROR.with(|e| str_out(&e.borrow(), buf, cap))
}

// ---- files -------------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn zuri_file_load(bytes: *const u8, len: usize) -> *mut ZuriFile {
    guard(std::ptr::null_mut(), || match File::load(bytes_in(bytes, len)) {
        Ok(f) => Box::into_raw(Box::new(ZuriFile(f))),
        Err(e) => fail(e, std::ptr::null_mut()),
    })
}

#[no_mangle]
pub unsafe extern "C" fn zuri_file_free(file: *mut ZuriFile) {
    if !file.is_null() {
        drop(Box::from_raw(file));
    }
}

#[no_mangle]
pub unsafe extern "C" fn zuri_file_artboard_count(file: *const ZuriFile) -> u32 {
    file.as_ref().map_or(0, |f| f.0.artboards.len() as u32)
}

#[no_mangle]
pub unsafe extern "C" fn zuri_file_artboard_name(file: *const ZuriFile, index: u32, buf: *mut u8, cap: usize) -> usize {
    match file.as_ref().and_then(|f| f.0.artboards.get(index as usize)) {
        Some(a) => str_out(&a.name, buf, cap),
        None => 0,
    }
}

/// Number of image assets. The host decodes each and returns pixels with `zuri_file_set_image`.
#[no_mangle]
pub unsafe extern "C" fn zuri_file_image_count(file: *const ZuriFile) -> u32 {
    file.as_ref().map_or(0, |f| f.0.roots_of(t::IMAGE_ASSET).len() as u32)
}

/// Id of the `index`-th image asset, or `UINT32_MAX`.
#[no_mangle]
pub unsafe extern "C" fn zuri_file_image_id(file: *const ZuriFile, index: u32) -> u32 {
    file.as_ref().and_then(|f| f.0.roots_of(t::IMAGE_ASSET).get(index as usize).copied()).unwrap_or(u32::MAX)
}

/// Encoded bytes (PNG / JPEG / WebP) of an image asset. The pointer is owned by the file.
/// NULL with `*out_len = 0` when `id` is not an image asset or it carries no bytes.
#[no_mangle]
pub unsafe extern "C" fn zuri_file_image_bytes(file: *const ZuriFile, id: u32, out_len: *mut usize) -> *const u8 {
    asset_bytes(file, id, t::IMAGE_ASSET, out_len)
}

/// How many audio assets the file has, the id of the `index`-th (or `UINT32_MAX`), and
/// the encoded bytes of one, as for images.
#[no_mangle]
pub unsafe extern "C" fn zuri_file_sound_count(file: *const ZuriFile) -> u32 {
    file.as_ref().map_or(0, |f| f.0.roots_of(t::AUDIO_ASSET).len() as u32)
}
#[no_mangle]
pub unsafe extern "C" fn zuri_file_sound_id(file: *const ZuriFile, index: u32) -> u32 {
    file.as_ref().and_then(|f| f.0.roots_of(t::AUDIO_ASSET).get(index as usize).copied()).unwrap_or(u32::MAX)
}
#[no_mangle]
pub unsafe extern "C" fn zuri_file_sound_bytes(file: *const ZuriFile, id: u32, out_len: *mut usize) -> *const u8 {
    asset_bytes(file, id, t::AUDIO_ASSET, out_len)
}

/// The FLAC sound `id` of the file, decoded: its samples, the channels of each frame one after
/// another, from -1 to 1, written to `out` (up to `cap` of them; NULL to ask how many), its
/// sample rate in `*out_rate` and channels in `*out_channels` (either may be NULL). Returns how
/// many samples it has: 0 for a sound that is no FLAC, or that does not decode.
#[cfg(feature = "flac")]
#[no_mangle]
pub unsafe extern "C" fn zuri_file_sound_flac(file: *const ZuriFile, id: u32, out: *mut f32, cap: usize, out_rate: *mut u32, out_channels: *mut u32) -> usize {
    guard(0, || {
        let mut len = 0;
        let bytes = asset_bytes(file, id, t::AUDIO_ASSET, &mut len);
        let Ok(mut reader) = claxon::FlacReader::new(bytes_in(bytes, len)) else { return 0 };
        let info = reader.streaminfo();
        if !out_rate.is_null() {
            *out_rate = info.sample_rate;
        }
        if !out_channels.is_null() {
            *out_channels = info.channels;
        }
        // (Asked how many, where its header says: nothing decoded. FLAC packs silence to about a
        // four-thousandth: a header that claims more than that is counted.)
        let most = (len as u64).saturating_mul(4096);
        if let Some(n) = info.samples.map(|frames| frames.saturating_mul(u64::from(info.channels))).filter(|n| out.is_null() && *n <= most) {
            return usize::try_from(n).unwrap_or(0);
        }
        // (Each is a whole number of its bits: a sample of 16 bits is over 32768.)
        let (scale, mut n) = (1.0 / (1u64 << (info.bits_per_sample - 1)) as f32, 0);
        let out = if out.is_null() { &mut [][..] } else { std::slice::from_raw_parts_mut(out, cap) };
        for sample in reader.samples() {
            let Ok(sample) = sample else { return 0 };
            if let Some(to) = out.get_mut(n) {
                *to = sample as f32 * scale;
            }
            n += 1;
        }
        n
    })
}

unsafe fn asset_bytes(file: *const ZuriFile, id: u32, ty: u16, out_len: *mut usize) -> *const u8 {
    let bytes = file.as_ref().and_then(|f| f.0.objects.get(id as usize)).filter(|o| o.type_key == ty).and_then(|o| o.bytes(p::BYTES)).unwrap_or(&[]);
    if !out_len.is_null() {
        *out_len = bytes.len();
    }
    if bytes.is_empty() {
        std::ptr::null()
    } else {
        bytes.as_ptr()
    }
}

/// Which of the file's scripts may run (`ZURI_SCRIPTS_*`): none, those from source (the
/// default), or only those signed by a key the host trusts. False for another number.
#[no_mangle]
pub unsafe extern "C" fn zuri_file_set_scripts(file: *const ZuriFile, scripts: u32) -> bool {
    file.as_ref().is_some_and(|f| f.0.set_scripts(scripts))
}

/// How long one call of a script may run (ms), how long an instance's scripts may run in
/// all in one frame (ms; 0 for no such limit), and how many megabytes all the file's
/// instances' scripts may hold. False, changing nothing, for a call limit or a memory of 0.
#[no_mangle]
pub unsafe extern "C" fn zuri_file_set_script_limits(file: *const ZuriFile, call_ms: u32, frame_ms: u32, memory_mb: u32) -> bool {
    file.as_ref().is_some_and(|f| f.0.set_script_limits(call_ms, frame_ms, memory_mb))
}

/// A public key (Ed25519, 32 bytes at `key`) whose signatures the host trusts. False where
/// `file` or `key` is NULL.
#[no_mangle]
pub unsafe extern "C" fn zuri_file_trust_script_key(file: *const ZuriFile, key: *const u8) -> bool {
    let Some(f) = file.as_ref().filter(|_| !key.is_null()) else { return false };
    f.0.trust_script_key(key.cast::<[u8; 32]>().read_unaligned());
    true
}

/// Supply decoded pixels (straight-alpha RGBA8, `width * height * 4` bytes) for an image asset.
#[no_mangle]
pub unsafe extern "C" fn zuri_file_set_image(file: *const ZuriFile, id: u32, width: u32, height: u32, rgba: *const u8) -> bool {
    guard(false, || {
        let Some(f) = file.as_ref() else { return fail("file is NULL", false) };
        let len = (width as usize).saturating_mul(height as usize).saturating_mul(4);
        if rgba.is_null() {
            return fail("rgba is NULL", false);
        }
        match f.0.set_image(id, width, height, bytes_in(rgba, len)) {
            Ok(()) => true,
            Err(e) => fail(e, false),
        }
    })
}

/// Number of shader assets (an engine makes a shader of each as the file is imported). Not in a
/// build without the stream (the lite wasm).
#[cfg(feature = "stream")]
#[no_mangle]
pub unsafe extern "C" fn zuri_file_shader_count(file: *const ZuriFile) -> u32 {
    file.as_ref().map_or(0, |f| f.0.roots_of(t::SHADER_ASSET).len() as u32)
}

/// Id of the `index`-th shader asset (as a request's `asset`), or `UINT32_MAX`.
#[cfg(feature = "stream")]
#[no_mangle]
pub unsafe extern "C" fn zuri_file_shader_id(file: *const ZuriFile, index: u32) -> u32 {
    file.as_ref().and_then(|f| f.0.roots_of(t::SHADER_ASSET).get(index as usize).copied()).unwrap_or(u32::MAX)
}

/// Source of a shader asset. `language`: 0 = WGSL, 1 = GLSL ES 3.00, 2 = HLSL.
#[no_mangle]
pub unsafe extern "C" fn zuri_file_shader_source(file: *const ZuriFile, asset: u32, language: u32, buf: *mut u8, cap: usize) -> usize {
    let key = [p::WGSL, p::GLSL, p::HLSL].get(language as usize).copied().unwrap_or(p::WGSL);
    let src = file.as_ref().and_then(|f| f.0.objects.get(asset as usize)).filter(|o| o.type_key == t::SHADER_ASSET).and_then(|o| o.str(key)).unwrap_or("");
    str_out(src, buf, cap)
}

// ---- instances ---------------------------------------------------------------------

#[no_mangle]
pub unsafe extern "C" fn zuri_instance_new(file: *const ZuriFile, artboard: u32) -> *mut ZuriInstance {
    guard(std::ptr::null_mut(), || {
        let Some(f) = file.as_ref() else { return fail("file is NULL", std::ptr::null_mut()) };
        match Instance::new(&f.0, artboard as usize) {
            Ok(inst) => Box::into_raw(Box::new(ZuriInstance {
                inst,
                raster: Raster::default(),
                events: Vec::new(),
                said: Vec::new(),
                #[cfg(feature = "stream")]
                stream: Default::default(),
            })),
            Err(e) => fail(e, std::ptr::null_mut()),
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn zuri_instance_free(inst: *mut ZuriInstance) {
    if !inst.is_null() {
        drop(Box::from_raw(inst));
    }
}

#[no_mangle]
pub unsafe extern "C" fn zuri_instance_width(inst: *const ZuriInstance) -> f32 {
    inst.as_ref().map_or(0.0, |i| i.inst.width())
}

#[no_mangle]
pub unsafe extern "C" fn zuri_instance_height(inst: *const ZuriInstance) -> f32 {
    inst.as_ref().map_or(0.0, |i| i.inst.height())
}

#[no_mangle]
pub unsafe extern "C" fn zuri_instance_animation_count(inst: *const ZuriInstance) -> u32 {
    inst.as_ref().map_or(0, |i| i.inst.animation_names().len() as u32)
}

#[no_mangle]
pub unsafe extern "C" fn zuri_instance_animation_name(inst: *const ZuriInstance, index: u32, buf: *mut u8, cap: usize) -> usize {
    inst.as_ref().and_then(|i| i.inst.animation_names().get(index as usize).map(|n| str_out(n, buf, cap))).unwrap_or(0)
}

#[no_mangle]
pub unsafe extern "C" fn zuri_instance_state_machine_count(inst: *const ZuriInstance) -> u32 {
    inst.as_ref().map_or(0, |i| i.inst.state_machine_names().len() as u32)
}

#[no_mangle]
pub unsafe extern "C" fn zuri_instance_state_machine_name(inst: *const ZuriInstance, index: u32, buf: *mut u8, cap: usize) -> usize {
    inst.as_ref().and_then(|i| i.inst.state_machine_names().get(index as usize).map(|n| str_out(n, buf, cap))).unwrap_or(0)
}

#[no_mangle]
pub unsafe extern "C" fn zuri_instance_play_animation(inst: *mut ZuriInstance, index: u32) -> bool {
    guard(false, || or_fail(inst.as_mut().is_some_and(|i| i.inst.play_animation(index as usize)), || format!("no animation at index {index}")))
}

#[no_mangle]
pub unsafe extern "C" fn zuri_instance_play_state_machine(inst: *mut ZuriInstance, index: u32) -> bool {
    guard(false, || or_fail(inst.as_mut().is_some_and(|i| i.inst.play_state_machine(index as usize)), || format!("no state machine at index {index}")))
}

/// Play the first state machine, or failing that the first animation (that no Joystick scrubs).
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_autoplay(inst: *mut ZuriInstance) {
    guard((), || {
        if let Some(i) = inst.as_mut() {
            i.inst.autoplay()
        }
    })
}

/// Jump the playing animation to `seconds` on its timeline; the next advance shows it.
/// False when no animation is playing directly (state machines have no single timeline).
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_seek(inst: *mut ZuriInstance, seconds: f32) -> bool {
    guard(false, || or_fail(inst.as_mut().is_some_and(|i| i.inst.seek(seconds)), || "seek needs an animation started with play_animation".into()))
}

#[no_mangle]
pub unsafe extern "C" fn zuri_instance_layer_count(inst: *const ZuriInstance) -> u32 {
    guard(0, || inst.as_ref().map_or(0, |i| i.inst.states().len() as u32))
}

/// Object id of the State that layer `layer` of the playing state machine is in, or ZURI_NONE.
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_layer_state(inst: *const ZuriInstance, layer: u32) -> u32 {
    guard(u32::MAX, || inst.as_ref().and_then(|i| i.inst.states().get(layer as usize).copied()).unwrap_or(u32::MAX))
}

/// Advance by `dt` seconds. Returns true if the picture may have changed (render again).
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_advance(inst: *mut ZuriInstance, dt: f32) -> bool {
    guard(false, || inst.as_mut().is_some_and(|i| i.inst.advance(dt)))
}

// ---- view model --------------------------------------------------------------------

/// How many view-model properties an artboard has, by its path (see zuri.h); 0 where there is none.
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_property_count(inst: *const ZuriInstance, artboard: *const u8, artboard_len: usize) -> u32 {
    guard(0, || listed(inst, artboard, artboard_len).map_or(0, |names| names.count() as u32))
}

/// The name of property `index` of that artboard (string out).
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_property_name(
    inst: *const ZuriInstance,
    artboard: *const u8,
    artboard_len: usize,
    index: u32,
    buf: *mut u8,
    cap: usize,
) -> usize {
    guard(0, || listed(inst, artboard, artboard_len).and_then(|mut names| names.nth(index as usize)).map_or(0, |n| str_out(n, buf, cap)))
}

/// The type of property `index` of that artboard, as `zuri_instance_property_type_of`
/// gives one; `UINT32_MAX` if there is none.
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_property_type(inst: *const ZuriInstance, artboard: *const u8, artboard_len: usize, index: u32) -> u32 {
    guard(u32::MAX, || {
        let path = std::str::from_utf8(bytes_in(artboard, artboard_len)).ok();
        inst.as_ref().zip(path).and_then(|(i, path)| i.inst.property_kinds(path).nth(index as usize)).unwrap_or(u32::MAX)
    })
}

/// The names of the properties of the artboard at a path. A path that is not UTF-8 is
/// no artboard's (`str_in` would make it "", which is the instance's own).
unsafe fn listed<'a>(inst: *const ZuriInstance, artboard: *const u8, len: usize) -> Option<impl Iterator<Item = &'a str>> {
    Some(inst.as_ref()?.inst.properties(std::str::from_utf8(bytes_in(artboard, len)).ok()?))
}

/// How many Options the property a name or a path refers to has: 0 unless it is an enum.
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_property_option_count(inst: *const ZuriInstance, name: *const u8, name_len: usize) -> u32 {
    guard(0, || inst.as_ref().map_or(0, |i| i.inst.options(str_in(name, name_len)).len() as u32))
}

/// The name of Option `option` of that property (string out).
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_property_option_name(
    inst: *const ZuriInstance,
    name: *const u8,
    name_len: usize,
    option: u32,
    buf: *mut u8,
    cap: usize,
) -> usize {
    guard(0, || inst.as_ref().and_then(|i| i.inst.options(str_in(name, name_len)).get(option as usize).map(|n| str_out(n, buf, cap))).unwrap_or(0))
}

/// The type of the property a name or a path refers to: 0 = number, 1 = bool, 2 = trigger,
/// 3 = color, 4 = string, 5 = enum; `UINT32_MAX` if there is none.
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_property_type_of(inst: *const ZuriInstance, name: *const u8, name_len: usize) -> u32 {
    guard(u32::MAX, || inst.as_ref().and_then(|i| i.inst.property_type(str_in(name, name_len))).unwrap_or(u32::MAX))
}

/// Set a number property. Bools are numbers (0 = false, 1 = true), and so are enums (the
/// position of the Option).
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_set_number(inst: *mut ZuriInstance, name: *const u8, name_len: usize, value: f32) -> bool {
    guard(false, || {
        or_fail(inst.as_mut().is_some_and(|i| i.inst.set_number(str_in(name, name_len), value)), || {
            format!("no number or bool view-model property \"{}\" for the host to set (one that the artboard around it binds `into` is set through the outer property), or the value is not finite", str_in(name, name_len))
        })
    })
}

#[no_mangle]
pub unsafe extern "C" fn zuri_instance_get_number(inst: *const ZuriInstance, name: *const u8, name_len: usize, out: *mut f32) -> bool {
    put(inst.as_ref().and_then(|i| i.inst.number(str_in(name, name_len))), out) || fail(format!("no view-model property \"{}\"", str_in(name, name_len)), false)
}

/// Colors are 0xAARRGGBB.
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_set_color(inst: *mut ZuriInstance, name: *const u8, name_len: usize, argb: u32) -> bool {
    guard(false, || {
        or_fail(inst.as_mut().is_some_and(|i| i.inst.set_color(str_in(name, name_len), argb)), || {
            format!(
                "no color view-model property \"{}\" for the host to set (one that the artboard around it binds `into` is set through the outer property)",
                str_in(name, name_len)
            )
        })
    })
}

#[no_mangle]
pub unsafe extern "C" fn zuri_instance_get_color(inst: *const ZuriInstance, name: *const u8, name_len: usize, out: *mut u32) -> bool {
    put(inst.as_ref().and_then(|i| i.inst.color(str_in(name, name_len))), out) || fail(format!("no view-model property \"{}\"", str_in(name, name_len)), false)
}

#[no_mangle]
pub unsafe extern "C" fn zuri_instance_set_string(inst: *mut ZuriInstance, name: *const u8, name_len: usize, value: *const u8, value_len: usize) -> bool {
    guard(false, || {
        let Ok(value) = std::str::from_utf8(bytes_in(value, value_len)) else { return fail("the value is not UTF-8", false) };
        or_fail(inst.as_mut().is_some_and(|i| i.inst.set_string(str_in(name, name_len), value)), || {
            format!("no string property \"{}\" for the host to set, and no enum of that name with that Option (one that the artboard around it binds `into` is set through the outer property)", str_in(name, name_len))
        })
    })
}

#[no_mangle]
pub unsafe extern "C" fn zuri_instance_get_string(inst: *const ZuriInstance, name: *const u8, name_len: usize, buf: *mut u8, cap: usize) -> usize {
    inst.as_ref().and_then(|i| i.inst.string(str_in(name, name_len)).map(|s| str_out(s, buf, cap))).unwrap_or(0)
}

#[no_mangle]
pub unsafe extern "C" fn zuri_instance_fire(inst: *mut ZuriInstance, name: *const u8, name_len: usize) -> bool {
    guard(false, || {
        or_fail(inst.as_mut().is_some_and(|i| i.inst.fire(str_in(name, name_len))), || format!("no view-model property \"{}\"", str_in(name, name_len)))
    })
}

// ---- input and events --------------------------------------------------------------

/// A key went down or up. `key` names it as the web's KeyboardEvent.key does ("Enter",
/// "ArrowLeft", " ", "a"). True when a Listener of the scene reacted to it, or a TextInput
/// that has the focus took it.
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_key(inst: *mut ZuriInstance, key: *const u8, key_len: usize, down: bool) -> bool {
    guard(false, || inst.as_mut().is_some_and(|i| i.inst.key(str_in(key, key_len), down)))
}

/// (These four are in builds with text alone: the lite web build has no TextInput.)
///
/// A key's press for the TextInput that has the focus, with the keys held: `mods` as Rive's
/// KeyModifiers (shift 1, ctrl 2, alt 4, meta 8), `system` which of them is the system's (meta
/// 8 on Apple's systems, ctrl 2 elsewhere). True where it took it (the arrows, Home, End,
/// Backspace, Delete, Shift to select, the system key's A); the Listeners are not told: send a
/// key it did not take with `zuri_instance_key` (Tab with `zuri_instance_focus_next`).
#[cfg(feature = "text")]
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_edit_key(inst: *mut ZuriInstance, key: *const u8, key_len: usize, mods: u8, system: u8) -> bool {
    guard(false, || inst.as_mut().is_some_and(|i| i.inst.edit_key(str_in(key, key_len), mods, system)))
}

/// Text typed, or pasted, into the TextInput that has the focus (`text_len` bytes of UTF-8), in
/// place of what is selected there. False where none has the focus, or none of it fits.
#[cfg(feature = "text")]
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_type_text(inst: *mut ZuriInstance, text: *const u8, text_len: usize) -> bool {
    guard(false, || inst.as_mut().is_some_and(|i| i.inst.type_text(str_in(text, text_len))))
}

/// Whether a TextInput has the focus: what is typed goes to it (`zuri_instance_type_text`), and
/// a host with a keyboard on the screen shows it.
#[cfg(feature = "text")]
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_typing(inst: *const ZuriInstance) -> bool {
    inst.as_ref().is_some_and(|i| i.inst.typing())
}

/// What is selected in the TextInput that has the focus, for a copy, into `buf` (up to `cap`
/// bytes): its length. 0 where nothing is selected, none has the focus, or it is `obscured`.
#[cfg(feature = "text")]
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_selected_text(inst: *mut ZuriInstance, buf: *mut u8, cap: usize) -> usize {
    guard(0, || inst.as_mut().map_or(0, |i| str_out(&i.inst.selected_text(), buf, cap)))
}

/// Where the caret of the TextInput that has the focus is on the surface (as last drawn): its
/// top's x and y and its height, in the surface's pixels, where a host puts an input method's
/// window. False where none has the focus (any of the three may be NULL).
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_caret(inst: *mut ZuriInstance, out_x: *mut f32, out_y: *mut f32, out_height: *mut f32) -> bool {
    guard(false, || {
        let Some(place) = inst.as_mut().and_then(|i| i.inst.caret_place()) else { return false };
        for (to, value) in [(out_x, place[0]), (out_y, place[1]), (out_height, place[2])] {
            if !to.is_null() {
                *to = value;
            }
        }
        true
    })
}

/// A gamepad came: the host's number for it (`id`), whether it is laid out as the standard
/// gamepad (W3C's), its `button_count` buttons' values (0 to 1) and `axis_count` axes' (-1 to 1).
/// `gamepad` Listeners of one connected hear it (while the focus is on their target).
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_gamepad_connected(
    inst: *mut ZuriInstance,
    id: i32,
    standard: bool,
    buttons: *const f32,
    button_count: usize,
    axes: *const f32,
    axis_count: usize,
) {
    guard((), || {
        // (Values said to be there and not: no gamepad, as the update refuses such.)
        if let (Some(i), false) = (inst.as_mut(), buttons.is_null() && button_count > 0 || axes.is_null() && axis_count > 0) {
            i.inst.gamepad_connected(id, standard, bytes_in(buttons, button_count), bytes_in(axes, axis_count));
        }
    })
}

/// What changed on gamepad `id`: `count` changes, each an axis or a button (`axis[i]`), which
/// (`index[i]`) and its value now (`value[i]`). All are taken in, then each is heard. True where a
/// `gamepad` Listener hears one of those buttons (down or up) or axes, as `zuri_instance_key`'s;
/// false too where the gamepad never came, or a change names a button or an axis it has not
/// (none is taken).
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_gamepad_update(
    inst: *mut ZuriInstance,
    id: i32,
    axis: *const bool,
    index: *const u32,
    value: *const f32,
    count: usize,
) -> bool {
    guard(false, || {
        let (axis, index, value) = (bytes_in(axis, count), bytes_in(index, count), bytes_in(value, count));
        if axis.len() != count || index.len() != count || value.len() != count {
            return false;
        }
        let changes: Vec<(bool, u32, f32)> = axis.iter().zip(index).zip(value).map(|((a, i), v)| (*a, *i, *v)).collect();
        inst.as_mut().is_some_and(|i| i.inst.gamepad_update(id, &changes))
    })
}

/// Gamepad `id` went: `gamepad` Listeners of one disconnected hear it.
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_gamepad_disconnected(inst: *mut ZuriInstance, id: i32) {
    guard((), || {
        if let Some(i) = inst.as_mut() {
            i.inst.gamepad_disconnected(id);
        }
    })
}

/// Tab (`back`: Shift-Tab): the keyboard's focus goes on to the next object whose Focus Tab
/// stops at. True while the focus is in the scene after it (a scope's `stop` edge may keep
/// it); false where it left the scene, past the last (nothing has focus: move the host's
/// own focus on).
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_focus_next(inst: *mut ZuriInstance, back: bool) -> bool {
    guard(false, || inst.as_mut().is_some_and(|i| i.inst.focus_next(back)))
}

/// An arrow key: the focus goes to the nearest object that Tab stops at the way (`dx`, `dy`)
/// points on the screen (with nothing focused, the first). False where there is none that way.
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_focus_toward(inst: *mut ZuriInstance, dx: f32, dy: f32) -> bool {
    guard(false, || inst.as_mut().is_some_and(|i| i.inst.focus_toward(dx, dy)))
}

/// The focus goes to the object named `name` (`name_len` bytes) that has a Focus, or with a
/// NULL name off everything. False where there is no such object to have it.
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_focus(inst: *mut ZuriInstance, name: *const u8, name_len: usize) -> bool {
    guard(false, || inst.as_mut().is_some_and(|i| i.inst.focus((!name.is_null()).then(|| str_in(name, name_len)))))
}

/// The name of the object that has the focus, into `buf` (up to `cap` bytes): its length.
/// 0 where nothing has it, or what has it has no name.
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_focused(inst: *const ZuriInstance, buf: *mut u8, cap: usize) -> usize {
    inst.as_ref().and_then(|i| i.inst.focused()).map_or(0, |name| str_out(name, buf, cap))
}

/// The wheel turned with the pointer at (`x`, `y`): scroll by (`dx`, `dy`) surface pixels,
/// down and right being further into the content. True when a Layout moved.
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_wheel(inst: *mut ZuriInstance, x: f32, y: f32, dx: f32, dy: f32) -> bool {
    guard(false, || inst.as_mut().is_some_and(|i| i.inst.wheel(x, y, dx, dy)))
}

/// Whether the wheel could ever scroll something: the scene has a Layout that scrolls, at some level.
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_can_scroll(inst: *const ZuriInstance) -> bool {
    inst.as_ref().is_some_and(|i| i.inst.can_scroll())
}

/// How far, in surface pixels, a press may go along a Layout that scrolls before it is a
/// scroll and no longer a tap (8 until set; a negative number, an infinite one or NaN is not taken).
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_set_drag_threshold(inst: *mut ZuriInstance, pixels: f32) {
    guard((), || {
        if let Some(i) = inst.as_mut() {
            i.inst.set_drag_threshold(pixels)
        }
    })
}

/// Pointer event in surface pixels. `kind`: 0 = move, 1 = down, 2 = up, 3 = left the
/// surface. `pointer` is the host's number for the pointer and `button` the button that
/// went down or up (0 is the primary one); a host with one pointer and one button passes
/// 0 for both. True when the event was the scene's, which has one pointer and one button.
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_pointer(inst: *mut ZuriInstance, kind: u32, x: f32, y: f32, pointer: u32, button: u32) -> bool {
    guard(false, || {
        let kind = match kind {
            0 => Pointer::Move,
            1 => Pointer::Down,
            2 => Pointer::Up,
            _ => Pointer::Exit,
        };
        inst.as_mut().is_some_and(|i| i.inst.pointer_of(pointer, button, kind, x, y))
    })
}

/// The events the artboard declares (for inspectors); `poll_events` reports the ones that fired.
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_declared_event_count(inst: *const ZuriInstance) -> u32 {
    guard(0, || inst.as_ref().map_or(0, |i| i.inst.event_names().len() as u32))
}

#[no_mangle]
pub unsafe extern "C" fn zuri_instance_declared_event_name(inst: *const ZuriInstance, index: u32, buf: *mut u8, cap: usize) -> usize {
    guard(0, || inst.as_ref().and_then(|i| i.inst.event_names().get(index as usize).map(|n| str_out(n, buf, cap))).unwrap_or(0))
}

/// Collect the events emitted since the last poll; returns how many. Read them with
/// `zuri_instance_event_name` before polling again.
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_poll_events(inst: *mut ZuriInstance) -> u32 {
    guard(0, || {
        inst.as_mut().map_or(0, |i| {
            // As `take_events` does: an Event without a name has nothing to report.
            i.events = i.inst.take_sourced();
            let file = i.inst.file();
            i.events.retain(|(e, _)| file.objects.get(*e as usize).is_some_and(|o| o.str(p::NAME).is_some()));
            i.events.len() as u32
        })
    })
}

#[no_mangle]
pub unsafe extern "C" fn zuri_instance_event_name(inst: *const ZuriInstance, index: u32, buf: *mut u8, cap: usize) -> usize {
    let name = |i: &ZuriInstance| Some(str_out(i.inst.file().objects.get(i.events.get(index as usize)?.0 as usize)?.str(p::NAME)?, buf, cap));
    inst.as_ref().and_then(name).unwrap_or(0)
}

/// Moves what the instance's scripts said since the last poll (an error, a call past its
/// time limit, what one printed; its nested artboards' too) into a list read by
/// `zuri_instance_script_message`, and says how many. Always 0 in a build without scripting.
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_poll_script_messages(inst: *mut ZuriInstance) -> u32 {
    guard(0, || {
        inst.as_mut().map_or(0, |i| {
            i.said = i.inst.script_errors();
            i.said.len() as u32
        })
    })
}

/// The `index`-th polled script message (string out).
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_script_message(inst: *const ZuriInstance, index: u32, buf: *mut u8, cap: usize) -> usize {
    inst.as_ref().and_then(|i| i.said.get(index as usize)).map_or(0, |said| str_out(said, buf, cap))
}

/// The path of the nested artboard that reported the `index`-th polled event (string out):
/// empty for the instance's own artboard (see `Instance::take_sourced`).
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_event_from(inst: *const ZuriInstance, index: u32, buf: *mut u8, cap: usize) -> usize {
    inst.as_ref().and_then(|i| i.events.get(index as usize)).map_or(0, |event| str_out(&event.1, buf, cap))
}

/// The sound of the `index`-th polled event: the id of its audio asset, with how loud
/// to play it (0..1) in `*out_volume`. `UINT32_MAX` when the event has no sound.
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_event_sound(inst: *const ZuriInstance, index: u32, out_volume: *mut f32) -> u32 {
    let sound = inst.as_ref().and_then(|i| i.inst.file().event_sound(i.events.get(index as usize)?.0));
    if let (Some((_, volume)), false) = (sound, out_volume.is_null()) {
        *out_volume = volume;
    }
    sound.map_or(u32::MAX, |s| s.0)
}

/// How the `index`-th polled event plays its sound: how fast in `*out_pitch` (0.25 to 4; 1
/// where it has none), and bits: 1 over and over, 2 it stops that sound instead.
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_event_sound_how(inst: *const ZuriInstance, index: u32, out_pitch: *mut f32) -> u8 {
    let how = inst.as_ref().and_then(|i| Some(i.inst.file().event_sound_how(i.events.get(index as usize)?.0))).unwrap_or((1.0, false, false));
    if !out_pitch.is_null() {
        *out_pitch = how.0;
    }
    u8::from(how.1) | u8::from(how.2) << 1
}

/// The address the `index`-th polled event asks the host to open, written to `buf` (its
/// length is returned: 0 for an event without one), and where a browser opens it in
/// `*out_target` (see `File::event_url`).
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_event_url(inst: *const ZuriInstance, index: u32, buf: *mut u8, cap: usize, out_target: *mut u32) -> usize {
    let Some((url, target)) = inst.as_ref().and_then(|i| i.inst.file().event_url(i.events.get(index as usize)?.0)) else { return 0 };
    if !out_target.is_null() {
        *out_target = target;
    }
    str_out(url, buf, cap)
}

// ---- rendering ---------------------------------------------------------------------

/// A ZURI_FIT_* value, maybe OR-ed with a ZURI_ALIGN_*: the low byte is the fit, the next
/// one the alignment: 0 = center, then the eight others row by row from the top left.
fn fit_of(fit: u32) -> (Fit, (f32, f32)) {
    const FITS: [Fit; 7] = [Fit::Contain, Fit::Cover, Fit::Fill, Fit::None, Fit::FitWidth, Fit::FitHeight, Fit::ScaleDown];
    const ALIGNS: [(f32, f32); 9] = [(0.5, 0.5), (0.0, 0.0), (0.5, 0.0), (1.0, 0.0), (0.0, 0.5), (1.0, 0.5), (0.0, 1.0), (0.5, 1.0), (1.0, 1.0)];
    (FITS.get((fit & 0xff) as usize).copied().unwrap_or(Fit::Contain), ALIGNS.get((fit >> 8 & 0xff) as usize).copied().unwrap_or(ALIGNS[0]))
}

unsafe fn render(inst: *mut ZuriInstance, rgba: *mut u8, width: u32, height: u32, view: Mat, background: u32, premultiplied: bool) -> bool {
    guard(false, || {
        let Some(i) = inst.as_mut() else { return fail("instance is NULL", false) };
        let len = (width as usize).saturating_mul(height as usize).saturating_mul(4);
        if rgba.is_null() || len == 0 || width > 16384 || height > 16384 {
            return fail("render target must be non-NULL and between 1 and 16384 pixels per side", false);
        }
        let px = std::slice::from_raw_parts_mut(rgba, len);
        raster::clear(px, background);
        i.inst.render(&mut i.raster, px, width, height, view);
        if !premultiplied {
            raster::unpremultiply(px);
        }
        true
    })
}

/// Render into `rgba` (`width * height * 4` bytes, rows top to bottom). The buffer is first
/// cleared to `background` (0xAARRGGBB; 0 = transparent). `fit` is a ZURI_FIT_* value,
/// optionally OR-ed with a ZURI_ALIGN_* value (centered without one).
/// `premultiplied` selects the alpha convention of the output.
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_render(
    inst: *mut ZuriInstance,
    rgba: *mut u8,
    width: u32,
    height: u32,
    fit: u32,
    background: u32,
    premultiplied: bool,
) -> bool {
    let (fit_kind, (ax, ay)) = fit_of(fit);
    // A NULL instance is reported by `render`; the view is then never used.
    let view = inst.as_ref().map_or(Mat::IDENTITY, |i| i.inst.fit(fit_kind, ax, ay, width as f32, height as f32));
    render(inst, rgba, width, height, view, background, premultiplied)
}

/// Record a frame of `width` by `height`, fit as `zuri_instance_render`'s, as a stream of
/// rows and paints for a compositor of the host's (`raster::Stream::encode` in zuri-core has
/// its bytes). Gives the bytes, and their length in `*len`; they are the instance's until it
/// records again or is freed. NULL for a NULL instance or `len`, or a size of 0 or over
/// 16384. (A build without the `stream` feature has no such function: the lite wasm.)
#[cfg(feature = "stream")]
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_record(inst: *mut ZuriInstance, width: u32, height: u32, fit: u32, len: *mut usize) -> *const u8 {
    guard(std::ptr::null(), || {
        let Some(i) = inst.as_mut() else { return fail("instance is NULL", std::ptr::null()) };
        if len.is_null() || width == 0 || height == 0 || width > 16384 || height > 16384 {
            return fail("len must be non-NULL, and the frame between 1 and 16384 pixels per side", std::ptr::null());
        }
        let (kind, (ax, ay)) = fit_of(fit);
        let view = i.inst.fit(kind, ax, ay, width as f32, height as f32);
        let (stream, bytes) = &mut i.stream;
        i.inst.render_with(&mut raster::Recorder::new(&mut i.raster, stream, width, height), view);
        stream.encode(bytes);
        *len = bytes.len();
        bytes.as_ptr()
    })
}

/// Like `zuri_instance_render`, with an explicit artboard-to-pixel transform
/// `[a, b, c, d, tx, ty]` (x' = a*x + c*y + tx, y' = b*x + d*y + ty) for zoom and pan.
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_render_view(
    inst: *mut ZuriInstance,
    rgba: *mut u8,
    width: u32,
    height: u32,
    view: *const f32,
    background: u32,
    premultiplied: bool,
) -> bool {
    if view.is_null() {
        return fail("view is NULL", false);
    }
    let m = std::slice::from_raw_parts(view, 6);
    if m.iter().any(|v| !v.is_finite()) {
        return fail("view contains a non-finite number", false);
    }
    render(inst, rgba, width, height, Mat { a: m[0], b: m[1], c: m[2], d: m[3], tx: m[4], ty: m[5] }, background, premultiplied)
}

/// Shader paints seen by the last render. The host draws each one and returns the pixels
/// with `zuri_instance_set_shader_texture`; they are used from the next render on.
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_shader_request_count(inst: *const ZuriInstance) -> u32 {
    inst.as_ref().map_or(0, |i| i.inst.shader_requests().len() as u32)
}

#[no_mangle]
pub unsafe extern "C" fn zuri_instance_shader_request(inst: *const ZuriInstance, index: u32, out: *mut ZuriShaderRequest) -> bool {
    put(inst.as_ref().and_then(|i| i.inst.shader_requests().get(index as usize).copied()), out)
}

/// Pixels for a shader paint: straight-alpha RGBA8, `width * height * 4` bytes, rows top to bottom.
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_set_shader_texture(inst: *mut ZuriInstance, paint: u32, width: u32, height: u32, rgba: *const u8) -> bool {
    guard(false, || {
        let len = (width as usize).saturating_mul(height as usize).saturating_mul(4);
        let set = inst.as_mut().is_some_and(|i| !rgba.is_null() && i.inst.set_shader_texture(paint, width, height, bytes_in(rgba, len)));
        set || fail("no pixels for a shader paint, or a size of 0", false)
    })
}

/// A shader paint the host draws itself on the GPU, `width` by `height` (as its request asked),
/// in place of handing its pixels back: a recorded frame has it as an image of no pixels, of
/// that paint (`zuri_instance_record`); a render paints the paint's own color. False for a NULL instance or a
/// size of 0. (Only where there is a stream: not in the lite wasm.)
#[cfg(feature = "stream")]
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_set_shader_drawn(inst: *mut ZuriInstance, paint: u32, width: u32, height: u32) -> bool {
    guard(false, || inst.as_mut().is_some_and(|i| i.inst.set_shader_drawn(paint, width, height)))
}

/// `ZuriModelRequest` in zuri.h: a 3D Model the host draws on the GPU.
#[cfg(feature = "stream")]
#[repr(C)]
pub struct ZuriModelRequest {
    pub key: u32,
    pub width: u32,
    pub height: u32,
    pub texture: u32,
    pub corners: u32,
}

/// Draw 3D Models on the GPU, the host's compositor of the stream, in textures of at most `most`
/// texels a side (0: not; `Instance::set_models_drawn`). False for a NULL instance.
#[cfg(feature = "stream")]
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_set_models_drawn(inst: *mut ZuriInstance, most: u32) -> bool {
    guard(false, || inst.as_mut().map(|i| i.inst.set_models_drawn(most)).is_some())
}

#[cfg(feature = "stream")]
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_model_request_count(inst: *const ZuriInstance) -> u32 {
    inst.as_ref().map_or(0, |i| i.inst.model_requests().len() as u32)
}

#[cfg(feature = "stream")]
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_model_request(inst: *const ZuriInstance, index: u32, out: *mut ZuriModelRequest) -> bool {
    let request = inst.as_ref().and_then(|i| i.inst.model_requests().get(index as usize));
    put(request.map(|r| ZuriModelRequest { key: r.key, width: r.width, height: r.height, texture: r.texture, corners: (r.corners.len() / 12) as u32 }), out)
}

/// The request's corners: `corners * 12` floats, owned by the instance until it records again.
/// NULL for none.
#[cfg(feature = "stream")]
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_model_corners(inst: *const ZuriInstance, index: u32) -> *const f32 {
    inst.as_ref().and_then(|i| i.inst.model_requests().get(index as usize)).map_or(std::ptr::null(), |r| r.corners.as_ptr())
}

/// A decoded image's pixels (premultiplied RGBA8, `*out_width` x `*out_height`), as the host gave
/// them (`zuri_file_set_image`): owned by the file until that image is set again. NULL for an
/// image not decoded yet. (For a model's texture drawn on the GPU.)
#[cfg(feature = "stream")]
#[no_mangle]
pub unsafe extern "C" fn zuri_file_image_pixels(file: *const ZuriFile, id: u32, out_width: *mut u32, out_height: *mut u32) -> *const u8 {
    let Some(f) = file.as_ref() else { return std::ptr::null() };
    let image = f.0.images.lock().unwrap_or_else(|e| e.into_inner()).get(&id).cloned();
    match image {
        Some(image) => {
            for (out, v) in [(out_width, image.w), (out_height, image.h)] {
                if !out.is_null() {
                    out.write(v);
                }
            }
            // (The pixels live in the file's map, behind its Arc: this clone goes, they stay.)
            image.px.as_ptr()
        }
        None => std::ptr::null(),
    }
}

// ---- editor helpers ----------------------------------------------------------------

/// The value `object` currently draws with for schema property `key` (number, bool, enum).
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_get_property(inst: *const ZuriInstance, object: u32, key: u32, out: *mut f32) -> bool {
    // A key that does not fit a u16 is no property, not a different one.
    guard(false, || {
        put(inst.as_ref().zip(u16::try_from(key).ok()).and_then(|(i, key)| i.inst.property(object, key)), out)
            || fail(format!("object {object} has no number property with key {key} (or `out` is NULL)"), false)
    })
}

/// Like `zuri_instance_get_property`, for color properties (0xAARRGGBB).
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_get_property_color(inst: *const ZuriInstance, object: u32, key: u32, out: *mut u32) -> bool {
    guard(false, || {
        put(inst.as_ref().zip(u16::try_from(key).ok()).and_then(|(i, key)| i.inst.property_color(object, key)), out)
            || fail(format!("object {object} has no color property with key {key} (or `out` is NULL)"), false)
    })
}

/// Id of the top-most object under surface pixel `x, y` (as of the last render), or `UINT32_MAX`.
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_hit_test(inst: *const ZuriInstance, x: f32, y: f32) -> u32 {
    guard(u32::MAX, || inst.as_ref().and_then(|i| i.inst.hit_test(x, y)).unwrap_or(u32::MAX))
}

/// Artboard-space bounding box `[x0, y0, x1, y1]` of an object and everything inside it.
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_bounds(inst: *const ZuriInstance, object: u32, out: *mut f32) -> bool {
    guard(false, || put(inst.as_ref().and_then(|i| i.inst.bounds(object)), out.cast()))
}

/// Object-to-artboard transform `[a, b, c, d, tx, ty]`.
#[no_mangle]
pub unsafe extern "C" fn zuri_instance_world_matrix(inst: *const ZuriInstance, object: u32, out: *mut f32) -> bool {
    put(inst.as_ref().and_then(|i| i.inst.world_matrix(object)).map(|m| [m.a, m.b, m.c, m.d, m.tx, m.ty]), out.cast())
        || fail("no such object in the scene", false)
}

// ---- authoring (feature "json") ------------------------------------------------------

/// Compile JSON source to `.zur` bytes. Returns NULL on error. Free with `zuri_free(ptr, *out_len)`.
/// `"@path"` byte properties are not available here; embed assets as base64.
#[cfg(feature = "json")]
#[no_mangle]
pub unsafe extern "C" fn zuri_json_to_zur(json: *const u8, len: usize, out_len: *mut usize) -> *mut u8 {
    guard(std::ptr::null_mut(), || {
        let no_files = |path: &str| Err(zuri_core::Error(format!("cannot read \"@{path}\" here; embed the asset as base64")));
        let objects = match zuri_core::json::compile(str_in(json, len), &no_files) {
            Ok(o) => o,
            Err(e) => return fail(e, std::ptr::null_mut()),
        };
        let written = zuri_core::format::write(&objects, 0);
        // Reject scenes the runtime would refuse to load, with the same message.
        if let Err(e) = File::from_objects(objects) {
            return fail(e, std::ptr::null_mut());
        }
        match written {
            Ok(bytes) => give(bytes, out_len),
            Err(e) => fail(e, std::ptr::null_mut()),
        }
    })
}

/// Decompile `.zur` bytes to JSON source (UTF-8). Returns NULL on error. Free with `zuri_free`.
#[cfg(feature = "json")]
#[no_mangle]
pub unsafe extern "C" fn zuri_zur_to_json(bytes: *const u8, len: usize, out_len: *mut usize) -> *mut u8 {
    guard(std::ptr::null_mut(), || match zuri_core::format::read(bytes_in(bytes, len)).and_then(|o| zuri_core::json::decompile(&o)) {
        Ok(text) => give(text.into_bytes(), out_len),
        Err(e) => fail(e, std::ptr::null_mut()),
    })
}

/// The schema (every type and property) as JSON. Free with `zuri_free`.
#[cfg(feature = "json")]
#[no_mangle]
pub unsafe extern "C" fn zuri_schema_json(out_len: *mut usize) -> *mut u8 {
    guard(std::ptr::null_mut(), || give(zuri_core::json::schema_json().into_bytes(), out_len))
}
