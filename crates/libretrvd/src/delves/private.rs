//! The private Delve Gateways, the depth steppers, on the desk (D7, plan §D7).
//!
//! A gateway lives on its hub's world host (`crate::world::host::delves::gateway`), which keeps its
//! 0x3b4, its group and its timing; the desk keeps what crosses the hubs: the one membership index
//! (`super::Members`, an account in one queue at most), which gateways there are
//! ([`GatewayKinds`], read from the install) and the launch. A rush comes here as [`Ask::Rush`]:
//! every member is told `$Delve_WorldGenerating` on its AS connection, the delve of the gateway's
//! order is made, and the members still in a world go in at the order's time, about 2 s after
//! the rush (OBSERVED 2.00-2.36 s, gap-1-9 §3).
//!
//! [`GatewayKinds`] reads the item's 0x3da (min depth, forced entries, tier, cap) and the placed
//! prefab's 0x3b4 s1 f13 (the depth selector) through libretrv-content's delve readers
//! ([`libretrv_content::tables::DelveDefaults`]).
//!
//! [`Ask::Rush`]: super::Ask::Rush

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, LazyLock};

use libretrv_content::Install;
use libretrv_content::tables::{DelveDefaults, Prefab};
use libretrv_store::WorldId;
use libretrv_world::delves::store::Bucket;
use libretrv_world::delves::{DelveOrder, ForcedEntry};
use serde::Deserialize;
use tracing::{info, warn};

use crate::server::Shared;

/// `data/delves/gateways.yaml`, D7's own.
const GATEWAYS_YAML: &str = include_str!("../../../../data/delves/gateways.yaml");

/// The #INFO line every member of a rushed gateway is told (OBSERVED on the AS, 3 of 3).
pub(crate) const GENERATING: &str = "$Delve_WorldGenerating";

/// gateways.yaml (module docs; each value's mark is the file's).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub(crate) struct GatewayData {
    #[serde(rename = "src")]
    _src: String,
    pub(crate) matchmaker_tick_ms: u64,
    pub(crate) replies: Replies,
    pub(crate) throttle: ThrottleRow,
    pub(crate) kinds: Vec<KindRow>,
    pub(crate) sign_lines: BTreeMap<String, String>,
    pub(crate) refund: RefundRow,
    pub(crate) queued_effect: String,
}

/// Each answer's delay, `[low, high]` ms ([`Replies::wait`]).
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub(crate) struct Replies {
    pub(crate) queued: [u64; 2],
    pub(crate) depth_success: [u64; 2],
    pub(crate) ready: [u64; 2],
    pub(crate) ready_success: [u64; 2],
    pub(crate) rush: [u64; 2],
    pub(crate) generating: [u64; 2],
    pub(crate) removed: [u64; 2],
    pub(crate) transfer: [u64; 2],
}

impl Replies {
    /// The middle of `range` (ours), as a duration.
    pub(crate) fn wait(range: [u64; 2]) -> std::time::Duration {
        std::time::Duration::from_millis(range[0].midpoint(range[1]))
    }
}

/// The throttle's bucket as the file writes it.
#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub(crate) struct ThrottleRow {
    pub(crate) cap: f32,
    pub(crate) period_s: f32,
}

impl ThrottleRow {
    /// D0c's bucket of it.
    pub(crate) fn bucket(self) -> Bucket {
        Bucket {
            cap: self.cap,
            period_s: self.period_s,
        }
    }
}

/// One kind of gateway served.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub(crate) struct KindRow {
    pub(crate) name: String,
    pub(crate) enabled: bool,
    pub(crate) paths: Vec<String>,
    #[serde(default)]
    pub(crate) tag: Option<String>,
}

/// The refund's keys.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(missing_docs)]
pub(crate) struct RefundRow {
    pub(crate) t2: String,
    pub(crate) other: String,
}

