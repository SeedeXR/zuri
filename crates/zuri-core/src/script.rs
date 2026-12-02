//! Luau scripts (docs/dev/scripting.md): a ScriptAsset's source is compiled when the file
//! is loaded, and an instance runs it in a VM of its own, every call within a time limit
//! and the VM within a memory limit. What crosses between Zuri and a script is a `Value`,
//! copied in and out: a script never holds a reference into the scene. With
//! `scripting-isolated`, Luau runs inside a WebAssembly sandbox instead (`isolated`).

#[cfg(feature = "scripting")]
use std::sync::atomic::Ordering;
use std::sync::atomic::{AtomicU64, AtomicUsize};
use std::sync::{Arc, Mutex};
use std::time::Duration;
#[cfg(feature = "scripting")]
use std::{collections::HashMap, time::Instant};

#[cfg(feature = "scripting")]
use mlua::{Function, Lua, LuaOptions, StdLib, Table, VmState};

#[cfg(feature = "scripting-isolated")]
mod isolated;
/// What runs an instance's scripts: Luau in the sandbox, where the build has it, or Luau.
#[cfg(feature = "scripting-isolated")]
pub(crate) use isolated::Vm as Scripts;
#[cfg(not(feature = "scripting-isolated"))]
pub(crate) use Vm as Scripts;

/// What a script is given and gives back.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// A number; a color is one too, `0xAARRGGBB` (as Rive's scripts have it).
    Number(f64),
    Bool(bool),
    Text(Arc<str>),
}

/// A script's inputs, each a field of its `self` by name.
pub type Inputs = Vec<(Arc<str>, Value)>;

/// What a script's signature signs: `ZuriScript/1`, a zero byte, the length of its name
/// (4 bytes, little-endian), its name, its source. (The length, so that no name and source
/// sign as another split of the same bytes.)
pub fn signed(name: &str, code: &str) -> Vec<u8> {
    let length = (name.len() as u32).to_le_bytes();
    [b"ZuriScript/1".as_slice(), &[0], &length, name.as_bytes(), code.as_bytes()].concat()
}

/// Bytecode of `source`, or Luau's word on why it does not compile.
#[cfg(not(feature = "scripting-isolated"))]
pub fn compile(source: &str) -> Result<Vec<u8>, String> {
    luau_compile(source)
}
#[cfg(feature = "scripting-isolated")]
pub use isolated::compile;

#[cfg(feature = "scripting")]
fn luau_compile(source: &str) -> Result<Vec<u8>, String> {
    mlua::chunk::Compiler::new().compile(source).map_err(|e| e.to_string())
}

/// How long one call may run (Rive's default), unless the host says (`File::set_script_limits`).
pub const TIME_LIMIT: Duration = Duration::from_millis(200);
/// How much memory an instance's scripts may hold together.
pub const MEMORY_LIMIT: usize = 16 << 20;
/// How much all of a file's instances' scripts may hold, unless the host says.
pub const FILE_MEMORY: usize = 64 << 20;

/// What a host says of a file's scripts (`File::set_script_limits`), shared by the VMs of
/// its instances.
pub(crate) struct Limits {
    /// A call's time limit, and an instance's for a frame (0: none), in nanoseconds.
    pub(crate) call: AtomicU64,
    pub(crate) frame: AtomicU64,
    /// What all the file's VMs may hold, and what they hold.
    pub(crate) memory: AtomicUsize,
    held: AtomicUsize,
}

impl Default for Limits {
    fn default() -> Limits {
        let call = TIME_LIMIT.as_nanos() as u64;
        Limits { call: AtomicU64::new(call), frame: AtomicU64::new(0), memory: AtomicUsize::new(FILE_MEMORY), held: AtomicUsize::new(0) }
    }
}
/// How many messages are kept for the host to read.
const KEPT: usize = 32;

