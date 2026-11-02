mod cmd;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Print the chunk tree of a munged file.
    Tree(cmd::inspect::TreeArgs),
    /// Count chunk paths in a munged file.
    Stats(cmd::inspect::StatsArgs),
    /// Decode textures to PNG.
    Textures(cmd::textures::Args),
    /// Extract and disassemble Lua scripts.
    Scripts(cmd::scripts::Args),
    /// Export models.
    Models(cmd::models::Args),
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Tree(a) => cmd::inspect::tree(a),
        Cmd::Stats(a) => cmd::inspect::stats(a),
        Cmd::Textures(a) => cmd::textures::run(a),
        Cmd::Scripts(a) => cmd::scripts::run(a),
        Cmd::Models(a) => cmd::models::run(a),
    }
}

/// Read a whole munged file.
pub fn read_file(path: &Path) -> Result<Vec<u8>> {
    std::fs::read(path).with_context(|| format!("reading {}", path.display()))
}

/// Expand a path argument: a file stays a file, a directory becomes every
/// `.lvl` under it (recursively, sorted).
pub fn lvl_files(path: &Path) -> Result<Vec<PathBuf>> {
    if path.is_file() {
        return Ok(vec![path.to_owned()]);
    }
    let mut out = Vec::new();
    let mut stack = vec![path.to_owned()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).with_context(|| format!("listing {}", dir.display()))? {
            let p = entry?.path();
            if p.is_dir() {
                stack.push(p);
            } else if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lvl")) {
                out.push(p);
            }
        }
    }
    out.sort();
    Ok(out)
}
