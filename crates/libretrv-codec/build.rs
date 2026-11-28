//! Generates the message types of `src/generated/mod.rs` from their schema sets into `OUT_DIR`: each
//! set's items in `<module>.rs` and its module text in `<module>.md`.
//!
//! The list of sets is fixed, the same one mod.rs names. Each set is loaded on its own with
//! `SchemaSet::load`, so a half-written profile or a new set folder under `protocol/schemas/` can neither
//! break nor change the build. Cargo is given every file of a set as well as its folders, so the
//! build's record of its sources (the dep-info file next to each binary, such as `trvcap.d`) lists
//! the YAML files.

use std::path::{Path, PathBuf};
use std::{env, fs};

use libretrv_schema::SchemaSet;

/// The sets mod.rs includes, relative to this crate.
const SETS: [&str; 4] = [
    "../../protocol/schemas/exe-103-457",
    "../../protocol/schemas/p1-103-455",
    "../../protocol/schemas/p1-103-453",
    "tests/fixtures/gen-fixture",
];

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets OUT_DIR"));
    for dir in SETS {
        rerun_if_changed(Path::new(dir));
        let set = SchemaSet::load(Path::new(dir)).unwrap_or_else(|err| panic!("{dir}: {err}"));
        let module = libretrv_proto_gen::module_name(set.name());
        let code = libretrv_proto_gen::generate_set(&set).unwrap_or_else(|err| panic!("{err}"));
        for (ext, text) in [("rs", code), ("md", libretrv_proto_gen::module_doc(&set))] {
            let path = out.join(format!("{module}.{ext}"));
            fs::write(&path, text).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
        }
    }
}

/// Reruns this script when `path` or anything under it changes: a folder for new files, and each file,
/// in sorted order.
fn rerun_if_changed(path: &Path) {
    println!("cargo::rerun-if-changed={}", path.display());
    if path.is_dir() {
        let mut entries: Vec<_> = fs::read_dir(path)
            .unwrap_or_else(|err| panic!("{}: {err}", path.display()))
            .map(|entry| entry.expect("folder entry").path())
            .collect();
        entries.sort();
        for entry in entries {
            rerun_if_changed(&entry);
        }
    }
}
