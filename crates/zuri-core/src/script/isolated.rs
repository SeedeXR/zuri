//! Luau inside a WebAssembly sandbox (`scripting-isolated`; docs/dev/scripting.md,
//! "Isolated"). The guest, `luau-guest.wasm`, is this crate's own `script::serve` built for
//! wasm32-wasip1 (`crates/zuri-luau-guest`), precompiled for Pulley, wasmtime's interpreter,
//! by build.rs. An instance's scripts, and those of all nested in it, run in a guest of their own: a memory of its own,
//! held to a size; imports that give it the time and random bytes and nothing of the host's
//! (no files, no environment, no exit); and a deadline by epochs past Luau's own time limit,
//! for what Luau does not interrupt. What a guest gives back is read as untrusted, and one
//! that traps is done with: its instance's scripts stop, and those of all nested in it.

use super::{keep, lock, Board, Drawn, In, Limits, Out, Said, Value, ACT, CALL, COMPILE, DRAW, EFFECT, FEED, KEPT, LEAVE, SIZE};
use std::collections::HashMap;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[cfg(not(feature = "scripting-isolated"))]
use hosted::{now, Guest};
#[cfg(feature = "scripting-isolated")]
use sandbox::{now, Guest};

/// The deadline's grain (how often wasmtime's epoch moves on).
const TICK: Duration = Duration::from_millis(10);
/// What a guest's memory may grow to: what its scripts may hold (`FILE_MEMORY`, whatever the host
/// says), and room for the guest's own (its code's data, a request, Luau's bytecode).
const GUEST_MEMORY: usize = super::FILE_MEMORY + (16 << 20);
/// How long the guest may take to compile a source, or to start.
const SETUP: Duration = Duration::from_secs(10);

/// The guest in wasmtime's sandbox (`scripting-isolated`).
#[cfg(feature = "scripting-isolated")]
mod sandbox {
    use super::{GUEST_MEMORY, SETUP, TICK};
    use std::sync::OnceLock;
    use std::time::{Duration, Instant};
    use wasmtime::{Caller, Engine, ExternType, Linker, Memory, Module, Store, StoreLimits, StoreLimitsBuilder, TypedFunc, Val};

    include!("config.rs");

    /// The guest, precompiled for the target's pointer width (build.rs).
    static GUEST: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/luau-guest.cwasm"));

    /// The time since the process first asked: a call's measure.
    pub(super) fn now() -> Duration {
        static START: OnceLock<Instant> = OnceLock::new();
        START.get_or_init(Instant::now).elapsed()
    }

    type Made = (Engine, Module, Linker<Data>);

