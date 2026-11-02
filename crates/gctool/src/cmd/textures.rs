//! `gctool textures`: decode every `tex_` to PNG and write a manifest.
//!
//! Output naming (`<out>` defaults to `out/textures`):
//!
//! - `<name>.png`: best format ([`texture::choose_best`]), mip 0. `<name>` is
//!   [`texture::file_stem`]: the texture NAME lowercased, with characters
//!   Windows forbids in file names replaced by `_` and non-ASCII bytes
//!   written as `~xx`. Models reference textures by this same name.
//! - Cubemaps write one file per face, `<name>_face<i>.png`, in D3D face
//!   order: +X, -X, +Y, -Y, +Z, -Z.
//! - The volume texture writes its depth slices stacked top to bottom.
//! - `--all-formats` adds `<name>__<format>[...].png` for every stored
//!   format (the best one included); `--all-mips` adds `_mip<m>` files.
//!
//! All PNGs are 8-bit RGBA. Duplicates (the same texture munged into several
//! files or sub-levels) are found by output file name, so two names that map
//! to the same file count as duplicates rather than overwrite each other. Only
//! the first occurrence in sorted file order that parses and decodes is
//! written; one that fails leaves the next occurrence to be the kept one.
//!
//! The run exits with an error when anything failed: a file that is not
//! UCFB, a truncated chunk list, or a texture that does not parse, decode or
//! write.
//!
//! `<out>/manifest.csv` is always written, even with `--list`. It has one row
//! per `tex_` occurrence (duplicates and failures included) in sorted file
//! order, so it is stable across runs. Columns:
//!
//! | column | meaning |
//! |---|---|
//! | `name` | texture NAME as stored (case kept) |
//! | `file` | output PNG stem (lowercased, sanitised); cubemaps add `_face<i>` |
//! | `source_lvl` | `.lvl` path relative to `_lvl_pc` (or to the input), `/` separated |
//! | `sublevel_hash` | FNV-1a hash of the `lvl_` sub-level, 8 hex digits, empty at top level |
//! | `kept` | 1 for the occurrence that was written, 0 for duplicates and failures |
//! | `duplicates` | on kept rows, how many other decodable occurrences share the file name |
//! | `chosen_format` | format picked by `choose_best` |
//! | `width`, `height`, `depth`, `mips`, `faces`, `kind` | of the chosen format |
//! | `alpha` | `opaque`, `binary` (only 0 and 255) or `blended`, from mip 0 of the chosen format |
//! | `content_hash` | FNV-1a 64 of every body of the chosen format, to spot duplicates that differ |
//! | `formats` | all stored formats in file order, `;` separated |
//! | `error` | why parsing or decoding failed; other columns may then be empty |

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::io::{BufWriter, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Instant;

use anyhow::{Context, Result, ensure};
use swbf_assets::texture::{self, Format, Image, Kind, Texture, TextureFormat};
use ucfb::Chunk;

#[derive(clap::Args)]
pub struct Args {
    /// A .lvl file or a folder of them [default: the install's _lvl_pc].
    pub input: Option<PathBuf>,
    /// Output folder for PNGs and manifest.csv.
    #[arg(long, default_value = "out/textures")]
    pub out: PathBuf,
    /// Only textures whose name contains this (case-insensitive).
    #[arg(long)]
    pub filter: Option<String>,
    /// Print a table instead of writing PNGs (the manifest is still written).
    #[arg(long)]
    pub list: bool,
    /// Also write every stored format as `<name>__<format>.png`.
    #[arg(long)]
    pub all_formats: bool,
    /// Also write every mip level as `..._mip<m>.png`.
    #[arg(long)]
    pub all_mips: bool,
}

/// One `tex_` occurrence, as it goes into the manifest.
#[derive(Default)]
struct Row {
    name: String,
    stem: String,
    /// Dedupe key: the output stem before any cubemap `_face0` suffix.
    key: String,
    source: String,
    sublevel: Option<u32>,
    kept: bool,
    duplicates: usize,
    chosen: Option<Format>,
    width: u16,
    height: u16,
    depth: u16,
    mips: u16,
    faces: usize,
    kind: String,
    alpha: &'static str,
    content_hash: Option<u64>,
    formats: Vec<Format>,
    error: Option<String>,
}

#[derive(Default)]
struct Totals {
    files: usize,
    files_with_tex: usize,
    occurrences: usize,
    pngs: usize,
    by_chosen: BTreeMap<Format, usize>,
    by_stored: BTreeMap<Format, usize>,
    /// Problems with whole files (not UCFB, truncated chunk lists).
    file_errors: Vec<String>,
}

pub fn run(args: Args) -> Result<()> {
    let start = Instant::now();
    let input = crate::input_or_install(args.input.clone())?;
    let files = crate::lvl_files(&input)?;
    let base = source_base(&input);
    let filter = args.filter.as_deref().map(str::to_ascii_lowercase);
    std::fs::create_dir_all(&args.out).with_context(|| format!("creating {}", args.out.display()))?;

    let mut rows: Vec<Row> = Vec::new();
    // Dedupe key -> row index of the kept occurrence.
    let mut first: HashMap<String, usize> = HashMap::new();
    let mut totals = Totals { files: files.len(), ..Totals::default() };

    for path in &files {
        let bytes = crate::read_file(path)?;
        let source = relative(path, &base);
        let root = match Chunk::root(&bytes) {
            Ok(r) => r,
            Err(e) => {
                totals.file_errors.push(format!("{source}: {e}"));
                continue;
            }
        };
        let (texes, walk_errors) = swbf_assets::assets_of(root, b"tex_");
        totals.file_errors.extend(walk_errors.iter().map(|e| format!("{source}: {e}")));
        if !texes.is_empty() {
            totals.files_with_tex += 1;
        }
        let mut jobs = Vec::new();
        for (chunk, sublevel) in texes {
            let mut row = Row { source: source.clone(), sublevel, ..Row::default() };
            let parsed = Texture::parse(chunk);
            row.name = match &parsed {
                Ok(t) => t.name.clone().into_owned(),
                Err(_) => swbf_assets::asset_name(chunk).unwrap_or_default().into_owned(),
            };
            if filter.as_ref().is_some_and(|f| !row.name.to_ascii_lowercase().contains(f)) {
                continue;
            }
            totals.occurrences += 1;
            row.stem = texture::file_stem(&row.name);
            row.key = row.stem.clone();
            let decoded = match parsed {
                Ok(t) => match describe(&t, &mut row, &mut totals) {
                    Ok(img) => Some((t, img)),
                    Err(e) => {
                        row.error = Some(format!("{e:#}"));
                        None
                    }
                },
                Err(e) => {
                    row.error = Some(e.to_string());
                    None
                }
            };
            // Only an occurrence that decodes can be the kept one; a failed
            // one leaves the name free for a later, good copy.
            if let Some((t, img)) = decoded {
                match first.get(&row.key) {
                    Some(&i) => {
                        rows[i].duplicates += 1;
                        if !rows[i].name.eq_ignore_ascii_case(&row.name) {
                            eprintln!(
                                "note: {:?} in {source} writes the same file as {:?} in {}; kept the first",
                                row.name, rows[i].name, rows[i].source
                            );
                        }
                    }
                    None => {
                        first.insert(row.key.clone(), rows.len());
                        row.kept = true;
                        if !args.list {
                            jobs.push(Job { row: rows.len(), tex: t, mip0: img });
                        }
                    }
                }
            }
            rows.push(row);
        }
        for (row, result) in export_all(jobs, &args) {
            match result {
                Ok(n) => totals.pngs += n,
                Err(e) => {
                    // Not written after all: let a later file supply it.
                    let r = &mut rows[row];
                    r.error = Some(format!("{e:#}"));
                    r.kept = false;
                    if first.get(&r.key) == Some(&row) {
                        first.remove(&r.key);
                    }
                }
            }
        }
    }
    for e in &totals.file_errors {
        eprintln!("FAIL {e}");
    }
    for r in rows.iter().filter(|r| r.error.is_some()) {
        eprintln!("FAIL {} in {}: {}", r.name, r.source, r.error.as_deref().unwrap_or(""));
    }

    if args.list {
        print_table(&rows);
    }
    let manifest = args.out.join("manifest.csv");
    write_manifest(&manifest, &rows)?;
    let failures = print_summary(&rows, &totals, start, &manifest);
    ensure!(failures == 0, "{failures} failures");
    Ok(())
}

/// Fill the manifest fields of `row` from a parsed texture and return the
/// decoded face 0, mip 0 of its best format.
fn describe(t: &Texture<'_>, row: &mut Row, totals: &mut Totals) -> Result<Image> {
    row.formats = t.formats.iter().map(|f| f.format).collect();
    for f in &row.formats {
        *totals.by_stored.entry(*f).or_default() += 1;
    }
    let best = t.best().context("texture has no formats")?;
    row.chosen = Some(best.format);
    row.width = best.width;
    row.height = best.height;
    row.depth = best.depth;
    row.mips = best.mip_count;
    row.faces = best.faces.len();
    row.kind = best.kind.to_string();
    row.content_hash = Some(content_hash(best));
    if best.kind == Kind::Cube {
        row.stem = format!("{}_face0", row.stem);
    }
    let img = texture::decode(best, 0, 0).with_context(|| format!("decoding {}", best.format))?;
    row.alpha = alpha_class(&img);
    *totals.by_chosen.entry(best.format).or_default() += 1;
    Ok(img)
}

/// PNG export of one kept texture.
struct Job<'a> {
    row: usize,
    tex: Texture<'a>,
    mip0: Image,
}

