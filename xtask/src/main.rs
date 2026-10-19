//! Workspace tasks: `cargo xtask gen-proto [--check]`.
//!
//! `gen-proto` loads and validates `protocol/` and writes the generated message types to
//! `crates/trove-codec/src/generated/`; it also regenerates the generator's test fixture
//! (`crates/trove-codec/tests/fixtures/gen-fixture/` to `crates/trove-codec/tests/generated/`). With
//! `--check` it writes nothing and exits non-zero when a committed file differs from what it would write.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use trove_proto_gen::{GeneratedFile, HEADER};
use trove_schema::{Catalog, SchemaSet};

#[derive(Parser)]
#[command(name = "xtask", about = "TrovePS workspace tasks")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Generate Rust message types from protocol/ into crates/trove-codec/src/generated/.
    GenProto {
        /// Write nothing; fail when the committed generated files are stale.
        #[arg(long)]
        check: bool,
    },
}

/// One output directory and the files that belong in it.
struct Job {
    out_dir: PathBuf,
    files: Vec<GeneratedFile>,
}

fn workspace_root() -> Result<PathBuf> {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .context("xtask is not inside the workspace")
}

fn jobs(root: &Path) -> Result<Vec<Job>> {
    let catalog = Catalog::load(root.join("protocol")).context("loading protocol/")?;
    let protocol = Job {
        out_dir: root.join("crates/trove-codec/src/generated"),
        files: trove_proto_gen::generate_catalog(&catalog)?,
    };

    let fixture_dir = root.join("crates/trove-codec/tests/fixtures/gen-fixture");
    let fixture = SchemaSet::load(&fixture_dir)
        .with_context(|| format!("loading the generator fixture {}", fixture_dir.display()))?;
    let fixture = Job {
        out_dir: root.join("crates/trove-codec/tests/generated"),
        files: vec![GeneratedFile {
            path: PathBuf::from(format!(
                "{}.rs",
                trove_proto_gen::module_name(fixture.name())
            )),
            contents: trove_proto_gen::generate_set(&fixture)?,
        }],
    };
    Ok(vec![protocol, fixture])
}

/// Generated `.rs` files already in `dir` (recognised by the header line).
fn existing_generated(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return Ok(found);
    };
    for entry in entries {
        let path = entry?.path();
        if path.extension().is_some_and(|e| e == "rs")
            && fs::read_to_string(&path).is_ok_and(|text| text.starts_with(HEADER))
        {
            found.push(path);
        }
    }
    found.sort();
    Ok(found)
}

fn gen_proto(check: bool) -> Result<()> {
    let root = workspace_root()?;
    let mut stale = Vec::new();
    for job in jobs(&root)? {
        let wanted: Vec<PathBuf> = job
            .files
            .iter()
            .map(|f| job.out_dir.join(&f.path))
            .collect();
        for file in &job.files {
            let path = job.out_dir.join(&file.path);
            let current = fs::read_to_string(&path).ok();
            if current.as_deref() == Some(file.contents.as_str()) {
                continue;
            }
            if check {
                stale.push(path);
            } else {
                fs::create_dir_all(&job.out_dir)
                    .with_context(|| format!("creating {}", job.out_dir.display()))?;
                fs::write(&path, &file.contents)
                    .with_context(|| format!("writing {}", path.display()))?;
                println!(
                    "wrote {}",
                    path.strip_prefix(&root).unwrap_or(&path).display()
                );
            }
        }
        for path in existing_generated(&job.out_dir)? {
            if wanted.contains(&path) {
                continue;
            }
            if check {
                stale.push(path);
            } else {
                fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
                println!(
                    "removed {}",
                    path.strip_prefix(&root).unwrap_or(&path).display()
                );
            }
        }
    }
    if !stale.is_empty() {
        let list: Vec<String> = stale
            .iter()
            .map(|p| p.strip_prefix(&root).unwrap_or(p).display().to_string())
            .collect();
        bail!(
            "generated code is stale; run `cargo xtask gen-proto`:\n  {}",
            list.join("\n  ")
        );
    }
    if check {
        println!("generated code is up to date");
    }
    Ok(())
}

fn main() -> Result<()> {
    match Cli::parse().command {
        Command::GenProto { check } => gen_proto(check),
    }
}