    /// The engine, the guest and its imports, made once for the process, with the thread that
    /// moves the epoch on.
    // ponytail: one thread for the process, never stopped; a host that must have none would
    // count fuel instead (slower: every instruction counted).
    fn guest() -> Result<&'static Made, String> {
        static MADE: OnceLock<Result<Made, String>> = OnceLock::new();
        let made = MADE.get_or_init(|| {
            let pulley = if cfg!(target_pointer_width = "32") { "pulley32" } else { "pulley64" };
            let engine = Engine::new(&config(pulley)).map_err(|e| e.to_string())?;
            // SAFETY: the bytes are build.rs's, precompiled from luau-guest.wasm by this version
            // of wasmtime with these settings (both of which wasmtime checks as it loads them).
            let module = unsafe { Module::deserialize(&engine, GUEST) }.map_err(|e| e.to_string())?;
            let linker = imports(&engine, &module).map_err(|e| e.to_string())?;
            let ticks = engine.clone();
            std::thread::Builder::new()
                .name("zuri-script-epoch".into())
                .spawn(move || loop {
                    std::thread::sleep(TICK);
                    ticks.increment_epoch();
                })
                .map_err(|e| e.to_string())?;
            Ok((engine, module, linker))
        });
        made.as_ref().map_err(Clone::clone)
    }

    /// What the guest may call: WASI's, as for a process given no files and no environment.
    /// The time (since the process first ran a script: a script has no need of the date) and
    /// random bytes (zeros: for Rust's hash maps) are given; anything else fails as for a file that is
    /// not there; an exit traps.
    fn imports(engine: &Engine, module: &Module) -> wasmtime::Result<Linker<Data>> {
        const WASI: &str = "wasi_snapshot_preview1";
        const BADF: i32 = 8;
        let mut linker = Linker::new(engine);
        for import in module.imports() {
            if let ExternType::Func(ty) = import.ty() {
                linker.func_new(import.module(), import.name(), ty, |_, _, results| {
                    results.iter_mut().for_each(|r| *r = Val::I32(BADF));
                    Ok(())
                })?;
            }
        }
        linker.allow_shadowing(true);
        let start = Instant::now();
        linker.func_wrap(WASI, "clock_time_get", move |mut caller: Caller<'_, Data>, _clock: i32, _precision: i64, at: i32| {
            put(&mut caller, at, &(start.elapsed().as_nanos() as u64).to_le_bytes())
        })?;
        linker.func_wrap(WASI, "environ_sizes_get", |mut caller: Caller<'_, Data>, count: i32, size: i32| {
            put(&mut caller, count, &[0; 4]).max(put(&mut caller, size, &[0; 4]))
        })?;
        // (Zeros: what they seed is the guest's own hash maps, keyed by the host's numbers.)
        linker
            .func_wrap(WASI, "random_get", |mut caller: Caller<'_, Data>, at: i32, len: i32| put(&mut caller, at, &vec![0; len.clamp(0, 1 << 16) as usize]))?;
        linker.func_wrap(WASI, "proc_exit", |_: Caller<'_, Data>, code: i32| -> wasmtime::Result<()> {
            Err(wasmtime::Error::msg(format!("the guest exited ({code})")))
        })?;
        Ok(linker)
    }

    /// What a guest's store holds: how far its memory may grow, and that memory, once it is
    /// made (the clock writes to it at every turn of a loop, so it is not looked up by name).
    struct Data {
        limits: StoreLimits,
        memory: Option<Memory>,
    }

    /// `bytes` into the guest's memory at `at`: WASI's 0, or 21 (a fault) where they do not fit.
    fn put(caller: &mut Caller<'_, Data>, at: i32, bytes: &[u8]) -> i32 {
        let Some(memory) = caller.data().memory else { return 21 };
        match memory.write(caller, at as u32 as usize, bytes) {
            Ok(()) => 0,
            Err(_) => 21,
        }
    }

    /// A guest, and how to reach it.
    pub(super) struct Guest {
        store: Store<Data>,
        buffer: TypedFunc<u32, u32>,
        serve: TypedFunc<(), u64>,
    }

    impl Guest {
        pub(super) fn new() -> Result<Guest, String> {
            let (engine, module, linker) = guest()?;
            let limits = StoreLimitsBuilder::new().memory_size(GUEST_MEMORY).instances(1).build();
            let mut store = Store::new(engine, Data { limits, memory: None });
            store.limiter(|data| &mut data.limits);
            store.set_epoch_deadline(ticks(SETUP));
            let wasm = |e: wasmtime::Error| e.to_string();
            let instance = linker.instantiate(&mut store, module).map_err(wasm)?;
            let memory = instance.get_memory(&mut store, "memory").ok_or("the guest has no memory")?;
            store.data_mut().memory = Some(memory);
            instance.get_typed_func::<(), ()>(&mut store, "_initialize").and_then(|init| init.call(&mut store, ())).map_err(wasm)?;
            let buffer = instance.get_typed_func(&mut store, "zuri_buffer").map_err(wasm)?;
            let serve = instance.get_typed_func(&mut store, "zuri_serve").map_err(wasm)?;
            Ok(Guest { store, buffer, serve })
        }

        /// The guest's answer to `request`, which it has `within` to give; or what made it trap.
        pub(super) fn ask(&mut self, request: &[u8], within: Duration) -> Result<Vec<u8>, String> {
            self.answer(request, within).map_err(|e| e.root_cause().to_string())
        }

        fn answer(&mut self, request: &[u8], within: Duration) -> wasmtime::Result<Vec<u8>> {
            self.store.set_epoch_deadline(ticks(within));
            let at = self.buffer.call(&mut self.store, request.len() as u32)?;
            let memory = self.store.data().memory.ok_or_else(|| wasmtime::Error::msg("the guest has no memory"))?;
            memory.write(&mut self.store, at as usize, request)?;
            let back = self.serve.call(&mut self.store, ())?;
            let (at, len) = ((back >> 32) as usize, back as u32 as usize);
            let answer = memory.data(&self.store).get(at..at.saturating_add(len));
            answer.map(<[u8]>::to_vec).ok_or_else(|| wasmtime::Error::msg("the guest answered from outside its memory"))
        }
    }

    /// `time` in epochs, and one more for the one that is under way.
    fn ticks(time: Duration) -> u64 {
        (time.as_nanos() / TICK.as_nanos()) as u64 + 1
    }
}