/// The VM of one instance: each user of a script (a Bind) has a `self` of its own.
#[cfg(feature = "scripting")]
pub(crate) struct Vm {
    lua: Lua,
    /// When the call that runs ends, in nanoseconds from `start`.
    deadline: Arc<AtomicU64>,
    start: Instant,
    /// By user: its `self`, or none where it could not be made (said once).
    selves: HashMap<usize, Option<Table>>,
    /// What went wrong, and what the scripts printed, oldest first, for the host.
    pub(crate) said: Arc<Mutex<Vec<String>>>,
    /// The file's limits; what this VM held at its last count; when the call that runs
    /// began; and the time its calls took in this frame, in nanoseconds.
    limits: Arc<Limits>,
    held: usize,
    began: Instant,
    spent: u64,
}

#[cfg(feature = "scripting")]
impl Drop for Vm {
    fn drop(&mut self) {
        self.limits.held.fetch_sub(self.held, Ordering::Relaxed);
    }
}

#[cfg(feature = "scripting")]
impl Vm {
    pub(crate) fn new(limits: Arc<Limits>) -> Vm {
        // The libraries Rive opens, less `os`; no `coroutine` or `debug`; the sandbox.
        let libs = StdLib::TABLE | StdLib::STRING | StdLib::UTF8 | StdLib::BIT | StdLib::MATH | StdLib::BUFFER;
        let lua = Lua::new_with(libs, LuaOptions::new()).expect("the libraries Zuri asks for are Luau's");
        let (start, deadline) = (Instant::now(), Arc::new(AtomicU64::new(0)));
        let past = deadline.clone();
        lua.set_interrupt(move |_| match start.elapsed().as_nanos() as u64 > past.load(Ordering::Relaxed) {
            true => Err(mlua::Error::runtime("the script ran past its time limit")),
            false => Ok(VmState::Continue),
        });
        let said = Arc::new(Mutex::new(Vec::new()));
        // What a script prints is the host's to read, not the process's output (which
        // may be a protocol's: `zuri mcp`); and a script may ask how much memory is held,
        // not stop or drive the collector the instance's other scripts share.
        // (Neither fails on a fresh Luau state.)
        let printed = said.clone();
        let print = lua.create_function(move |_, said: mlua::Variadic<mlua::Value>| {
            let words: Vec<String> = said.iter().map(|value| value.to_string().unwrap_or_default()).collect();
            keep(&printed, format!("print: {}", words.join("\t")));
            Ok(())
        });
        let count = lua.create_function(|lua, what: Option<String>| match what.as_deref().unwrap_or("count") {
            "count" => Ok(lua.used_memory() as f64 / 1024.0),
            _ => Err(mlua::Error::runtime("collectgarbage: only \"count\"")),
        });
        if let (Ok(print), Ok(count)) = (print, count) {
            let _ = lua.globals().set("print", print);
            let _ = lua.globals().set("collectgarbage", count);
        }
        // No reaching for the environments of the functions that called: Luau's own advice,
        // and it keeps the sandbox's fast paths on (a script has its globals, and Luau's).
        // Nor for other code: mlua (since 0.11) opens `loadstring` and `require` of its own.
        for reach in ["getfenv", "setfenv", "loadstring", "require"] {
            let _ = lua.globals().set(reach, mlua::Value::Nil);
        }
        let _ = lua.sandbox(true);
        let _ = lua.set_memory_limit(MEMORY_LIMIT);
        Vm { lua, deadline, start, selves: HashMap::new(), said, limits, held: 0, began: start, spent: 0 }
    }

    pub(crate) fn said(&mut self, what: String) {
        keep(&self.said, what);
    }

    /// Before Luau runs: the time limit, from now, and what memory this VM may hold: what
    /// the file's budget leaves it, and no more than an instance's.
    fn timed(&mut self) {
        self.began = Instant::now();
        let call = self.limits.call.load(Ordering::Relaxed);
        self.deadline.store(self.start.elapsed().as_nanos() as u64 + call, Ordering::Relaxed);
        let others = self.limits.held.load(Ordering::Relaxed).saturating_sub(self.held);
        let left = self.limits.memory.load(Ordering::Relaxed).saturating_sub(others).min(MEMORY_LIMIT);
        let _ = self.lua.set_memory_limit(left.max(self.lua.used_memory()));
    }

