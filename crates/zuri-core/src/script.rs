//! Luau scripts (docs/dev/scripting.md): a ScriptAsset's source is compiled when the file
//! is loaded, and an instance runs it in a VM that it shares with those nested in it
//! (`Seat`) and no other, every call within a time limit
//! and the VM within a memory limit. What crosses between Zuri and a script is a `Value`,
//! copied in and out: a script never holds a reference into the scene. With
//! `scripting-isolated`, Luau runs inside a WebAssembly sandbox instead (`isolated`); with
//! `scripting-hosted` (the web), in one the host gives.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;
#[cfg(feature = "scripting")]
use std::time::Instant;

#[cfg(feature = "scripting")]
use mlua::{Function, Lua, LuaOptions, StdLib, Table, VmState};

#[cfg(guest)]
mod isolated;
/// What runs an instance's scripts: Luau in the sandbox, where the build has it, or Luau.
#[cfg(guest)]
pub(crate) use isolated::Vm as Scripts;
#[cfg(not(guest))]
pub(crate) use Vm as Scripts;

/// The VM that an instance and all that is nested in it run their scripts in, made when one is
/// first called (half a megabyte: too much for each copy in a list), and the seats given in it.
struct Shared {
    limits: Arc<Limits>,
    vm: OnceLock<Mutex<Scripts>>,
    seats: AtomicU64,
}

/// An instance's place in that VM: its scripts' `self`s are its own there, and go with it.
pub(crate) struct Seat {
    shared: Arc<Shared>,
    at: u64,
}

impl Seat {
    /// The first of a VM: the instance's that a host holds.
    pub(crate) fn new(limits: Arc<Limits>) -> Seat {
        Seat { shared: Arc::new(Shared { limits, vm: OnceLock::new(), seats: AtomicU64::new(1) }), at: 0 }
    }

    /// One for an instance nested in this one's.
    pub(crate) fn beside(&self) -> Seat {
        Seat { shared: self.shared.clone(), at: self.shared.seats.fetch_add(1, Ordering::Relaxed) }
    }

    /// The VM, where a script has been called in it, for this seat's next calls.
    pub(crate) fn made(&self) -> Option<MutexGuard<'_, Scripts>> {
        let mut vm = self.shared.vm.get()?.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        vm.sit(self.at);
        Some(vm)
    }

    pub(crate) fn vm(&self) -> MutexGuard<'_, Scripts> {
        self.shared.vm.get_or_init(|| Mutex::new(Scripts::new(self.shared.limits.clone())));
        self.made().expect("made above")
    }

    /// A frame begins, for the instance a host holds and so for all in it: its time for scripts
    /// is to spend again.
    pub(crate) fn new_frame(&self) {
        if let Some(mut vm) = (self.at == 0).then(|| self.made()).flatten() {
            vm.new_frame();
        }
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        // (The last one out takes the VM with it.)
        if Arc::strong_count(&self.shared) > 1 {
            if let Some(mut vm) = self.made() {
                vm.leave();
            }
        }
    }
}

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

/// What a script that acts is given of the view model and gives back: each Property's name, its
/// kind (a Property's `ty`: 0 a number, 1 a bool, 2 a trigger, 3 a color, 4 a string, 5 an
/// enum) and its value (a color as a number, an enum's Option by name); then what the script
/// wrote to them, by name, and the triggers it fired.
#[derive(Default, Debug)]
pub struct Board {
    pub values: Vec<(Arc<str>, u8, Value)>,
    pub writes: Vec<(Arc<str>, Value)>,
    pub fired: Vec<Arc<str>>,
}

/// A path a script drew (`renderer:drawPath`): its verbs, each a number followed by its
/// points' coordinates (0 move, 1 line, 2 quad, 3 cubic, 4 close), and its paint: filled or
/// stroked, its color (0xAARRGGBB), the stroke's thickness, cap and join (0 butt or miter, 1
/// round, 2 square or bevel).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drawn {
    pub verbs: Vec<f32>,
    pub stroke: bool,
    pub color: u32,
    pub thickness: f32,
    pub cap: u8,
    pub join: u8,
}

/// The most paths a draw gives (the rest are left out), and the most numbers in one path.
pub const DRAWN: usize = 4096;
pub(crate) const VERBS: usize = 1 << 18;