/// Run export jobs on all cores (PNG encoding dominates a sweep). Returns
/// each job's row index with the number of files written or the error.
fn export_all(jobs: Vec<Job<'_>>, args: &Args) -> Vec<(usize, Result<usize>)> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(jobs.len().max(1));
    let queue = Mutex::new(jobs.into_iter());
    let results = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let next = queue.lock().ok().and_then(|mut q| q.next());
                    let Some(job) = next else { break };
                    let row = job.row;
                    let r = export(job, args);
                    if let Ok(mut out) = results.lock() {
                        out.push((row, r));
                    }
                }
            });
        }
    });
    results.into_inner().unwrap_or_default()
}

/// Write the default PNG(s) of a texture plus whatever `--all-formats` and
/// `--all-mips` ask for. Returns the number of files written.
fn export(job: Job<'_>, args: &Args) -> Result<usize> {
    let t = &job.tex;
    let best = t.best().context("texture has no formats")?;
    let stem = texture::file_stem(&t.name);
    let mut n = write_format(best, &args.out, &stem, args.all_mips, Some(job.mip0))?;
    if args.all_formats {
        for tf in &t.formats {
            let stem = format!("{stem}__{}", tf.format.name().to_ascii_lowercase());
            n += write_format(tf, &args.out, &stem, args.all_mips, None)?;
        }
    }
    Ok(n)
}

