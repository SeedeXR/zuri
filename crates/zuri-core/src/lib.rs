//! Zuri runtime core.
//!
//! Layers, bottom to top (each only depends on the ones above it in this list):
//! - [`format`]   `.zur` binary container (header, ToC, flat object stream)
//! - [`schema`]   the single source of truth for object types and properties
//! - [`geom`]     2D math, paths, flattening, stroking
//! - [`raster`]   reference CPU rasterizer / compositor (premultiplied RGBA8)
//! - [`file`]     loaded file: object tree + compiled animation / state-machine defs
//! - [`instance`] a playable artboard instance: advance, data binding, pointer, render
//! - [`json`]     JSON source twin (feature `json`, authoring only)

/// A refusal a player also gives in words: one a file that `zuri validate` passes can still
/// meet (a player without scripting, past the instances one may hold), a person handing
/// the wrong file, or a host's call that is wrong.
macro_rules! refuse {
    ($($t:tt)*) => { return Err($crate::Error(format!($($t)*))) };
}
#[cfg(feature = "json")]
macro_rules! bail {
    ($($t:tt)*) => { refuse!($($t)*) };
}
// A player keeps no words for a file it refuses (a closure never called: its text and
// formatting are not in the build), only where in the source; the authoring tools, which
// check a file before it ships, say why (`zuri validate`).
#[cfg(not(feature = "json"))]
macro_rules! bail {
    ($($t:tt)*) => {{
        let _words = || format!($($t)*);
        return Err($crate::refused(module_path!(), line!()));
    }};
}

/// A player's refusal of a malformed file, at `module`:`line` in the source (the words once, not at
/// each place: see `bail!`).
#[cfg(not(feature = "json"))]
#[cold]
fn refused(module: &str, line: u32) -> Error {
    // (By hand: `[..].concat()` measured 312 bytes more in the lite wasm. The module and the
    // line apart: each module's name once, not at each place.)
    let mut said = String::from("this player refuses the file (");
    said.push_str(module);
    said.push(':');
    said.push_str(&line.to_string());
    said.push_str("); `zuri validate` says why");
    Error(said)
}

pub mod edit;
pub mod file;
#[cfg(feature = "text")]
pub mod font;
pub mod format;
pub mod geom;
pub mod instance;
#[cfg(feature = "json")]
pub mod json;
pub mod model;
pub mod raster;
pub mod schema;
#[cfg(scripts)]
pub mod script;
pub mod skin;
#[cfg(feature = "text")]
pub mod text;

mod draw;

pub use file::File;
pub use instance::{Fit, Instance, Pointer};
pub use raster::Raster;

/// The one error type: a human (and agent) readable message.
#[derive(Debug, Clone, PartialEq)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;
