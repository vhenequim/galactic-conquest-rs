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
    /// Decode a map's terrain: heightmap, shaded relief and mesh.
    Terrain(cmd::terrain::Args),
    /// Load the Galactic Conquest rules from the shell scripts and print them as JSON.
    Rules(cmd::rules::Args),
    /// Load the galaxy map scene, check it against the rules and draw it from above.
    Galaxy(cmd::galaxy::Args),
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Tree(a) => cmd::inspect::tree(a),
        Cmd::Stats(a) => cmd::inspect::stats(a),
        Cmd::Textures(a) => cmd::textures::run(a),
        Cmd::Scripts(a) => cmd::scripts::run(a),
        Cmd::Models(a) => cmd::models::run(a),
        Cmd::Rules(a) => cmd::rules::run(a),
        Cmd::Galaxy(a) => cmd::galaxy::run(a),
        Cmd::Terrain(a) => cmd::terrain::run(a),
    }
}

/// The input path a command works on: the one given, or else the `_lvl_pc`
/// folder of the install found by [`swbf_assets::install::find`] (`SWBF2_DIR`
/// or the default Steam location).
pub fn input_or_install(input: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(p) = input {
        return Ok(p);
    }
    let root = swbf_assets::install::find().with_context(|| {
        format!(
            "no input given and no install found; pass a .lvl file or folder, or set {} to the folder that holds GameData",
            swbf_assets::install::ENV_VAR
        )
    })?;
    let dir = swbf_assets::install::lvl_dir(&root);
    eprintln!("input: {}", dir.display());
    Ok(dir)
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
    /// Load the Galactic Conquest rules from the shell scripts and print them as JSON.
    Rules(cmd::rules::Args),
    /// Summarise and draw a map's world layers, paths, AI graph and command posts.
    World(cmd::world::Args),
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Tree(a) => cmd::inspect::tree(a),
        Cmd::Stats(a) => cmd::inspect::stats(a),
        Cmd::Textures(a) => cmd::textures::run(a),
        Cmd::Scripts(a) => cmd::scripts::run(a),
        Cmd::Models(a) => cmd::models::run(a),
        Cmd::Rules(a) => cmd::rules::run(a),
        Cmd::World(a) => cmd::world::run(a),
    }
}

/// The input path a command works on: the one given, or else the `_lvl_pc`
/// folder of the install found by [`swbf_assets::install::find`] (`SWBF2_DIR`
/// or the default Steam location).
pub fn input_or_install(input: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(p) = input {
        return Ok(p);
    }
    let root = swbf_assets::install::find().with_context(|| {
        format!(
            "no input given and no install found; pass a .lvl file or folder, or set {} to the folder that holds GameData",
            swbf_assets::install::ENV_VAR
        )
    })?;
    let dir = swbf_assets::install::lvl_dir(&root);
    eprintln!("input: {}", dir.display());
    Ok(dir)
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
    /// Decode collision meshes and primitives; export OBJ and previews.
    Collision(cmd::collision::Args),
    /// Load the Galactic Conquest rules from the shell scripts and print them as JSON.
    Rules(cmd::rules::Args),
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Tree(a) => cmd::inspect::tree(a),
        Cmd::Stats(a) => cmd::inspect::stats(a),
        Cmd::Textures(a) => cmd::textures::run(a),
        Cmd::Scripts(a) => cmd::scripts::run(a),
        Cmd::Models(a) => cmd::models::run(a),
        Cmd::Rules(a) => cmd::rules::run(a),
        Cmd::Collision(a) => cmd::collision::run(a),
    }
}