    /// After Luau ran: what this VM holds now, counted for the file, and the time it took.
    fn counted(&mut self) {
        self.spent += self.began.elapsed().as_nanos() as u64;
        // (Grown by more than a megabyte: what is garbage is let go first, so that what is
        // counted for the file is what is held.)
        if self.lua.used_memory() > self.held + (1 << 20) {
            let _ = self.lua.gc_collect();
        }
        let now = self.lua.used_memory();
        if now > self.held {
            self.limits.held.fetch_add(now - self.held, Ordering::Relaxed);
        } else {
            self.limits.held.fetch_sub(self.held - now, Ordering::Relaxed);
        }
        self.held = now;
    }

    /// A frame begins: its time is to spend again.
    pub(crate) fn new_frame(&mut self) {
        self.spent = 0;
    }

    /// Whether this frame's time for scripts, where the host gave one, is spent: a call is
    /// then put off to the next frame.
    pub(crate) fn out_of_frame(&self) -> bool {
        let frame = self.limits.frame.load(Ordering::Relaxed);
        frame > 0 && self.spent >= frame
    }

    /// After a call that failed: `user`'s script, if that call ran past its time limit, is
    /// turned off, so that a script that does not end costs one time limit, not one a call.
    // ponytail: as for `init`, a machine that is only slow turns it off too; tried again
    // after a while if that comes up.
    fn timed_out(&mut self, user: usize) -> &'static str {
        if self.start.elapsed().as_nanos() as u64 <= self.deadline.load(Ordering::Relaxed) {
            return "";
        }
        self.selves.insert(user, None);
        " (turned off)"
    }

    /// `value` as Luau has it.
    fn luau(&self, value: &Value) -> mlua::Result<mlua::Value> {
        Ok(match value {
            Value::Number(n) => mlua::Value::Number(*n),
            Value::Bool(b) => mlua::Value::Boolean(*b),
            Value::Text(text) => mlua::Value::String(self.lua.create_string(&**text)?),
        })
    }

    /// The `self` of `user`, made from `bytecode` the first time: the script's top level
    /// gives back a function, which is called with a context and gives back `self`; its
    /// `inputs` are set on it as fields; then `init`, which turns the script off for this
    /// user by giving back false.
    fn this(
        &mut self,
        user: usize,
        name: &str,
        bytecode: &[u8],
        inputs: &[(Arc<str>, Value)],
        allowed: &dyn Fn() -> std::result::Result<(), &'static str>,
    ) -> Option<Table> {
        if let Some(made) = self.selves.get(&user) {
            return made.clone();
        }
        // (What the host lets run: said once, and the script is off for this user.)
        if let Err(why) = allowed() {
            self.said(format!("{name}: {why}"));
            self.selves.insert(user, None);
            return None;
        }
        self.timed();
        let made = (|| {
            // (Each user's globals are its own, over Luau's: a fresh table that reads through.)
            let env = self.lua.create_table()?;
            let globals = self.lua.create_table()?;
            globals.set("__index", self.lua.globals())?;
            env.set_metatable(Some(globals))?;
            let make: Function = self.lua.load(bytecode).set_name(name).set_mode(mlua::chunk::ChunkMode::Binary).set_environment(env).eval()?;
            let context = self.lua.create_table()?;
            let this: Table = make.call(context.clone())?;
            for (field, value) in inputs {
                this.set(&**field, self.luau(value)?)?;
            }
            let init: Option<Function> = this.get("init")?;
            match init.map(|init| init.call::<mlua::Value>((this.clone(), context))).transpose()? {
                Some(mlua::Value::Boolean(false)) => Err(mlua::Error::runtime("its init gave back false")),
                _ => Ok(this),
            }
        })();
        self.counted();
        // ponytail: one that could not be made is not tried again, though it ran out of time
        // only because the machine was slow: a slow `init` would cost each change. Tried
        // again after a while if that comes up.
        let made = made.map_err(|e| self.said(format!("{name}: {e}"))).ok();
        self.selves.insert(user, made.clone());
        made
    }

    /// What `user`'s script gives back from its `method` for `value`: none where it has no
    /// such method, fails, runs past its time limit, or gives back what is not a Value.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn call(
        &mut self,
        user: usize,
        name: &str,
        bytecode: &[u8],
        inputs: &[(Arc<str>, Value)],
        method: &str,
        value: Value,
        allowed: &dyn Fn() -> std::result::Result<(), &'static str>,
    ) -> Option<Value> {
        let this = self.this(user, name, bytecode, inputs, allowed)?;
        self.timed();
        let out = (|| {
            let Some(method) = this.get::<Option<Function>>(method)? else { return Ok(None) };
            Ok(match method.call::<mlua::Value>((this, self.luau(&value)?))? {
                mlua::Value::Number(n) => Some(Value::Number(n)),
                mlua::Value::Integer(n) => Some(Value::Number(n as f64)),
                mlua::Value::Boolean(b) => Some(Value::Bool(b)),
                mlua::Value::String(text) => Some(Value::Text(text.to_string_lossy().into())),
                _ => None,
            })
        })();
        self.counted();
        // (One that catches its time limit with `pcall` gets it again as it goes on: Luau's
        // interrupt comes back while time is past, so the call fails all the same.)
        out.unwrap_or_else(|e: mlua::Error| {
            let off = self.timed_out(user);
            self.said(format!("{name}: {method}: {e}{off}"));
            None
        })
    }

    /// Sets `user`'s inputs, which have changed, on its `self`, where it has been made, and
    /// calls its `update`.
    pub(crate) fn feed(&mut self, user: usize, name: &str, inputs: &[(Arc<str>, Value)]) {
        let Some(Some(this)) = self.selves.get(&user).cloned() else { return };
        self.timed();
        let fed = (|| {
            for (field, value) in inputs {
                this.set(&**field, self.luau(value)?)?;
            }
            match this.get::<Option<Function>>("update")? {
                Some(update) => update.call::<()>(this),
                None => Ok(()),
            }
        })();
        self.counted();
        if let Err(e) = fed {
            let off = self.timed_out(user);
            self.said(format!("{name}: update: {e}{off}"));
        }
    }
}