/// The Luau that keeps `string.find` and `string.split` to searches that end: each looks for a
/// text at every place of another in one call, which the time limit does not see (Luau
/// interrupts its patterns, not this), and long ones would take minutes.
#[cfg(feature = "scripting")]
const SEARCHING: &str = r##"
local find, split = string.find, string.split
local function ends(s, what)
  if type(s) == "string" and type(what) == "string" and (#s - #what) * #what > 2e9 then
    error("the texts are too long to look for one in the other", 3)
  end
end
string.find = function(s, what, ...)
  ends(s, what)
  return find(s, what, ...)
end
string.split = function(s, by, ...)
  ends(s, by)
  return split(s, by, ...)
end
"##;

/// The Luau that gives scripts `Vector`, `Path` and `Paint` (Rive's shape: `Vector.xy(x, y)`;
/// `Path.new()`, its `moveTo`, `lineTo`, `quadTo`, `cubicTo`, `close` and `reset`; `Paint.new()`
/// and `Paint.with{ style, color, thickness, cap, join }`), and a renderer that keeps what is
/// drawn (`drawPath(path, paint)`) for the runtime to read after a node's `draw`.
#[cfg(feature = "scripting")]
const DRAWING: &str = r##"
return function()
  local Vector = {}
  function Vector.xy(x, y) return { x = x, y = y } end
  local Path = {}
  Path.__index = Path
  function Path.new() return setmetatable({ cmds = {} }, Path) end
  local function put(path, verb, ...)
    local c = path.cmds
    c[#c + 1] = verb
    for i = 1, select("#", ...) do
      local p = select(i, ...)
      c[#c + 1] = p.x
      c[#c + 1] = p.y
    end
  end
  function Path:moveTo(p) put(self, 0, p) end
  function Path:lineTo(p) put(self, 1, p) end
  function Path:quadTo(c, p) put(self, 2, c, p) end
  function Path:cubicTo(a, b, p) put(self, 3, a, b, p) end
  function Path:close() put(self, 4) end
  function Path:reset() self.cmds = {} end
  local Paint = {}
  Paint.__index = Paint
  function Paint.new() return setmetatable({ style = "fill", color = 0xff000000, thickness = 1, cap = "butt", join = "miter" }, Paint) end
  function Paint.with(fields)
    local paint = Paint.new()
    for field, value in pairs(fields) do paint[field] = value end
    return paint
  end
  local function renderer()
    local drawn = {}
    local r = {}
    function r:drawPath(path, paint)
      drawn[#drawn + 1] = { cmds = table.clone(path.cmds), style = paint.style, color = paint.color, thickness = paint.thickness, cap = paint.cap, join = paint.join }
    end
    return table.freeze(r), drawn
  end
  return table.freeze(Vector), table.freeze(Path), table.freeze(Paint), renderer
end
"##;

/// The Luau that makes the scripts' `context`, one for a VM, frozen (each script's own reads
/// through to it), and the table of what it is given and what it wrote, which the runtime
/// fills before an action's call and reads after. The view model is an action's: its handles
/// are made where the Property is (in its `init` too, which runs within its first action), and
/// read and written within `performAction` alone. (Rive's shape: `context:viewModel()`, whose
/// `getNumber(name)` and the rest give a Property of that name and kind, or nil, with its
/// `value` to read and write, and a trigger's `fire()`.)
#[cfg(feature = "scripting")]
const CONTEXT: &str = r#"
return function()
  local state = { values = {}, kinds = {}, writes = {}, fired = {}, live = false }
  local kinds = { "number", "boolean", "trigger", "color", "string", "enum" }
  local function live()
    if not state.live then error("the view model is an action's, in its performAction", 3) end
  end
  local function property(name, kind)
    if kinds[(state.kinds[name] or -1) + 1] ~= kind then return nil end
    return setmetatable({}, {
      __index = function(_, field)
        if field == "value" and kind ~= "trigger" then
          live()
          local written = state.writes[name]
          if written ~= nil then return written end
          return state.values[name]
        end
        if field == "fire" and kind == "trigger" then return function() live() state.fired[name] = true end end
        return nil
      end,
      __newindex = function(_, field, value)
        if field ~= "value" or kind == "trigger" then error("only a value is written", 2) end
        live()
        state.writes[name] = value
      end,
    })
  end
  local viewModel = {}
  for _, kind in ipairs({ "Number", "Boolean", "Trigger", "Color", "String", "Enum" }) do
    local wanted = string.lower(kind)
    viewModel["get" .. kind] = function(_, name) return property(name, wanted) end
  end
  local context = {}
  function context:viewModel() return viewModel end
  table.freeze(viewModel)
  return table.freeze(context), state
end
"#;

/// What a script's signature signs: `ZuriScript/1`, a zero byte, the length of its name
/// (4 bytes, little-endian), its name, its source. (The length, so that no name and source
/// sign as another split of the same bytes.)
pub fn signed(name: &str, code: &str) -> Vec<u8> {
    let length = (name.len() as u32).to_le_bytes();
    [b"ZuriScript/1".as_slice(), &[0], &length, name.as_bytes(), code.as_bytes()].concat()
}

/// Bytecode of `source`, or Luau's word on why it does not compile.
#[cfg(not(guest))]
pub fn compile(source: &str) -> Result<Vec<u8>, String> {
    luau_compile(source)
}
#[cfg(guest)]
pub use isolated::compile;

#[cfg(feature = "scripting")]
fn luau_compile(source: &str) -> Result<Vec<u8>, String> {
    mlua::chunk::Compiler::new().compile(source).map_err(|e| e.to_string())
}

/// How long one call may run (Rive's default), unless the host says (`File::set_script_limits`).
pub const TIME_LIMIT: Duration = Duration::from_millis(200);
/// How much memory an instance's scripts may hold together (and as much for each one nested in
/// it that runs some: they share a VM, and may hold it between them).
pub const MEMORY_LIMIT: usize = 16 << 20;
/// How much all of a file's instances' scripts may hold, unless the host says.
pub const FILE_MEMORY: usize = 64 << 20;

/// What a host says of a file's scripts (`File::set_script_limits`), shared by the VMs of
/// its instances.
pub(crate) struct Limits {
    /// A call's time limit, and an instance's for a frame with all that is nested in it (0:
    /// none), in nanoseconds.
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
/// How many messages of each seat are kept for the host to read, how many of all, and how much of
/// each, in bytes.
const KEPT: usize = 32;
const ALL: usize = 32 * KEPT;
const SAID: usize = 4096;

/// The VM of one instance and of those nested in it: each user of a script (a Bind) has a
/// `self` of its own.
#[cfg(feature = "scripting")]
pub(crate) struct Vm {
    lua: Lua,
    /// When the call that runs ends, in nanoseconds from `start`.
    deadline: Arc<AtomicU64>,
    start: Instant,
    /// By seat and user: its `self`, or none where it could not be made (said once); the seat
    /// whose calls these are; the most seats there were since what was let go was last collected,
    /// and whether one has left since.
    selves: HashMap<u64, HashMap<usize, Option<Table>>>,
    seat: u64,
    crowd: usize,
    left: bool,
    /// The scripts' context and its state (`CONTEXT`), and the metatable by which a script's
    /// own context reads through to it.
    context: (Table, Table, Table),
    /// What makes a renderer that keeps what a node's `draw` draws (`DRAWING`).
    renderer: Function,
    /// What went wrong, and what the scripts printed, oldest first, for the host.
    pub(crate) said: Arc<Mutex<Said>>,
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
        let said = Arc::new(Mutex::new(Said::default()));
        // What a script prints is the host's to read, not the process's output (which
        // may be a protocol's: `zuri mcp`); and a script may ask how much memory is held,
        // not stop or drive the collector the instance's other scripts share.
        // (Neither fails on a fresh Luau state.)
        let printed = said.clone();
        let print = lua.create_function(move |_, said: mlua::Variadic<mlua::Value>| {
            // (No more of it than is kept: what is copied out is not the script's memory.)
            let mut line = String::from("print: ");
            for (at, value) in said.iter().enumerate() {
                if line.len() >= SAID {
                    break;
                }
                if at > 0 {
                    line.push('\t');
                }
                match value {
                    mlua::Value::String(text) => line.push_str(&String::from_utf8_lossy(&text.as_bytes()[..text.as_bytes().len().min(SAID)])),
                    value => line.push_str(&value.to_string().unwrap_or_default()),
                }
            }
            keep(&printed, line);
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
        // (Drawing's globals, before the sandbox makes the globals read-only.)
        deadline.store(u64::MAX, Ordering::Relaxed);
        lua.load(SEARCHING).set_name("searching").exec().expect("the search's Luau runs");
        let drawing = lua.load(DRAWING).set_name("drawing").eval::<Function>().and_then(|make| make.call::<(Table, Table, Table, Function)>(()));
        let (vector, path, paint, renderer) = drawing.expect("drawing's Luau runs");
        for (name, table) in [("Vector", vector), ("Path", path), ("Paint", paint)] {
            let _ = lua.globals().set(name, table);
        }
        deadline.store(0, Ordering::Relaxed);
        let _ = lua.sandbox(true);
        let _ = lua.set_memory_limit(MEMORY_LIMIT);
        // (Made with the interrupt's deadline open: no call runs yet.)
        deadline.store(u64::MAX, Ordering::Relaxed);
        let made = lua.load(CONTEXT).set_name("context").eval::<Function>().and_then(|make| make.call::<(Table, Table)>(()));
        let (shared, state) = made.expect("the context's Luau runs");
        let through = lua.create_table().expect("a table");
        through.set("__index", shared.clone()).expect("a field");
        through.set_readonly(true);
        let context = (shared, state, through);
        // (What making these left behind is not the scripts' to count.)
        let _ = lua.gc_collect();
        deadline.store(0, Ordering::Relaxed);
        Vm { lua, deadline, start, selves: HashMap::new(), seat: 0, crowd: 0, left: false, context, renderer, said, limits, held: 0, began: start, spent: 0 }
    }

    pub(crate) fn said(&mut self, what: String) {
        keep(&self.said, what);
    }

    /// The calls from here on are `seat`'s.
    pub(crate) fn sit(&mut self, seat: u64) {
        self.seat = seat;
        lock(&self.said).seat = seat;
    }

    /// Before Luau runs: the time limit, from now, and what memory this VM may hold: what
    /// the file's budget leaves it, and no more than its instances' together.
    fn timed(&mut self) {
        self.began = Instant::now();
        // (Its seat is one of those that may hold some, from its first call.)
        self.selves.entry(self.seat).or_default();
        self.crowd = self.crowd.max(self.selves.len());
        let others = self.limits.held.load(Ordering::Relaxed).saturating_sub(self.held);
        let left = self.limits.memory.load(Ordering::Relaxed).saturating_sub(others).min(MEMORY_LIMIT.saturating_mul(self.selves.len().max(1)));
        // (Luau does not collect where it is out of memory: what seats that left held goes first.)
        if self.left && self.lua.used_memory() > left / 2 {
            self.collect();
        }
        let _ = self.lua.set_memory_limit(left.max(self.lua.used_memory()));
        let call = self.limits.call.load(Ordering::Relaxed);
        self.deadline.store(self.start.elapsed().as_nanos() as u64 + call, Ordering::Relaxed);
    }

    /// After Luau ran: what this VM holds now, counted for the file, and the time it took.
    fn counted(&mut self) {
        self.spent += self.began.elapsed().as_nanos() as u64;
        // (Grown by more than a megabyte: what is garbage is let go first, so that what is
        // counted for the file is what is held.)
        if self.lua.used_memory() > self.held + (1 << 20) {
            let _ = self.lua.gc_collect();
        }
        self.recounted();
    }

    fn recounted(&mut self) {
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

    /// Whether `user`'s script is off: the host did not let it run, or it was not made.
    pub(crate) fn off(&self, user: usize) -> bool {
        matches!(self.of(user), Some(None))
    }

    /// `user`'s `self` in the seat whose calls these are: none where it was not asked for yet.
    fn of(&self, user: usize) -> Option<Option<Table>> {
        self.selves.get(&self.seat)?.get(&user).cloned()
    }

    fn keep(&mut self, user: usize, made: Option<Table>) {
        self.selves.entry(self.seat).or_default().insert(user, made);
    }

    /// The seat's instance goes: its `self`s go with it, and what they held is let go. Of many
    /// seats, once half have left, or memory runs short (`timed`): each time would be all of it
    /// gone through for each one.
    pub(crate) fn leave(&mut self) {
        if self.selves.remove(&self.seat).is_none() {
            return;
        }
        self.left = true;
        if self.selves.len() < 16 || self.selves.len() * 2 < self.crowd {
            self.crowd = self.selves.len();
            self.collect();
        }
    }

    fn collect(&mut self) {
        self.left = false;
        let _ = self.lua.gc_collect();
        self.recounted();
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
        self.keep(user, None);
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
        if let Some(made) = self.of(user) {
            return made;
        }
        // (What the host lets run: said once, and the script is off for this user.)
        if let Err(why) = allowed() {
            self.said(format!("{name}: {why}"));
            self.keep(user, None);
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
            // (Its own context, which reads through to the frozen one: what it keeps there is its.)
            let context = self.lua.create_table()?;
            context.set_metatable(Some(self.context.2.clone()))?;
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
        self.keep(user, made.clone());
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
            Ok(Self::value(method.call::<mlua::Value>((this, self.luau(&value)?))?))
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

    /// A number a script's table holds. (Or a text of one, as Luau takes it; but no long one,
    /// read again for each place it is in, with no time limit on it.)
    fn number(&self, given: mlua::Value) -> mlua::Result<f64> {
        match &given {
            mlua::Value::String(text) if text.as_bytes().len() > 64 => Err(mlua::Error::runtime("a text where a number goes")),
            _ => mlua::FromLua::from_lua(given, &self.lua),
        }
    }

    /// The numbers of a path a script made, no more than `VERBS`.
    fn verbs(&self, cmds: Table) -> mlua::Result<Vec<f32>> {
        cmds.sequence_values::<mlua::Value>().take(VERBS).map(|n| Ok(self.number(n?)? as f32)).collect()
    }

    /// What Luau gave back, as a Value: none where it is not one.
    fn value(given: mlua::Value) -> Option<Value> {
        match given {
            mlua::Value::Number(n) => Some(Value::Number(n)),
            mlua::Value::Integer(n) => Some(Value::Number(n as f64)),
            mlua::Value::Boolean(b) => Some(Value::Bool(b)),
            mlua::Value::String(text) => Some(Value::Text(text.to_string_lossy().into())),
            _ => None,
        }
    }

    /// Calls `user`'s `performAction` (an action's) with the view model as `board` says it is,
    /// which its context reads; and gives `board` what the script wrote to it and fired (each
    /// write a value: what is not one is left out), whatever came of the call.
    pub(crate) fn act(
        &mut self,
        user: usize,
        name: &str,
        bytecode: &[u8],
        inputs: &[(Arc<str>, Value)],
        board: &mut Board,
        allowed: &dyn Fn() -> std::result::Result<(), &'static str>,
    ) {
        let method = "performAction";
        // (The view model as the action finds it, its `init` too where this is its first: a
        // name of two Properties is its first's.)
        let state = self.context.1.clone();
        self.timed();
        let laid = (|| {
            let (values, kinds) = (self.lua.create_table()?, self.lua.create_table()?);
            for (field, kind, value) in board.values.iter().rev() {
                values.set(&**field, self.luau(value)?)?;
                kinds.set(&**field, *kind)?;
            }
            state.set("values", values)?;
            state.set("kinds", kinds)?;
            state.set("writes", self.lua.create_table()?)?;
            state.set("fired", self.lua.create_table()?)?;
            state.set("live", true)
        })();
        self.counted();
        // (Outside an action, the view model is none: so whatever comes of this one.)
        let rest = |lua: &Lua| {
            let _ = (state.set("live", false), state.set("kinds", lua.create_table().ok()));
        };
        if let Err(e) = laid {
            rest(&self.lua);
            self.said(format!("{name}: {method}: {e}"));
            return;
        }
        let Some(this) = self.this(user, name, bytecode, inputs, allowed) else {
            rest(&self.lua);
            return;
        };
        self.timed();
        let out = (|| {
            let called = match this.get::<Option<Function>>(method)? {
                Some(method) => method.call::<()>(this),
                None => Ok(()),
            };
            // (What it wrote before an error stands, as Rive's: each was a write of its own.)
            for pair in state.get::<Table>("writes")?.pairs::<String, mlua::Value>() {
                let (field, value) = pair?;
                board.writes.extend(Self::value(value).map(|value| (field.into(), value)));
            }
            for pair in state.get::<Table>("fired")?.pairs::<String, bool>() {
                board.fired.push(pair?.0.into());
            }
            called
        })();
        rest(&self.lua);
        self.counted();
        if let Err(e) = out {
            let off = self.timed_out(user);
            self.said(format!("{name}: {method}: {e}{off}"));
        }
    }

    /// What `user`'s script draws this frame: its `advance(seconds)`, where it has one, then its
    /// `draw(renderer)`, each path it draws with its paint (no more than `DRAWN`, of no more than
    /// `VERBS` numbers each; a paint's style "stroke" is a stroke, any other a fill). Nothing
    /// where it fails.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw(
        &mut self,
        user: usize,
        name: &str,
        bytecode: &[u8],
        inputs: &[(Arc<str>, Value)],
        seconds: f32,
        allowed: &dyn Fn() -> std::result::Result<(), &'static str>,
    ) -> Vec<Drawn> {
        let Some(this) = self.this(user, name, bytecode, inputs, allowed) else { return Vec::new() };
        self.timed();
        let out = (|| {
            if let Some(advance) = this.get::<Option<Function>>("advance")? {
                advance.call::<mlua::Value>((this.clone(), seconds))?;
            }
            let Some(draw) = this.get::<Option<Function>>("draw")? else { return Ok(Vec::new()) };
            let (renderer, list): (Table, Table) = self.renderer.call(())?;
            draw.call::<()>((this, renderer))?;
            let mut drawn = Vec::new();
            for item in list.sequence_values::<Table>().take(DRAWN) {
                let item = item?;
                let verbs = self.verbs(item.get("cmds")?)?;
                // (Compared where they are: a text is copied for no path it is given to.)
                let word = |field: &str, names: [&str; 3]| -> mlua::Result<u8> {
                    let word = item.get::<Option<mlua::LuaString>>(field)?;
                    Ok(names.iter().position(|name| word.as_ref().is_some_and(|word| *word.as_bytes() == *name.as_bytes())).unwrap_or(0) as u8)
                };
                let number = |field: &str| match item.get(field)? {
                    mlua::Value::Nil => Ok(None),
                    given => self.number(given).map(|n| Some(n).filter(|n| n.is_finite())),
                };
                drawn.push(Drawn {
                    verbs,
                    stroke: word("style", ["fill", "stroke", ""])? == 1,
                    color: number("color")?.map_or(0xff00_0000, |c| c as i64 as u32),
                    thickness: number("thickness")?.map_or(1.0, |t| t as f32),
                    cap: word("cap", ["butt", "round", "square"])?,
                    join: word("join", ["miter", "round", "bevel"])?,
                });
            }
            Ok(drawn)
        })();
        self.counted();
        out.unwrap_or_else(|e: mlua::Error| {
            let off = self.timed_out(user);
            self.said(format!("{name}: draw: {e}{off}"));
            Vec::new()
        })
    }

    /// What `user`'s path effect makes of a paint's outline (`verbs`, as `Drawn::verbs`): its
    /// `update(path)` gives back a `Path`, whose verbs these are (no more than `VERBS`); none
    /// where it gives back no Path, or fails (the outline is then left as it is).
    pub(crate) fn effect(
        &mut self,
        user: usize,
        name: &str,
        bytecode: &[u8],
        inputs: &[(Arc<str>, Value)],
        verbs: &[f32],
        allowed: &dyn Fn() -> std::result::Result<(), &'static str>,
    ) -> Option<Vec<f32>> {
        let this = self.this(user, name, bytecode, inputs, allowed)?;
        self.timed();
        let out = (|| {
            // (Its inputs are set on its `self` each time: its `update` is the effect, not
            // called by `feed`.)
            for (field, value) in inputs {
                this.set(&**field, self.luau(value)?)?;
            }
            let Some(update) = this.get::<Option<Function>>("update")? else { return Ok(None) };
            let path = self.lua.create_table()?;
            path.set("cmds", self.lua.create_sequence_from(verbs.iter().map(|n| f64::from(*n)))?)?;
            path.set_metatable(self.lua.globals().get::<Option<Table>>("Path")?)?;
            let Some(back) = update.call::<Option<Table>>((this, path))? else { return Ok(None) };
            self.verbs(back.get("cmds")?).map(Some)
        })();
        self.counted();
        out.unwrap_or_else(|e: mlua::Error| {
            let off = self.timed_out(user);
            self.said(format!("{name}: update: {e}{off}"));
            None
        })
    }

    /// A scripted layout's size: with `resize` none, what its `measure()` gives back (a
    /// `Vector`, kept to finite and not below 0), none where it has no `measure` or it fails;
    /// with `resize`, tells its `resize(size)` (and gives back none).
    pub(crate) fn size(
        &mut self,
        user: usize,
        name: &str,
        bytecode: &[u8],
        inputs: &[(Arc<str>, Value)],
        resize: Option<(f32, f32)>,
        allowed: &dyn Fn() -> std::result::Result<(), &'static str>,
    ) -> Option<(f32, f32)> {
        let this = self.this(user, name, bytecode, inputs, allowed)?;
        self.timed();
        let method = if resize.is_some() { "resize" } else { "measure" };
        let out = (|| {
            let Some(call) = this.get::<Option<Function>>(method)? else { return Ok(None) };
            if let Some((w, h)) = resize {
                let size = self.lua.create_table()?;
                size.set("x", w)?;
                size.set("y", h)?;
                call.call::<()>((this, size))?;
                return Ok(None);
            }
            let Some(size) = call.call::<Option<Table>>(this)? else { return Ok(None) };
            let side = |v: f32| if v.is_finite() { v.max(0.0) } else { 0.0 };
            Ok(Some((side(size.get("x")?), side(size.get("y")?))))
        })();
        self.counted();
        out.unwrap_or_else(|e: mlua::Error| {
            let off = self.timed_out(user);
            self.said(format!("{name}: {method}: {e}{off}"));
            None
        })
    }

    /// Sets `user`'s inputs, which have changed, on its `self`, where it has been made, and
    /// calls its `update`.
    pub(crate) fn feed(&mut self, user: usize, name: &str, inputs: &[(Arc<str>, Value)]) {
        let Some(Some(this)) = self.of(user) else { return };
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

/// What went wrong, and what the scripts printed, oldest first, and how many of it each seat said.
#[derive(Default)]
pub(crate) struct Said {
    kept: Vec<String>,
    seat: u64,
    each: HashMap<u64, usize>,
}

impl Said {
    pub(crate) fn take(&mut self) -> Vec<String> {
        self.each.clear();
        std::mem::take(&mut self.kept)
    }
}

pub(crate) fn lock(said: &Mutex<Said>) -> MutexGuard<'_, Said> {
    said.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Keeps `what` for the host, up to `KEPT` messages of the seat whose calls these are.
fn keep(said: &Mutex<Said>, mut what: String) {
    if what.len() > SAID {
        what.truncate(what.floor_char_boundary(SAID));
        what.push_str("...");
    }
    let mut said = lock(said);
    // (A host that reads none does not gather those of each copy a list ever had.)
    if said.kept.len() == ALL {
        return;
    }
    let seat = said.seat;
    let each = said.each.entry(seat).or_default();
    if *each < KEPT {
        *each += 1;
        said.kept.push(what);
    }
}

/// The Luau guest's one entry (`crates/zuri-luau-guest`, for `scripting-isolated`): a
/// request from the host (`isolated`), and what this gives back. A guest is one instance's
/// (and of those nested in it), so it has one VM, whose limits are what the host says with each call (the time limit,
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
        vm.sit(r.u64());
        let (user, name) = (r.u32() as usize, r.str());
        if op == CALL {
            let (bytecode, inputs, method) = (r.bytes(), r.inputs(), r.str());
            let value = r.value().unwrap_or(Value::Number(0.0));
            out.value(vm.call(user, name, bytecode, &inputs, method, value, &|| Ok(())).as_ref());
        } else if op == ACT {
            let (bytecode, inputs) = (r.bytes(), r.inputs());
            let mut board = Board { values: r.board(), ..Board::default() };
            vm.act(user, name, bytecode, &inputs, &mut board, &|| Ok(()));
            out.value(None);
            out.u32(board.writes.len() as u32);
            board.writes.iter().for_each(|(field, value)| (out.str(field), out.value(Some(value))).1);
            out.u32(board.fired.len() as u32);
            board.fired.iter().for_each(|field| out.str(field));
        } else if op == EFFECT {
            let (bytecode, _) = (r.bytes(), r.inputs());
            let verbs: Vec<f32> = (0..r.u32().min(VERBS as u32)).map(|_| f32::from_bits(r.u32())).collect();
            let inputs = r.inputs();
            let made = vm.effect(user, name, bytecode, &inputs, &verbs, &|| Ok(()));
            out.value(None);
            out.drawn(&made.map(|verbs| Drawn { verbs, ..Drawn::default() }).into_iter().collect::<Vec<_>>());
        } else if op == SIZE {
            let (bytecode, inputs) = (r.bytes(), r.inputs());
            let resize = (r.u8() != 0).then(|| (f32::from_bits(r.u32()), f32::from_bits(r.u32())));
            let size = vm.size(user, name, bytecode, &inputs, resize, &|| Ok(()));
            out.value(None);
            // (Answered as a DRAW is: one path, whose two numbers are the size.)
            out.drawn(&size.map(|(w, h)| Drawn { verbs: vec![w, h], ..Drawn::default() }).into_iter().collect::<Vec<_>>());
        } else if op == DRAW {
            let (bytecode, inputs) = (r.bytes(), r.inputs());
            let seconds = f32::from_bits(r.u32());
            let drawn = vm.draw(user, name, bytecode, &inputs, seconds, &|| Ok(()));
            out.value(None);
            out.drawn(&drawn);
        } else if op == LEAVE {
            vm.leave();
            out.value(None);
        } else {
            vm.feed(user, name, &r.inputs());
            out.value(None);
        }
        out.u64(vm.held as u64);
        let said = lock(&vm.said).take();
        out.u32(said.len() as u32);
        said.iter().for_each(|what| out.str(what));
        out.u8(u8::from(vm.off(user)));
    });
    out.0
}

/// What the host asks the guest (`serve`): to compile a source; to call a user's script; to
/// feed it; to call it with the view model (an action: `Board`); to let a seat's go.
const COMPILE: u8 = 0;
const CALL: u8 = 1;
#[cfg(guest)]
const FEED: u8 = 2;
const ACT: u8 = 3;
const DRAW: u8 = 4;
const EFFECT: u8 = 5;
const SIZE: u8 = 6;
const LEAVE: u8 = 7;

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
    #[cfg(guest)]
    fn inputs(&mut self, inputs: &[(Arc<str>, Value)]) {
        self.u32(inputs.len() as u32);
        for (field, value) in inputs {
            self.str(field);
            self.value(Some(value));
        }
    }
    #[cfg(feature = "scripting")]
    fn drawn(&mut self, drawn: &[Drawn]) {
        self.u32(drawn.len() as u32);
        for d in drawn {
            self.u8(u8::from(d.stroke));
            self.u32(d.color);
            self.u32(d.thickness.to_bits());
            self.u8(d.cap);
            self.u8(d.join);
            self.u32(d.verbs.len() as u32);
            d.verbs.iter().for_each(|n| self.u32(n.to_bits()));
        }
    }
    #[cfg(guest)]
    fn board(&mut self, values: &[(Arc<str>, u8, Value)]) {
        self.u32(values.len() as u32);
        for (field, kind, value) in values {
            self.str(field);
            self.u8(*kind);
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
    /// What a draw gave, as `Out::drawn` wrote it: no more paths than `DRAWN`, nor numbers
    /// than are there.
    #[cfg(guest)]
    fn drawn(&mut self) -> Vec<Drawn> {
        let n = (self.u32() as usize).min(DRAWN);
        let mut drawn = Vec::new();
        for _ in 0..n {
            let (stroke, color, thickness, cap, join) = (self.u8() != 0, self.u32(), f32::from_bits(self.u32()), self.u8(), self.u8());
            let len = (self.u32() as usize).min(VERBS).min(self.0.len() / 4);
            let verbs = (0..len).map(|_| f32::from_bits(self.u32())).collect();
            drawn.push(Drawn { verbs, stroke, color, thickness, cap, join });
        }
        drawn
    }
    #[cfg(feature = "scripting")]
    fn board(&mut self) -> Vec<(Arc<str>, u8, Value)> {
        (0..self.u32()).map_while(|_| Some((self.str().into(), self.u8(), self.value()?))).collect()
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