impl GatewayData {
    /// The file built in.
    pub(crate) fn builtin() -> &'static Self {
        static BUILTIN: LazyLock<GatewayData> = LazyLock::new(|| {
            GatewayData::parse(GATEWAYS_YAML).expect("built-in delve gateway data")
        });
        &BUILTIN
    }

    /// Reads a gateways file.
    ///
    /// # Errors
    ///
    /// The YAML's error, or a range whose low end is past its high end.
    pub(crate) fn parse(text: &str) -> Result<Self, String> {
        let data: Self = serde_norway::from_str(text).map_err(|error| error.to_string())?;
        let r = data.replies;
        let ranges = [
            r.queued,
            r.depth_success,
            r.ready,
            r.ready_success,
            r.rush,
            r.generating,
            r.removed,
            r.transfer,
        ];
        if ranges.iter().any(|[low, high]| low > high) {
            return Err("gateways.yaml: a reply range runs backwards".to_owned());
        }
        Ok(data)
    }

    /// The kind row an item at `path` (ASCII case ignored) with forced entries `forced` is, if any
    /// enabled one takes it.
    fn kind_of(&self, path: &str, forced: &[ForcedEntry]) -> Option<&KindRow> {
        let path = path.to_ascii_lowercase();
        self.kinds.iter().filter(|kind| kind.enabled).find(|kind| {
            let under =
                (kind.paths.iter()).any(|prefix| path.starts_with(&prefix.to_ascii_lowercase()));
            let tagged = (kind.tag.as_ref()).is_none_or(|tag| {
                forced
                    .iter()
                    .any(|entry| entry.name.eq_ignore_ascii_case(tag))
            });
            under && tagged
        })
    }

    /// The sign lines (0x3b4 s11) of `forced`, in its order.
    pub(crate) fn sign_lines(&self, forced: &[ForcedEntry]) -> Vec<String> {
        (forced.iter())
            .filter_map(|entry| self.sign_lines.get(&entry.name).cloned())
            .collect()
    }

    /// The refund's key for a gateway of 0x3da tier `tier`.
    pub(crate) fn refund_key(&self, tier: i64) -> &str {
        if tier == 2 {
            &self.refund.t2
        } else {
            &self.refund.other
        }
    }
}

/// One gateway item: what its prefab and the one it places say (FACT, read from the install).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct GatewayKind {
    /// The data's kind ([`KindRow::name`]).
    pub(crate) kind: String,
    /// The item's prefab path.
    pub(crate) item: String,
    /// The item's 0x3da f0: the least depth (s6).
    pub(crate) min_depth: i64,
    /// Its 0x3da f1: the forced entries (s10, the order's f28.f1).
    pub(crate) forced: Vec<ForcedEntry>,
    /// Its 0x3da f2: the tier (s12).
    pub(crate) tier: i64,
    /// Its 0x3da f3: Max Floors (s18, f28.f7).
    pub(crate) cap: u32,
    /// The placed prefab's 0x3b4 s1 f13: whether its owner steps the depth in a selector; without
    /// one, the owner's Loot is Ready, then Rush (FACT the sign's texts, gap-1-9 §3.2).
    pub(crate) selector: bool,
}

/// The gateway items trvd serves, by item path ([`GatewayKinds::get`]), and the Public Delve
/// Queue sign's cap.
#[derive(Debug, Clone, Default)]
pub(crate) struct GatewayKinds {
    by_item: HashMap<String, GatewayKind>,
    /// The sign's 0x3B4 s1.18, Max Floors of a public delve (FACT, the install's prefab); `None`
    /// without the install, where world.yaml's `cap` stands.
    sign_cap: Option<u32>,
}

impl GatewayKinds {
    /// The kinds `kinds` (made-up ones in tests).
    pub(crate) fn from_kinds(kinds: impl IntoIterator<Item = GatewayKind>) -> Self {
        let by_item = kinds.into_iter();
        let by_item = by_item.map(|kind| (kind.item.to_ascii_lowercase(), kind));
        Self {
            by_item: by_item.collect(),
            sign_cap: None,
        }
    }

    /// The Public Delve Queue sign's cap (0x3B4 s1.18), when the install's prefab was read.
    pub(crate) fn sign_cap(&self) -> Option<u32> {
        self.sign_cap
    }

    /// The gateway the held item `item` places, if it is one.
    pub(crate) fn get(&self, item: &str) -> Option<&GatewayKind> {
        self.by_item.get(&item.to_ascii_lowercase())
    }

    /// How many there are.
    pub(crate) fn len(&self) -> usize {
        self.by_item.len()
    }