/// Keeps `what` for the host, up to `KEPT` messages.
fn keep(said: &Mutex<Vec<String>>, what: String) {
    let mut said = said.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if said.len() < KEPT {
        said.push(what);
    }
}

/// The Luau guest's one entry (`crates/zuri-luau-guest`, for `scripting-isolated`): a
/// request from the host (`isolated`), and what this gives back. A guest is one instance's,
/// so it has one VM, whose limits are what the host says with each call (the time limit,
/// and the memory the file's budget leaves it), and what it holds goes back with each.
#[cfg(feature = "scripting")]
#[doc(hidden)]
pub fn serve(request: &[u8]) -> Vec<u8> {
    thread_local!(static VM: std::cell::RefCell<Option<Vm>> = const { std::cell::RefCell::new(None) });
    let (mut r, mut out) = (In(request), Out::default());
    let op = r.u8();
    if op == COMPILE {
        match luau_compile(r.str()) {
            Ok(code) => (out.u8(0), out.bytes(&code)),
            Err(e) => (out.u8(1), out.str(&e)),
        };
        return out.0;
    }
    VM.with_borrow_mut(|vm| {
        let vm = vm.get_or_insert_with(|| Vm::new(Arc::default()));
        vm.limits.call.store(r.u64(), Ordering::Relaxed);
        vm.limits.memory.store(r.u64() as usize, Ordering::Relaxed);
        let (user, name) = (r.u32() as usize, r.str());
        let back = if op == CALL {
            let (bytecode, inputs, method) = (r.bytes(), r.inputs(), r.str());
            let value = r.value().unwrap_or(Value::Number(0.0));
            vm.call(user, name, bytecode, &inputs, method, value, &|| Ok(()))
        } else {
            vm.feed(user, name, &r.inputs());
            None
        };
        out.value(back.as_ref());
        out.u64(vm.held as u64);
        let said = std::mem::take(&mut *vm.said.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
        out.u32(said.len() as u32);
        said.iter().for_each(|what| out.str(what));
    });
    out.0
}

/// What the host asks the guest (`serve`): to compile a source; to call a user's script; to
/// feed it.
const COMPILE: u8 = 0;
const CALL: u8 = 1;
#[cfg(feature = "scripting-isolated")]
const FEED: u8 = 2;

/// What the host and the guest send each other: numbers little-endian; a string, or bytes,
/// after its length (4 bytes); a value after its kind (0 none, 1 number, 2 bool, 3 text).
#[derive(Default)]
struct Out(Vec<u8>);

impl Out {
    fn u8(&mut self, n: u8) {
        self.0.push(n);
    }
    fn u32(&mut self, n: u32) {
        self.0.extend(n.to_le_bytes());
    }
    fn u64(&mut self, n: u64) {
        self.0.extend(n.to_le_bytes());
    }
    fn bytes(&mut self, bytes: &[u8]) {
        self.u32(bytes.len() as u32);
        self.0.extend(bytes);
    }
    fn str(&mut self, text: &str) {
        self.bytes(text.as_bytes());
    }
    fn value(&mut self, value: Option<&Value>) {
        match value {
            None => self.u8(0),
            Some(Value::Number(n)) => (self.u8(1), self.u64(n.to_bits())).1,
            Some(Value::Bool(b)) => (self.u8(2), self.u8(*b as u8)).1,
            Some(Value::Text(text)) => (self.u8(3), self.str(text)).1,
        }
    }
    #[cfg(feature = "scripting-isolated")]
    fn inputs(&mut self, inputs: &[(Arc<str>, Value)]) {
        self.u32(inputs.len() as u32);
        for (field, value) in inputs {
            self.str(field);
            self.value(Some(value));
        }
    }
}

/// Reads what `Out` wrote. Past the end, or where it is not what it should be, a zero, an
/// empty string, no value: what the guest gives back is not trusted.
struct In<'a>(&'a [u8]);

