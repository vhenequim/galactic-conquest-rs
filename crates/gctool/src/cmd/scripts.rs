//! `gctool scripts`: list, disassemble and mine literal data from the Lua
//! scripts (`scr_`) in munged files.
//!
//! For each script it writes `<name>.asm` (disassembly) and
//! `<name>.tables.lua` (extracted literals) under `--out`, plus `<name>.luac`
//! with `--raw`. Scripts that share a name (compared as the case-insensitive
//! file name) are written once per distinct body; later bodies get a
//! `@<file stem>` suffix, plus `~2`, `~3`, ... when that is taken too, so no
//! output overwrites another. A file that is not UCFB, a truncated chunk list
//! or a script that fails to parse is reported and counted, and makes the run
//! exit with an error once everything else is written.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result, ensure};
use swbf_assets::script::{self, disasm, extract};
use ucfb::Chunk;

#[derive(clap::Args)]
pub struct Args {
    /// A .lvl file or a folder of them [default: the install's _lvl_pc].
    pub input: Option<PathBuf>,
    /// Output folder.
    #[arg(long, default_value = "out/scripts")]
    pub out: PathBuf,
    /// Only scripts whose name contains this substring (case-insensitive).
    #[arg(long)]
    pub filter: Option<String>,
    /// List scripts instead of writing files.
    #[arg(long)]
    pub list: bool,
    /// Also write the raw Lua chunk as `<name>.luac`.
    #[arg(long)]
    pub raw: bool,
}

#[derive(Default)]
struct Totals {
    files: usize,
    scripts: usize,
    parsed: usize,
    failures: Vec<String>,
    functions: usize,
    instructions: usize,
    statements: usize,
    written: usize,
    duplicates: usize,
}

pub fn run(a: Args) -> Result<()> {
    let started = Instant::now();
    let input = crate::input_or_install(a.input.clone())?;
    let files = crate::lvl_files(&input)?;
    let filter = a.filter.as_ref().map(|f| f.to_ascii_lowercase());
    if !a.list {
        std::fs::create_dir_all(&a.out).with_context(|| format!("creating {}", a.out.display()))?;
    }
    let mut t = Totals::default();
    // Lowercased file-safe name -> list of (body hash, output stem) written.
    let mut seen: HashMap<String, Vec<(u64, String)>> = HashMap::new();
    // Lowercased output stems already written (Windows ignores case).
    let mut used: HashSet<String> = HashSet::new();

    for path in &files {
        let bytes = crate::read_file(path)?;
        let root = match Chunk::root(&bytes) {
            Ok(r) => r,
            Err(e) => {
                t.failures.push(format!("{}: {e}", path.display()));
                continue;
            }
        };
        let (list, walk_errors) = script::scripts(root);
        t.failures.extend(walk_errors.iter().map(|e| format!("{}: {e}", path.display())));
        if list.is_empty() {
            continue;
        }
        t.files += 1;
        for s in list {
            if let Some(f) = &filter
                && !s.name.to_ascii_lowercase().contains(f)
            {
                continue;
            }
            t.scripts += 1;
            let parsed = s.parse();
            if a.list {
                let lvl = s.sublevel.map(|h| format!(" lvl={h:08x}")).unwrap_or_default();
                let status = match &parsed {
                    Ok(c) => format!("{} functions", count_functions(&c.main)),
                    Err(e) => format!("ERROR {e}"),
                };
                println!(
                    "{:<40} {:>7} bytes  info={:02x?}{lvl}  {}  [{}]",
                    s.name,
                    s.body.len(),
                    s.info,
                    status,
                    rel(path, &input)
                );
            }
            let chunk = match parsed {
                Ok(c) => c,
                Err(e) => {
                    t.failures.push(format!("{} in {}: {e}", s.name, path.display()));
                    continue;
                }
            };
            t.parsed += 1;
            t.functions += count_functions(&chunk.main);
            t.instructions += count_code(&chunk.main);
            if a.list {
                continue;
            }

            let hash = fnv64(s.body);
            let base = sanitize(if s.name.is_empty() { "unnamed" } else { &s.name });
            let entries = seen.entry(base.to_ascii_lowercase()).or_default();
            if entries.iter().any(|(h, _)| *h == hash) {
                t.duplicates += 1;
                continue;
            }
            let file_stem = sanitize(&path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default());
            let mut stem = if entries.is_empty() { base.clone() } else { format!("{base}@{file_stem}") };
            let mut n = 2;
            while !used.insert(stem.to_ascii_lowercase()) {
                stem = format!("{base}@{file_stem}~{n}");
                n += 1;
            }
            entries.push((hash, stem.clone()));

            let ex = extract::extract(&chunk.main);
            t.statements += ex.statements;
            let header = format!(
                "-- {} from {}{}\n-- extracted literals (best effort; `--?` marks statements inside branches or loops)\n\n",
                s.name,
                rel(path, &input),
                s.sublevel.map(|h| format!(" (sub-level {h:08x})")).unwrap_or_default()
            );
            write(&a.out.join(format!("{stem}.tables.lua")), format!("{header}{}", ex.text).as_bytes())?;
            let asm = disasm::disassemble(&chunk.main, &ex.names);
            let asm_header = format!("; {} from {}  ({} bytes)\n\n", s.name, rel(path, &input), s.body.len());
            write(&a.out.join(format!("{stem}.asm")), format!("{asm_header}{asm}").as_bytes())?;
            if a.raw {
                write(&a.out.join(format!("{stem}.luac")), s.body)?;
            }
            t.written += 1;
        }
    }

    eprintln!(
        "{} scripts in {} files: {} parsed, {} failed; {} functions, {} instructions validated",
        t.scripts,
        t.files,
        t.parsed,
        t.failures.len(),
        t.functions,
        t.instructions
    );
    if !a.list {
        eprintln!(
            "wrote {} scripts ({} identical duplicates skipped), {} literal statements, to {}",
            t.written,
            t.duplicates,
            t.statements,
            a.out.display()
        );
    }
    for f in &t.failures {
        eprintln!("  FAIL {f}");
    }
    eprintln!("took {:.1}s", started.elapsed().as_secs_f32());
    ensure!(t.failures.is_empty(), "{} failures", t.failures.len());
    Ok(())
}

fn count_functions(f: &script::Function) -> usize {
    1 + f.protos.iter().map(count_functions).sum::<usize>()
}

fn count_code(f: &script::Function) -> usize {
    f.code.len() + f.protos.iter().map(count_code).sum::<usize>()
}

fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    std::fs::write(path, bytes).with_context(|| format!("writing {}", path.display()))
}

/// Path relative to the input folder, for compact reports.
fn rel(path: &Path, input: &Path) -> String {
    match path.strip_prefix(input) {
        Ok(r) if !r.as_os_str().is_empty() => r.display().to_string(),
        _ => path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned()),
    }
}

/// Keep file names portable: letters, digits, `_`, `-`, `.`.
fn sanitize(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || "_-.".contains(c) { c } else { '_' }).collect()
}

fn fnv64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    h
}