/// The guest a host gives (`scripting-hosted`: the web, whose page runs `luau-guest.wasm`),
/// reached through what this module imports from `zuri`. The host keeps the guest's deadline
/// as it can (a page cannot stop one: Luau's own time limit, in the guest, does).
#[cfg(not(feature = "scripting-isolated"))]
mod hosted {
    use std::time::Duration;

    #[link(wasm_import_module = "zuri")]
    unsafe extern "C" {
        /// A new guest: its number; 0 where the host has none (yet), `u32::MAX` where one
        /// would not start.
        fn script_guest() -> u32;
        /// Guest `guest`'s answer to the `len` bytes at `at`: its length (`u32::MAX`: it
        /// trapped), then `script_answer`.
        fn script_ask(guest: u32, at: *const u8, len: usize) -> u32;
        /// That answer, into `to`.
        fn script_answer(guest: u32, to: *mut u8);
        fn script_drop(guest: u32);
        /// The host's time, in milliseconds.
        fn script_clock() -> f64;
    }

    pub(super) struct Guest(u32);

    impl Guest {
        pub(super) fn new() -> Result<Guest, String> {
            // SAFETY: the host's, which takes no pointer.
            match unsafe { script_guest() } {
                0 => Err("the host has no script sandbox (yet): ready it first (the web's `runtime.scripts()`, or `runtime.open`)".into()),
                u32::MAX => Err("the host's script sandbox would not start".into()),
                guest => Ok(Guest(guest)),
            }
        }

        /// (No deadline: the host cannot keep one.)
        pub(super) fn ask(&mut self, request: &[u8], _within: Duration) -> Result<Vec<u8>, String> {
            // SAFETY: the host reads `request.len()` bytes at `request`, which are there.
            let len = unsafe { script_ask(self.0, request.as_ptr(), request.len()) };
            if len == u32::MAX {
                return Err("the host's sandbox stopped".into());
            }
            let mut answer = vec![0; len as usize];
            // SAFETY: the host writes the answer it gave the length of, which `answer` has room for.
            unsafe { script_answer(self.0, answer.as_mut_ptr()) };
            Ok(answer)
        }
    }

    impl Drop for Guest {
        fn drop(&mut self) {
            // SAFETY: the host's, given the number it gave.
            unsafe { script_drop(self.0) }
        }
    }

    pub(super) fn now() -> Duration {
        // SAFETY: the host's, which takes nothing.
        Duration::from_secs_f64(unsafe { script_clock() }.max(0.0) / 1000.0)
    }
}

/// Bytecode of `source`, compiled in a guest, or Luau's word on why it does not compile.
// ponytail: a guest for each source (a few milliseconds); one kept for the process if a
// file of many scripts loads slowly.
pub fn compile(source: &str) -> Result<Vec<u8>, String> {
    let mut out = Out::default();
    out.u8(COMPILE);
    out.str(source);
    let answer = Guest::new()?.ask(&out.0, SETUP).map_err(|e| format!("the script sandbox stopped: {e}"))?;
    let mut r = In(&answer);
    match r.u8() {
        0 => Ok(r.bytes().to_vec()),
        _ => Err(r.str().to_string()),
    }
}

