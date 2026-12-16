//! data/used_on_grant.yaml on the install's content (`TRV_INSTALL`, else skipped).

use std::collections::BTreeMap;
use std::sync::Arc;

use libretrv_world::WorldContent;
use libretrv_world::used_on_grant::{Use, UsedOnGrant, use_of};

use crate::common::install_root;

/// Every item the file names is the install's, marked, and its use is served, but in a group that
/// says why not (`unserved`), whose items' uses are all unserved: a group trvd comes to serve fails
/// until its reason goes.
#[test]
fn every_item_used_on_grant_is_the_installs_and_its_use_is_served_or_says_why() {
    let Some(root) = install_root() else {
        return;
    };
    let install = libretrv_content::Install::open(root).expect("the install opens");
    let content = Arc::new(WorldContent::from_install(&install, "en").expect("the content"));
    let (mut missing, mut wrong) = (Vec::new(), Vec::new());
    let mut kinds = BTreeMap::<&str, usize>::new();
    for group in &UsedOnGrant::builtin().groups {
        for item in &group.items {
            let Some(def) = content.items.get(item).filter(|def| def.used_on_grant) else {
                missing.push(item);
                continue;
            };
            let used = use_of(&content, def);
            if used.served() == group.unserved.is_some() {
                wrong.push(format!("{item}: {used:?}, unserved {:?}", group.unserved));
            }
            let kind = match used {
                Use::Adventure(_) => "adventure",
                Use::Crate(_) => "crate",
                Use::Product(_) => "product",
                Use::Pick(_) => "pick",
                Use::Ring => "ring",
                Use::Puts { .. } => "puts",
                Use::Gone => "gone",
                Use::Unserved(_) => "unserved",
            };
            *kinds.entry(kind).or_default() += 1;
        }
    }
    eprintln!("{kinds:?}");
    assert!(missing.is_empty(), "not the install's: {missing:#?}");
    assert!(wrong.is_empty(), "{}: {wrong:#?}", wrong.len());
}
