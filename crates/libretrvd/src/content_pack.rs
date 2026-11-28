//! `trvd content-pack`: a mini-install of only what trvd reads from the configured install
//! (libretrv-content's [`pack`]), for a small machine's disk.
//!
//! trvd loads everything a start loads ([`startup::prepare`]) while every entry read is noted,
//! then writes into a new folder: those entries whole, plus every prefab, blueprint (an admin's
//! `!stamp` reads them while trvd runs) and English language file; the names alone of the
//! models, the ui and the particles, and of every other entry of a directory it keeps, since trvd
//! lists them (the store's images, the auras' particles); and the root files of the build
//! fingerprint. Textures, audio, movies, the other languages and the client's programs stay out.
//! Pointing `install.path` at the pack, trvd starts as from the install.
//!
//! The pack is game content: each operator makes their own from their own install and never
//! shares it. A game patch needs a new pack.

use std::collections::{BTreeSet, HashSet};
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use libretrv_content::pack::{self, Keep, PackStats};
use libretrv_content::{Entry, Install};

use crate::config::Config;
use crate::startup;

/// Entries kept whole whatever a start read: trvd reads blueprints while it runs, and the
/// prefabs and English strings a start reads depend on the configuration.
const WHOLE: [&str; 3] = ["prefabs/**", "blueprints/**", "languages/en/**"];
/// Entries kept by name: trvd lists them, or reads the models a start needs.
const NAMED: [&str; 3] = ["models/**", "ui/**", "particles/**"];

/// Writes the pack of the install `config_path` names into `out_dir` (new or empty), reporting
/// to `out`; false on any problem.
pub fn write_content_pack(config_path: &Path, out_dir: &Path, out: &mut dyn Write) -> bool {
    match write(config_path, out_dir, out) {
        Ok(()) => true,
        Err(error) => {
            let _ = writeln!(out, "error: {error}");
            false
        }
    }
}

fn write(config_path: &Path, out_dir: &Path, out: &mut dyn Write) -> Result<(), String> {
    let config = Config::load(config_path).map_err(|error| error.to_string())?;
    let root = &config.install.path;
    if resolved(out_dir).starts_with(resolved(root)) {
        return Err(format!(
            "{} lies inside the install, which trvd never writes",
            out_dir.display()
        ));
    }
    pack::record_reads(true);
    let loaded = startup::prepare(&config).and_then(|prepared| prepared.world_entry());
    pack::record_reads(false);
    loaded.map_err(|error| format!("a start of this configuration fails: {error}"))?;
    let read = pack::recorded_reads();
    let _ = writeln!(out, "a start read {} entries", read.len());

    let install = Install::open(root).map_err(|error| error.to_string())?;
    let keep = choose(&install, &read)?;
    let stats =
        pack::write(&install, |entry| keep(entry), out_dir).map_err(|error| error.to_string())?;
    report(out, out_dir, &stats);
    Ok(())
}

/// `path` as the system resolves it once its missing part is made: `..` and every symlink of
/// its existing part followed, so that no spelling of a folder inside the install passes for
/// one outside it.
fn resolved(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    let mut resolved = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                resolved.pop();
            }
            part => {
                resolved.push(part);
                if let Ok(real) = resolved.canonicalize() {
                    resolved = real;
                }
            }
        }
    }
    resolved
}

/// What the pack keeps of each entry: whole when a start read it or [`WHOLE`] names it, its
/// name when [`NAMED`] does or its directory holds one kept whole.
fn choose<'a>(
    install: &'a Install,
    read: &BTreeSet<String>,
) -> Result<impl Fn(&Entry) -> Option<Keep> + 'a, String> {
    let matching = |patterns: [&str; 3]| -> Result<HashSet<&'a str>, String> {
        let mut paths = HashSet::new();
        for pattern in patterns {
            let entries = install
                .entries(pattern)
                .map_err(|error| error.to_string())?;
            paths.extend(entries.map(Entry::path));
        }
        Ok(paths)
    };
    let mut whole = matching(WHOLE)?;
    whole.extend(
        install
            .iter()
            .map(Entry::path)
            .filter(|path| read.contains(*path)),
    );
    let dirs: HashSet<&str> = install
        .iter()
        .filter(|entry| whole.contains(entry.path()))
        .map(Entry::dir)
        .collect();
    let named = matching(NAMED)?;
    Ok(move |entry: &Entry| {
        if whole.contains(entry.path()) {
            Some(Keep::Data)
        } else if named.contains(entry.path()) || dirs.contains(entry.dir()) {
            Some(Keep::Listing)
        } else {
            None
        }
    })
}

fn report(out: &mut dyn Write, dir: &Path, stats: &PackStats) {
    let mib = |bytes: u64| bytes as f64 / f64::from(1 << 20);
    let _ = writeln!(
        out,
        "pack {}: {} directories, {} entries whole ({:.1} MiB), {} by name, {} left out",
        dir.display(),
        stats.dirs,
        stats.data_entries,
        mib(stats.data_bytes),
        stats.listed_entries,
        stats.dropped_entries
    );
    let _ = writeln!(
        out,
        "on disk: archives {:.1} MiB, indexes {:.1} MiB, manifest and exe {:.1} MiB; {:.1} MiB in all",
        mib(stats.archive_bytes),
        mib(stats.index_bytes),
        mib(stats.root_bytes),
        mib(stats.total_bytes())
    );
    let _ = writeln!(
        out,
        "next: set install.path to {} and run trvd check-config; keep the pack to yourself",
        dir.display()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pack_inside_the_install_is_refused_however_it_is_spelled() {
        let dir = tempfile::tempdir().unwrap();
        let install = dir.path().join("Live");
        let beside = dir.path().join("elsewhere");
        std::fs::create_dir_all(&install).unwrap();
        std::fs::create_dir_all(&beside).unwrap();
        let link = dir.path().join("link");
        std::os::unix::fs::symlink(&install, &link).unwrap();
        let config = dir.path().join("trvd.yaml");
        std::fs::write(
            &config,
            format!(
                "install:\n  path: {}\nlisten:\n  as: [127.0.0.1:6560]\n  world: [127.0.0.1]\n\
                 world:\n  public_world_address: 127.0.0.1\n  entry_content: {}\n",
                install.display(),
                dir.path().join("hub.jsonl").display()
            ),
        )
        .unwrap();
        for out_dir in [beside.join("../Live/pack"), link.join("pack")] {
            let mut said = Vec::new();
            assert!(!write_content_pack(&config, &out_dir, &mut said));
            let said = String::from_utf8(said).unwrap();
            assert!(said.contains("lies inside the install"), "{said}");
        }
    }
}