/// What an answer carries past its value: nothing more, what an action wrote, what a draw drew.
enum Exchange<'a> {
    None,
    Board(&'a mut Board),
    Drawn(&'a mut Vec<Drawn>),
}

/// The scripts of one instance and of those nested in it, run in a guest: the same as `script::Vm`, whose calls this
/// passes on, with the host's policy asked here (once for each user, as there).
pub(crate) struct Vm {
    /// None where it could not be made, or once it has trapped (said once).
    guest: Option<Guest>,
    /// Whether the host lets each user's script run, by seat, as it said when first asked; and
    /// the seat whose calls these are.
    asked: HashMap<u64, HashMap<usize, bool>>,
    seat: u64,
    pub(crate) said: Arc<Mutex<Said>>,
    /// The file's limits; what the guest held when it last said; the time its calls took in
    /// this frame, in nanoseconds.
    limits: Arc<Limits>,
    held: usize,
    spent: u64,
}

impl Drop for Vm {
    fn drop(&mut self) {
        self.limits.held.fetch_sub(self.held, Relaxed);
    }
}

impl Vm {
    pub(crate) fn new(limits: Arc<Limits>) -> Vm {
        let said = Arc::new(Mutex::new(Said::default()));
        let guest = Guest::new().map_err(|e| keep(&said, format!("scripts: the sandbox could not be made: {e}"))).ok();
        Vm { guest, asked: HashMap::new(), seat: 0, said, limits, held: 0, spent: 0 }
    }

    pub(crate) fn said(&mut self, what: String) {
        keep(&self.said, what);
    }

    pub(crate) fn sit(&mut self, seat: u64) {
        self.seat = seat;
        lock(&self.said).seat = seat;
    }

    pub(crate) fn new_frame(&mut self) {
        self.spent = 0;
    }

    pub(crate) fn out_of_frame(&self) -> bool {
        let frame = self.limits.frame.load(Relaxed);
        frame > 0 && self.spent >= frame
    }

    /// Whether `user`'s script is off: the host did not let it run, the guest could not make
    /// its `self`, or there is no guest (it trapped, or was never made).
    pub(crate) fn off(&self, user: usize) -> bool {
        self.guest.is_none() || self.runs(user) == Some(false)
    }

    fn runs(&self, user: usize) -> Option<bool> {
        self.asked.get(&self.seat)?.get(&user).copied()
    }

    /// The seat's instance goes, and its `self`s in the guest with it.
    pub(crate) fn leave(&mut self) {
        if self.asked.remove(&self.seat).is_some() {
            let out = self.request(LEAVE, 0, "");
            self.exchange(0, out, Exchange::None);
        }
    }

    /// Whether `user` has been seen before, if the host lets its script run.
    fn first(&mut self, user: usize, name: &str, allowed: &dyn Fn() -> Result<(), &'static str>) -> Option<bool> {
        if let Some(runs) = self.runs(user) {
            return runs.then_some(false);
        }
        let runs = allowed().map_err(|why| self.said(format!("{name}: {why}"))).is_ok();
        self.asked.entry(self.seat).or_default().insert(user, runs);
        runs.then_some(true)
    }

    /// A request's beginning: what it asks, and the limits the guest is to keep to (the
    /// time limit, and what memory the file's budget leaves this instance).
    fn request(&self, op: u8, user: usize, name: &str) -> Out {
        let others = self.limits.held.load(Relaxed).saturating_sub(self.held);
        let mut out = Out::default();
        out.u8(op);
        out.u64(self.limits.call.load(Relaxed));
        // (No more than its instances' in any case, nor than the guest can hold.)
        let most = super::MEMORY_LIMIT.saturating_mul(self.asked.len().max(1)).min(super::FILE_MEMORY);
        out.u64(self.limits.memory.load(Relaxed).saturating_sub(others).min(most) as u64);
        out.u64(self.seat);
        out.u32(user as u32);
        out.str(name);
        out
    }

    /// The guest's answer to `request`: what it gave back, with what it holds counted for the
    /// file and what it said kept. Past the guest's deadline (twice its time limit, and a
    /// little), or anything else that traps, it is done with.
    /// (For an action, its board takes what the guest says the script wrote and fired: no more
    /// of them than the view model has Properties; for a draw, what it drew.)
    fn exchange(&mut self, user: usize, request: Out, more: Exchange) -> Option<Value> {
        let began = now();
        let call = Duration::from_nanos(self.limits.call.load(Relaxed));
        // (And what it takes to go through all that is held for what may go, which any may do:
        // 4 ms a megabyte of small tables, on an Apple M4.)
        let within = call * 2 + TICK * 4 + TICK * 2 * (self.held >> 20) as u32;
        let answer = self.guest.as_mut()?.ask(&request.0, within);
        self.spent += now().saturating_sub(began).as_nanos() as u64;
        let answer = match answer {
            Ok(answer) => answer,
            Err(e) => {
                self.guest = None;
                self.limits.held.fetch_sub(std::mem::take(&mut self.held), Relaxed);
                self.said(format!("scripts: stopped, their sandbox trapped ({e})"));
                return None;
            }
        };
        let mut r = In(&answer);
        let value = r.value();
        if let Exchange::Drawn(drawn) = more {
            *drawn = r.drawn();
        } else if let Exchange::Board(board) = more {
            // (No more of either than the view model has Properties: a guest that says more is
            // done with, as one that traps.)
            let most = board.values.len() as u32;
            let writes = r.u32();
            for _ in 0..writes.min(most) {
                let field = r.str().into();
                board.writes.extend(r.value().map(|value| (field, value)));
            }
            let fired = if writes > most { u32::MAX } else { r.u32() };
            if fired > most {
                self.guest = None;
                self.limits.held.fetch_sub(std::mem::take(&mut self.held), Relaxed);
                self.said("scripts: stopped, their sandbox answered more than it was asked".into());
                return None;
            }
            for _ in 0..fired {
                board.fired.push(r.str().into());
            }
        }
        // (No more than its memory can be: a guest that lies is not let take the file's budget.)
        let now = r.u64().min(GUEST_MEMORY as u64) as usize;
        self.limits.held.fetch_add(now, Relaxed);
        self.limits.held.fetch_sub(std::mem::replace(&mut self.held, now), Relaxed);
        for _ in (0..r.u32()).take(KEPT) {
            let what = r.str().to_string();
            self.said(what);
        }
        // (A `self` the guest could not make: asked no more, as the host's refusal.)
        if r.u8() != 0 {
            self.asked.entry(self.seat).or_default().insert(user, false);
        }
        value
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn call(
        &mut self,
        user: usize,
        name: &str,
        bytecode: &[u8],
        inputs: &[(Arc<str>, Value)],
        method: &str,
        value: Value,
        allowed: &dyn Fn() -> Result<(), &'static str>,
    ) -> Option<Value> {
        let mut out = self.made(CALL, user, name, bytecode, inputs, allowed)?;
        out.str(method);
        out.value(Some(&value));
        self.exchange(user, out, Exchange::None)
    }

    pub(crate) fn act(
        &mut self,
        user: usize,
        name: &str,
        bytecode: &[u8],
        inputs: &[(Arc<str>, Value)],
        board: &mut Board,
        allowed: &dyn Fn() -> Result<(), &'static str>,
    ) {
        let Some(mut out) = self.made(ACT, user, name, bytecode, inputs, allowed) else { return };
        out.board(&board.values);
        self.exchange(user, out, Exchange::Board(board));
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw(
        &mut self,
        user: usize,
        name: &str,
        bytecode: &[u8],
        inputs: &[(Arc<str>, Value)],
        seconds: f32,
        allowed: &dyn Fn() -> Result<(), &'static str>,
    ) -> Vec<Drawn> {
        let Some(mut out) = self.made(DRAW, user, name, bytecode, inputs, allowed) else { return Vec::new() };
        out.u32(seconds.to_bits());
        let mut drawn = Vec::new();
        self.exchange(user, out, Exchange::Drawn(&mut drawn));
        drawn
    }

    pub(crate) fn size(
        &mut self,
        user: usize,
        name: &str,
        bytecode: &[u8],
        inputs: &[(Arc<str>, Value)],
        resize: Option<(f32, f32)>,
        allowed: &dyn Fn() -> Result<(), &'static str>,
    ) -> Option<(f32, f32)> {
        let mut out = self.made(SIZE, user, name, bytecode, inputs, allowed)?;
        let (w, h) = resize.unwrap_or_default();
        out.u8(u8::from(resize.is_some()));
        out.u32(w.to_bits());
        out.u32(h.to_bits());
        let mut drawn = Vec::new();
        self.exchange(user, out, Exchange::Drawn(&mut drawn));
        // (Kept as the guest keeps it: the answer is not trusted.)
        let side = |v: f32| if v.is_finite() { v.max(0.0) } else { 0.0 };
        drawn.pop().and_then(|d| Some((side(*d.verbs.first()?), side(*d.verbs.get(1)?))))
    }

    pub(crate) fn effect(
        &mut self,
        user: usize,
        name: &str,
        bytecode: &[u8],
        inputs: &[(Arc<str>, Value)],
        verbs: &[f32],
        allowed: &dyn Fn() -> Result<(), &'static str>,
    ) -> Option<Vec<f32>> {
        let mut out = self.made(EFFECT, user, name, bytecode, inputs, allowed)?;
        out.u32(verbs.len() as u32);
        verbs.iter().for_each(|n| out.u32(n.to_bits()));
        // (And its inputs each time, which it sets on its `self`.)
        out.inputs(inputs);
        let mut drawn = Vec::new();
        self.exchange(user, out, Exchange::Drawn(&mut drawn));
        drawn.pop().map(|d| d.verbs)
    }

    /// A request that calls `user`'s script, where the host lets it run: the bytecode and the
    /// inputs that make its `self`, the first time only.
    fn made(
        &mut self,
        op: u8,
        user: usize,
        name: &str,
        bytecode: &[u8],
        inputs: &[(Arc<str>, Value)],
        allowed: &dyn Fn() -> Result<(), &'static str>,
    ) -> Option<Out> {
        let first = self.first(user, name, allowed)?;
        let mut out = self.request(op, user, name);
        out.bytes(if first { bytecode } else { &[] });
        out.inputs(if first { inputs } else { &[] });
        Some(out)
    }

    pub(crate) fn feed(&mut self, user: usize, name: &str, inputs: &[(Arc<str>, Value)]) {
        if self.runs(user) == Some(true) {
            let mut out = self.request(FEED, user, name);
            out.inputs(inputs);
            self.exchange(user, out, Exchange::None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A guest past its deadline (here, a source that takes it far longer than one epoch to
    /// compile, given none) traps; its instance's scripts are done with, and say so.
    #[test]
    fn a_guest_past_its_deadline_traps_and_is_done_with() {
        let limits = Arc::new(Limits::default());
        limits.call.store(0, Relaxed);
        let mut vm = Vm::new(limits.clone());
        let mut out = Out::default();
        out.u8(COMPILE);
        out.str(&"local a = { 1, 2, 3 }\n".repeat(200_000));
        let at = std::time::Instant::now();
        assert_eq!(vm.exchange(0, out, Exchange::None), None);
        assert!(at.elapsed() < Duration::from_millis(500), "{:?}", at.elapsed());
        assert!(vm.guest.is_none() && vm.held == 0);
        let said = lock(&vm.said).take();
        assert_eq!(said, ["scripts: stopped, their sandbox trapped (wasm trap: interrupt)"]);
        assert_eq!(vm.call(0, "f", &[], &[], "convert", Value::Number(1.0), &|| Ok(())), None);
    }
}
