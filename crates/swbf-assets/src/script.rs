//! `scr_` assets: precompiled Lua 5.0 scripts.
//!
//! A `scr_` chunk holds `NAME` (the script name as a C string), `INFO` (a
//! single byte, `1` in every shipped file) and `BODY` (a Lua 5.0 binary chunk
//! with 32-bit float numbers, see [`lua50`]). Mission files keep their
//! scripts inside `lvl_` sub-levels, so listing goes through
//! [`crate::for_each_asset`].
//!
//! On top of the parser this module offers a disassembler ([`disasm`]) and a
//! best-effort static extractor of literal data ([`extract`]).

pub mod disasm;
pub mod extract;
pub mod lua50;
pub mod vm;

use std::borrow::Cow;

use ucfb::Chunk;

pub use lua50::{Constant, Function, Instr, LuaError, OpCode, parse};

/// One `scr_` asset found in a file.
#[derive(Debug, Clone)]
pub struct Script<'a> {
    /// Script name from `NAME` (empty if missing; non-UTF-8 names are read
    /// as Latin-1).
    pub name: Cow<'a, str>,
    /// The `INFO` payload (one byte in shipped files).
    pub info: &'a [u8],
    /// The Lua chunk from `BODY` (empty if missing).
    pub body: &'a [u8],
    /// FNV-1a hash of the `lvl_` sub-level holding the script, if any.
    pub sublevel: Option<u32>,
    /// File offset of the `scr_` payload.
    pub offset: usize,
}

/// Every script in a file, in file order, including those in sub-levels,
/// plus the problems met walking the file (see [`crate::for_each_asset`]).
pub fn scripts(root: Chunk<'_>) -> (Vec<Script<'_>>, Vec<crate::WalkError>) {
    let (found, errors) = crate::assets_of(root, b"scr_");
    let scripts = found
        .into_iter()
        .map(|(c, sublevel)| Script {
            name: crate::asset_name(c).unwrap_or_default(),
            info: c.child(b"INFO").map(|i| i.data).unwrap_or(&[]),
            body: c.child(b"BODY").map(|b| b.data).unwrap_or(&[]),
            sublevel,
            offset: c.offset,
        })
        .collect();
    (scripts, errors)
}

impl Script<'_> {
    /// Parse and validate the script body.
    pub fn parse(&self) -> Result<lua50::Chunk, LuaError> {
        lua50::parse(self.body)
    }
}