/// The input path a command works on: the one given, or else the `_lvl_pc`
/// folder of the install found by [`swbf_assets::install::find`] (`SWBF2_DIR`
/// or the default Steam location).
pub fn input_or_install(input: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(p) = input {
        return Ok(p);
    }
    let root = swbf_assets::install::find().with_context(|| {
        format!(
            "no input given and no install found; pass a .lvl file or folder, or set {} to the folder that holds GameData",
            swbf_assets::install::ENV_VAR
        )
    })?;
    let dir = swbf_assets::install::lvl_dir(&root);
    eprintln!("input: {}", dir.display());
    Ok(dir)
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
    /// Print unit, weapon and ordnance classes with their inherited properties.
    Odf(cmd::odf::Args),
    /// Load the Galactic Conquest rules from the shell scripts and print them as JSON.
    Rules(cmd::rules::Args),
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Tree(a) => cmd::inspect::tree(a),
        Cmd::Stats(a) => cmd::inspect::stats(a),
        Cmd::Textures(a) => cmd::textures::run(a),
        Cmd::Scripts(a) => cmd::scripts::run(a),
        Cmd::Models(a) => cmd::models::run(a),
        Cmd::Odf(a) => cmd::odf::run(a),
        Cmd::Rules(a) => cmd::rules::run(a),
    }
}

/// The input path a command works on: the one given, or else the `_lvl_pc`
/// folder of the install found by [`swbf_assets::install::find`] (`SWBF2_DIR`
/// or the default Steam location).
pub fn input_or_install(input: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(p) = input {
        return Ok(p);
    }
    let root = swbf_assets::install::find().with_context(|| {
        format!(
            "no input given and no install found; pass a .lvl file or folder, or set {} to the folder that holds GameData",
            swbf_assets::install::ENV_VAR
        )
    })?;
    let dir = swbf_assets::install::lvl_dir(&root);
    eprintln!("input: {}", dir.display());
    Ok(dir)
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
    /// List animation banks; pose a model with a clip into preview PNGs.
    Anim(cmd::anim::Args),
    /// Load the Galactic Conquest rules from the shell scripts and print them as JSON.
    Rules(cmd::rules::Args),
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Tree(a) => cmd::inspect::tree(a),
        Cmd::Stats(a) => cmd::inspect::stats(a),
        Cmd::Textures(a) => cmd::textures::run(a),
        Cmd::Scripts(a) => cmd::scripts::run(a),
        Cmd::Models(a) => cmd::models::run(a),
        Cmd::Rules(a) => cmd::rules::run(a),
        Cmd::Anim(a) => cmd::anim::run(a),
    }
}

/// The input path a command works on: the one given, or else the `_lvl_pc`
/// folder of the install found by [`swbf_assets::install::find`] (`SWBF2_DIR`
/// or the default Steam location).
pub fn input_or_install(input: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(p) = input {
        return Ok(p);
    }
    let root = swbf_assets::install::find().with_context(|| {
        format!(
            "no input given and no install found; pass a .lvl file or folder, or set {} to the folder that holds GameData",
            swbf_assets::install::ENV_VAR
        )
    })?;
    let dir = swbf_assets::install::lvl_dir(&root);
    eprintln!("input: {}", dir.display());
    Ok(dir)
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
    /// Load the Galactic Conquest rules from the shell scripts and print them as JSON.
    Rules(cmd::rules::Args),
    /// Run a mission script (e.g. tat2g_con) and print what it sets up.
    Mission(cmd::mission::Args),
}

fn main() -> Result<()> {
    match Cli::parse().cmd {
        Cmd::Tree(a) => cmd::inspect::tree(a),
        Cmd::Stats(a) => cmd::inspect::stats(a),
        Cmd::Textures(a) => cmd::textures::run(a),
        Cmd::Scripts(a) => cmd::scripts::run(a),
        Cmd::Models(a) => cmd::models::run(a),
        Cmd::Rules(a) => cmd::rules::run(a),
        Cmd::Mission(a) => cmd::mission::run(a),
    }
}

/// The input path a command works on: the one given, or else the `_lvl_pc`
/// folder of the install found by [`swbf_assets::install::find`] (`SWBF2_DIR`
/// or the default Steam location).
pub fn input_or_install(input: Option<PathBuf>) -> Result<PathBuf> {
    if let Some(p) = input {
        return Ok(p);
    }
    let root = swbf_assets::install::find().with_context(|| {
        format!(
            "no input given and no install found; pass a .lvl file or folder, or set {} to the folder that holds GameData",
            swbf_assets::install::ENV_VAR
        )
    })?;
    let dir = swbf_assets::install::lvl_dir(&root);
    eprintln!("input: {}", dir.display());
    Ok(dir)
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
