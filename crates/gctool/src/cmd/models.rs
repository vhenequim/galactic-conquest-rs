use std::path::PathBuf;

use anyhow::{Result, bail};

#[derive(clap::Args)]
pub struct Args {
    /// A .lvl file or a folder of them.
    pub input: PathBuf,
}

pub fn run(_args: Args) -> Result<()> {
    bail!("not implemented yet")
}
