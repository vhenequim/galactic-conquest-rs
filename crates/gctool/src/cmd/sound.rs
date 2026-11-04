//! `gctool sound`: a world's sound properties (`imp_weap_inf_rifle_fire`)
//! with their parameters and samples, exported to WAV for listening.
//!
//! Reads `sound/<world>.lvl` (one sub-level, `tat2gcw`), `sound/global.lvl`,
//! `sound/common.bnk` and `core.lvl` from the install, or from `--lvl-dir`.

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use swbf_assets::sound::{SoundLibrary, hash};

#[derive(clap::Args)]
pub struct Args {
    /// Property names, or `#hash` in hex.
    pub props: Vec<String>,
    /// The world's sound file (`sound/<world>.lvl`).
    #[arg(long, default_value = "tat")]
    pub world: String,
    /// The sub-level inside it: `tat2gcw` (Galactic Civil War) or `tat2cw` (Clone Wars).
    #[arg(long, default_value = "tat2gcw")]
    pub sub: String,
    /// The install's _lvl_pc folder [default: found from SWBF2_DIR or Steam].
    #[arg(long)]
    pub lvl_dir: Option<PathBuf>,
    /// Write each sample as a WAV here.
    #[arg(long)]
    pub out: Option<PathBuf>,
}

pub fn run(a: Args) -> Result<()> {
    let dir = match a.lvl_dir {
        Some(d) => d,
        None => swbf_assets::install::lvl_dir(&swbf_assets::install::find().context("no install found")?),
    };
    let lib =
        SoundLibrary::open_world(&dir, &a.world, &a.sub).with_context(|| format!("sounds in {}", dir.display()))?;
    println!("{} {}: {} properties", a.world, a.sub, lib.len());
    if a.props.is_empty() {
        bail!("name the properties to show (e.g. imp_weap_inf_rifle_fire)");
    }
    if let Some(out) = &a.out {
        std::fs::create_dir_all(out)?;
    }
    for name in &a.props {
        let h = match name.strip_prefix('#') {
            Some(hex) => u32::from_str_radix(hex, 16).with_context(|| format!("bad hash {name}"))?,
            None => hash(name),
        };
        let Some(p) = lib.property(h) else {
            println!("{name}: not found");
            continue;
        };
        let q = lib.params(p);
        println!(
            "{name}: {} samples, gain {} (dev {}), pitch {} (dev {}), distance {}..{} roll-off {}, 3D {}, loop {}, \
             probability {}, {}",
            p.samples.len(),
            q.gain,
            q.gain_dev,
            q.pitch,
            q.pitch_dev,
            q.min_distance,
            q.max_distance,
            q.roll_off,
            q.mode_3d,
            q.looping,
            q.probability,
            q.stream.map_or("bank".to_string(), |s| format!("stream #{s:08x}")),
        );
        for (i, (id, weight)) in p.samples.iter().enumerate() {
            match lib.decode(p, *id) {
                Some(Ok(pcm)) => {
                    println!(
                        "  {id:08x} weight {weight:.3}: {:.2} s, {} Hz, {} ch, peak {:.2}",
                        pcm.seconds(),
                        pcm.rate,
                        pcm.channels,
                        pcm.peak()
                    );
                    if let Some(out) = &a.out {
                        let path = out.join(format!("{}_{i}_{id:08x}.wav", name.trim_start_matches('#')));
                        std::fs::write(&path, pcm.to_wav()).with_context(|| path.display().to_string())?;
                    }
                }
                Some(Err(e)) => println!("  {id:08x}: {e}"),
                None => println!("  {id:08x}: not in the install"),
            }
        }
    }
    Ok(())
}
