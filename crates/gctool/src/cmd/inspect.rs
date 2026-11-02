use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{Result, ensure};
use ucfb::Chunk;

/// Deepest chunk level `tree` prints and `stats` descends into. Retail files
/// are about 8 levels deep; the cap keeps crafted files from overflowing the
/// stack.
const MAX_DEPTH: usize = 64;

#[derive(clap::Args)]
pub struct TreeArgs {
    file: PathBuf,
    /// Stop descending below this depth (at most 64).
    #[arg(long, default_value_t = 4)]
    depth: usize,
    /// Show at most this many children per chunk.
    #[arg(long, default_value_t = 40)]
    max_children: usize,
}

#[derive(clap::Args)]
pub struct StatsArgs {
    file: PathBuf,
}

pub fn tree(a: TreeArgs) -> Result<()> {
    let bytes = crate::read_file(&a.file)?;
    if a.depth > MAX_DEPTH {
        eprintln!("note: --depth {} capped at {MAX_DEPTH}", a.depth);
    }
    let errors = print_tree(Chunk::root(&bytes)?, 0, a.depth.min(MAX_DEPTH), a.max_children);
    ensure!(errors == 0, "{errors} chunk errors (marked !! above)");
    Ok(())
}

pub fn stats(a: StatsArgs) -> Result<()> {
    let bytes = crate::read_file(&a.file)?;
    let mut counts = BTreeMap::new();
    let mut errors = Vec::new();
    count(Chunk::root(&bytes)?, "", 0, &mut counts, &mut errors);
    for (path, (n, size)) in counts {
        println!("{n:>7} {size:>12}  {path}");
    }
    for e in &errors {
        eprintln!("!! {e}");
    }
    ensure!(errors.is_empty(), "{} chunk errors", errors.len());
    Ok(())
}

/// Children of `c` for inspection: [`swbf_assets::children`], or, for an
/// object chunk whose payload is a clean run of child chunks that ends in a
/// truncated one, those children anyway, so the truncation gets reported
/// instead of the chunk showing up as a leaf.
fn inspect_children(c: Chunk<'_>) -> Option<ucfb::ChunkIter<'_>> {
    swbf_assets::children(c).or_else(|| {
        // Raw payloads can start with four printable bytes by chance, so a
        // chunk other than the root needs at least one clean child first.
        let object = c.id.0.iter().any(u8::is_ascii_lowercase);
        let mut clean = usize::from(c.id == b"ucfb");
        let truncated = c.children().find_map(|r| match r {
            Ok(k) if k.id.is_printable() => {
                clean += 1;
                None
            }
            Ok(_) => Some(false),
            Err(ucfb::Error::Truncated { id, .. }) => Some(id.is_printable()),
            Err(_) => Some(false),
        });
        (object && clean > 0 && truncated == Some(true)).then(|| c.children())
    })
}

/// Print `c` and its children; returns how many chunk errors were printed.
fn print_tree(c: Chunk<'_>, depth: usize, max_depth: usize, max_children: usize) -> usize {
    let indent = "  ".repeat(depth);
    let kids = inspect_children(c);
    let name =
        if kids.is_some() && c.id != b"lvl_" { swbf_assets::asset_name(c).unwrap_or_default() } else { "".into() };
    let hash = swbf_assets::sublevel_hash(c).map(|h| format!(" hash={h:08x}")).unwrap_or_default();
    println!("{indent}{} {:>10} @{:#x}{hash} {name}", c.id, c.data.len(), c.offset);
    let Some(it) = kids else { return 0 };
    if depth >= max_depth {
        return 0;
    }
    let mut n = 0;
    let mut errors = 0;
    for child in it {
        match child {
            Ok(child) => {
                if n < max_children {
                    errors += print_tree(child, depth + 1, max_depth, max_children);
                }
                n += 1;
            }
            Err(e) => {
                println!("{indent}  !! {e}");
                errors += 1;
                break;
            }
        }
    }
    if n > max_children {
        println!("{indent}  ... {} more", n - max_children);
    }
    errors
}

fn count(
    c: Chunk<'_>,
    parent: &str,
    depth: usize,
    out: &mut BTreeMap<String, (usize, usize)>,
    errors: &mut Vec<String>,
) {
    let path = if parent.is_empty() { c.id.to_string() } else { format!("{parent}/{}", c.id) };
    let e = out.entry(path.clone()).or_default();
    e.0 += 1;
    e.1 += c.data.len();
    let Some(it) = inspect_children(c) else { return };
    if depth >= MAX_DEPTH {
        errors.push(format!("{path} at {:#x}: nested more than {MAX_DEPTH} levels deep; not counted", c.offset));
        return;
    }
    for child in it {
        match child {
            Ok(child) => count(child, &path, depth + 1, out, errors),
            Err(e) => {
                errors.push(format!("{path}: {e}"));
                break;
            }
        }
    }
}