/// Write mip 0 (or every mip) of every face of one format. `mip0` reuses an
/// already decoded face 0, mip 0. Returns the number of files written.
fn write_format(tf: &TextureFormat<'_>, out: &Path, stem: &str, all_mips: bool, mip0: Option<Image>) -> Result<usize> {
    let mut mip0 = mip0;
    let mips = if all_mips { usize::from(tf.mip_count) } else { 1 };
    let mut n = 0;
    for face in 0..tf.faces.len() {
        for mip in 0..mips {
            let img = match (face, mip, mip0.take()) {
                (0, 0, Some(img)) => img,
                _ => texture::decode(tf, face, mip)
                    .with_context(|| format!("decoding {} face {face} mip {mip}", tf.format))?,
            };
            let mut name = stem.to_owned();
            if tf.faces.len() > 1 {
                let _ = write!(name, "_face{face}");
            }
            if mip > 0 {
                let _ = write!(name, "_mip{mip}");
            }
            write_png(&out.join(format!("{name}.png")), &img)?;
            n += 1;
        }
    }
    Ok(n)
}

fn write_png(path: &Path, img: &Image) -> Result<()> {
    let file = std::fs::File::create(path).with_context(|| format!("creating {}", path.display()))?;
    let mut enc = png::Encoder::new(BufWriter::new(file), img.width, img.height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    let mut w = enc.write_header().with_context(|| format!("writing {}", path.display()))?;
    w.write_image_data(&img.rgba).with_context(|| format!("writing {}", path.display()))?;
    w.finish().with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

/// `opaque`, `binary` (only 0 and 255) or `blended`.
fn alpha_class(img: &Image) -> &'static str {
    let mut opaque = true;
    for &a in img.rgba.iter().skip(3).step_by(4) {
        match a {
            255 => {}
            0 => opaque = false,
            _ => return "blended",
        }
    }
    if opaque { "opaque" } else { "binary" }
}

/// FNV-1a 64 over every body of a format, in face/mip order.
fn content_hash(tf: &TextureFormat<'_>) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for body in tf.faces.iter().flatten() {
        for &b in *body {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    h
}

/// Folder that manifest paths are relative to: the install's `_lvl_pc` if the
/// input is inside it, else the input folder (or a file's parent).
fn source_base(input: &Path) -> PathBuf {
    let input = input.canonicalize().unwrap_or_else(|_| input.to_owned());
    if let Some(lvl) = swbf_assets::install::find().map(|r| swbf_assets::install::lvl_dir(&r))
        && let Ok(lvl) = lvl.canonicalize()
        && input.starts_with(&lvl)
    {
        return lvl;
    }
    if input.is_file() { input.parent().map(Path::to_owned).unwrap_or_default() } else { input }
}

fn relative(path: &Path, base: &Path) -> String {
    let path = path.canonicalize().unwrap_or_else(|_| path.to_owned());
    let rel = path.strip_prefix(base).unwrap_or(&path);
    rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_owned() }
}

fn write_manifest(path: &Path, rows: &[Row]) -> Result<()> {
    let file = std::fs::File::create(path).with_context(|| format!("creating {}", path.display()))?;
    let mut w = BufWriter::new(file);
    writeln!(
        w,
        "name,file,source_lvl,sublevel_hash,kept,duplicates,chosen_format,width,height,depth,mips,faces,kind,alpha,content_hash,formats,error"
    )?;
    for r in rows {
        let ok = r.chosen.is_some();
        let num = |v: usize| if ok { v.to_string() } else { String::new() };
        let fields = [
            csv_field(&r.name),
            csv_field(&r.stem),
            csv_field(&r.source),
            r.sublevel.map(|h| format!("{h:08x}")).unwrap_or_default(),
            u8::from(r.kept).to_string(),
            if r.kept { r.duplicates.to_string() } else { String::new() },
            r.chosen.map(Format::name).unwrap_or_default(),
            num(r.width.into()),
            num(r.height.into()),
            num(r.depth.into()),
            num(r.mips.into()),
            num(r.faces),
            r.kind.clone(),
            r.alpha.to_owned(),
            r.content_hash.map(|h| format!("{h:016x}")).unwrap_or_default(),
            r.formats.iter().map(|f| f.name()).collect::<Vec<_>>().join(";"),
            csv_field(r.error.as_deref().unwrap_or("")),
        ];
        writeln!(w, "{}", fields.join(","))?;
    }
    w.flush().with_context(|| format!("writing {}", path.display()))?;
    Ok(())
}

fn print_table(rows: &[Row]) {
    println!(
        "{:<40} {:>9} {:>4} {:>5} {:<6} {:<9} {:<26} source",
        "name", "size", "mips", "faces", "kind", "chosen", "formats"
    );
    for r in rows {
        let dup = if r.kept { ' ' } else { '*' };
        let formats = r.formats.iter().map(|f| f.name()).collect::<Vec<_>>().join(";");
        let chosen = r.chosen.map(Format::name).unwrap_or_else(|| "FAILED".to_owned());
        let size = format!("{}x{}", r.width, r.height);
        let lvl = r.sublevel.map(|h| format!(" [{h:08x}]")).unwrap_or_default();
        println!(
            "{dup}{:<39} {size:>9} {:>4} {:>5} {:<6} {chosen:<9} {formats:<26} {}{lvl}",
            r.name, r.mips, r.faces, r.kind, r.source
        );
    }
}

/// Print the end-of-run report; returns the number of failures.
fn print_summary(rows: &[Row], t: &Totals, start: Instant, manifest: &Path) -> usize {
    let unique = rows.iter().filter(|r| r.kept).count();
    let failures: Vec<&Row> = rows.iter().filter(|r| r.error.is_some()).collect();
    println!(
        "{} files ({} with textures), {} tex_ chunks, {} unique names, {} duplicates, {} PNGs written",
        t.files,
        t.files_with_tex,
        t.occurrences,
        unique,
        t.occurrences - unique,
        t.pngs
    );
    let fmt_counts =
        |m: &BTreeMap<Format, usize>| m.iter().map(|(f, n)| format!("{f} {n}")).collect::<Vec<_>>().join(", ");
    println!("chosen format (all occurrences): {}", fmt_counts(&t.by_chosen));
    println!("stored formats (all occurrences): {}", fmt_counts(&t.by_stored));
    println!("failures: {}", failures.len() + t.file_errors.len());
    for e in &t.file_errors {
        println!("  {e}");
    }
    for r in &failures {
        println!("  {} in {}: {}", r.name, r.source, r.error.as_deref().unwrap_or(""));
    }
    println!("manifest: {}", manifest.display());
    println!("wall time: {:.2}s", start.elapsed().as_secs_f64());
    failures.len() + t.file_errors.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_quotes_only_when_needed() {
        assert_eq!(csv_field("plain"), "plain");
        assert_eq!(csv_field("a,b"), "\"a,b\"");
        assert_eq!(csv_field("say \"hi\""), "\"say \"\"hi\"\"\"");
    }

    #[test]
    fn alpha_classes() {
        let img =
            |a: &[u8]| Image { width: a.len() as u32, height: 1, rgba: a.iter().flat_map(|&a| [0, 0, 0, a]).collect() };
        assert_eq!(alpha_class(&img(&[255, 255])), "opaque");
        assert_eq!(alpha_class(&img(&[0, 255])), "binary");
        assert_eq!(alpha_class(&img(&[0, 128])), "blended");
    }
}
