//! `gctool rules`: load the Galactic Conquest rules by running the shell
//! scripts of your install (see the `gc-data` crate) and print them as JSON.

use std::path::PathBuf;

use anyhow::{Context, Result};

#[derive(clap::Args)]
pub struct Args {
    /// The `_lvl_pc` folder, or `shell.lvl` itself [default: the install's _lvl_pc].
    pub input: Option<PathBuf>,
    /// Write the JSON to this file instead of standard output.
    #[arg(long)]
    pub out: Option<PathBuf>,
}

pub fn run(a: Args) -> Result<()> {
    let input = crate::input_or_install(a.input)?;
    let rules = if input.is_file() {
        let bytes = crate::read_file(&input)?;
        gc_data::load_rules_from_shell(&bytes)
    } else {
        gc_data::load_rules(&input)
    }
    .with_context(|| format!("loading the rules from {}", input.display()))?;
    let json = serde_json::to_string_pretty(&rules)?;
    match a.out {
        Some(path) => {
            std::fs::write(&path, json + "\n").with_context(|| format!("writing {}", path.display()))?;
            eprintln!(
                "wrote {}: {} eras, {} scenarios, {} units, {} bonuses",
                path.display(),
                rules.eras.len(),
                rules.scenarios.len(),
                rules.units.len(),
                rules.bonuses.len()
            );
        }
        None => println!("{json}"),
    }
    Ok(())
}
