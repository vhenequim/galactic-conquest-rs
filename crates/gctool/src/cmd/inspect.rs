use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::Result;
use ucfb::Chunk;

#[derive(clap::Args)]
pub struct TreeArgs {
    file: PathBuf,
    /// Stop descending below this depth.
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
    print_tree(Chunk::root(&bytes)?, 0, a.depth, a.max_children);
    Ok(())
}

pub fn stats(a: StatsArgs) -> Result<()> {
    let bytes = crate::read_file(&a.file)?;
    let mut counts = BTreeMap::new();
    count(Chunk::root(&bytes)?, "", &mut counts);
    for (path, (n, size)) in counts {
        println!("{n:>7} {size:>12}  {path}");
    }
    Ok(())
}

fn print_tree(c: Chunk<'_>, depth: usize, max_depth: usize, max_children: usize) {
    let indent = "  ".repeat(depth);
    let kids = swbf_assets::children(c);
    let name = if kids.is_some() && c.id != b"lvl_" { swbf_assets::asset_name(c).unwrap_or("") } else { "" };
    let hash = swbf_assets::sublevel_hash(c).map(|h| format!(" hash={h:08x}")).unwrap_or_default();
    println!("{indent}{} {:>10} @{:#x}{hash} {name}", c.id, c.data.len(), c.offset);
    let Some(it) = kids else { return };
    if depth >= max_depth {
        return;
    }
    let mut n = 0;
    for child in it {
        match child {
            Ok(child) => {
                if n < max_children {
                    print_tree(child, depth + 1, max_depth, max_children);
                }
                n += 1;
            }
            Err(e) => {
                println!("{indent}  !! {e}");
                break;
            }
        }
    }
    if n > max_children {
        println!("{indent}  ... {} more", n - max_children);
    }
}

fn count(c: Chunk<'_>, parent: &str, out: &mut BTreeMap<String, (usize, usize)>) {
    let path = if parent.is_empty() { c.id.to_string() } else { format!("{parent}/{}", c.id) };
    let e = out.entry(path.clone()).or_default();
    e.0 += 1;
    e.1 += c.data.len();
    if let Some(it) = swbf_assets::children(c) {
        for child in it.flatten() {
            count(child, &path, out);
        }
    }
}