impl<'a> In<'a> {
    fn take(&mut self, n: usize) -> &'a [u8] {
        let (taken, rest) = self.0.split_at(n.min(self.0.len()));
        self.0 = rest;
        taken
    }
    fn u8(&mut self) -> u8 {
        self.take(1).first().copied().unwrap_or(0)
    }
    fn u32(&mut self) -> u32 {
        self.take(4).try_into().map_or(0, u32::from_le_bytes)
    }
    fn u64(&mut self) -> u64 {
        self.take(8).try_into().map_or(0, u64::from_le_bytes)
    }
    fn bytes(&mut self) -> &'a [u8] {
        let n = self.u32() as usize;
        self.take(n)
    }
    fn str(&mut self) -> &'a str {
        std::str::from_utf8(self.bytes()).unwrap_or("")
    }
    fn value(&mut self) -> Option<Value> {
        match self.u8() {
            1 => Some(Value::Number(f64::from_bits(self.u64()))),
            2 => Some(Value::Bool(self.u8() != 0)),
            3 => Some(Value::Text(self.str().into())),
            _ => None,
        }
    }
    #[cfg(feature = "scripting")]
    fn inputs(&mut self) -> Inputs {
        (0..self.u32()).map_while(|_| Some((self.str().into(), self.value()?))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is read X    /// nothing: a guest's answer cannot make the host read out of bounds or panic.
    #[test]
    fn a_short_or_lying_answer_reads_as_nothing() {
        let mut r = In(&[3, 255, 255, 255, 255, b'a']);
        assert_eq!(r.value(), Some(Value::Text("a".into())));
        assert_eq!((r.u8(), r.u32(), r.u64(), r.str(), r.value()), (0, 0, 0, "", None));
        let mut out = Out::default();
        out.value(Some(&Value::Text("hé".into())));
        out.value(Some(&Value::Number(-0.5)));
        out.value(Some(&Value::Bool(true)));
        let mut r = In(&out.0);
        assert_eq!([r.value(), r.value(), r.value()], [Some(Value::Text("hé".into())), Some(Value::Number(-0.5)), Some(Value::Bool(true))]);
    }
}