    /// [`GatewayKinds::read`] of the install at `root`; none, logged, when it cannot be read.
    pub(crate) fn from_install(root: &Path) -> Self {
        let read = Install::open(root).map_err(|error| error.to_string());
        let read = read.and_then(|install| {
            Self::read(&install, GatewayData::builtin()).map_err(|error| error.to_string())
        });
        match read {
            Ok(kinds) => {
                info!(
                    gateways = kinds.len(),
                    "the Delve Gateways read from the install"
                );
                kinds
            }
            Err(error) => {
                warn!(%error, "the Delve Gateways could not be read; none are served");
                Self::default()
            }
        }
    }

    /// Every item under the data's kinds' paths with a 0x3da that one of them takes, the prefab
    /// its placement names read for its selector.
    ///
    /// # Errors
    ///
    /// An archive entry that cannot be read.
    pub(crate) fn read(
        install: &Install,
        data: &GatewayData,
    ) -> Result<Self, libretrv_content::Error> {
        let mut kinds = Vec::new();
        let prefixes = data.kinds.iter().filter(|kind| kind.enabled);
        let prefixes: Vec<&String> = prefixes.flat_map(|kind| &kind.paths).collect();
        for prefix in prefixes {
            for entry in install.entries(&format!("prefabs/{prefix}*.binfab"))? {
                let path = entry.path();
                let Some(item) =
                    (path.strip_prefix("prefabs/")).and_then(|path| path.strip_suffix(".binfab"))
                else {
                    continue;
                };
                let prefab = install.read_entry(entry)?;
                let Some(gate) = defaults(item, &prefab).and_then(|delve| delve.gateway) else {
                    continue;
                };
                let forced: Vec<ForcedEntry> = (gate.forced.iter())
                    .map(|entry| ForcedEntry {
                        name: entry.key.clone(),
                        location: entry.f1,
                        frequency: entry.f2,
                    })
                    .collect();
                let Some(row) = data.kind_of(item, &forced) else {
                    continue;
                };
                let places = libretrv_content::tables::placement(&prefab).and_then(|(_, at)| at);
                let Some(places) = places else {
                    continue;
                };
                let Ok(placed) = install.read(&format!("prefabs/{places}.binfab")) else {
                    continue;
                };
                let matchmaker = defaults(&places, &placed).and_then(|delve| delve.matchmaker);
                kinds.push(GatewayKind {
                    kind: row.name.clone(),
                    item: item.to_owned(),
                    min_depth: gate.min_depth,
                    forced,
                    tier: gate.mode,
                    cap: u32::try_from(gate.cap).unwrap_or(0),
                    selector: matchmaker.is_some_and(|matchmaker| matchmaker.f13),
                });
            }
        }
        let mut kinds = Self::from_kinds(kinds);
        let sign = &super::public::data().sign;
        if let Ok(placed) = install.read(&format!("prefabs/{sign}.binfab")) {
            let matchmaker = defaults(sign, &placed).and_then(|delve| delve.matchmaker);
            kinds.sign_cap = matchmaker.and_then(|matchmaker| u32::try_from(matchmaker.cap).ok());
        }
        Ok(kinds)
    }
}

/// The delve components the prefab `data` at `path` sets ([`DelveDefaults`]), none for one that is
/// no entity or sets none.
fn defaults(path: &str, data: &[u8]) -> Option<DelveDefaults> {
    Prefab::read(path, data)?.delve.map(|delve| *delve)
}

/// A gateway's rush handed to the desk: the delve's order, and when its members go in.
#[derive(Debug)]
pub(crate) struct Rush {
    pub(crate) order: DelveOrder,
    pub(crate) transfer_at: tokio::time::Instant,
}

/// A gateway's rush (module docs): every member told it generates, the delve made, the members
/// still in a world taken in at `rush.transfer_at`. The world, or the refusal's code.
pub(crate) async fn rush(shared: &Arc<Shared>, rush: Rush) -> Result<WorldId, i32> {
    for &member in &rush.order.members {
        if let Some(session) = shared.registry.in_world(member) {
            session.post_line(crate::protocol::system_line(session.id, GENERATING));
        }
    }
    super::launch_order(shared, rush.order, Some(rush.transfer_at)).await
}
