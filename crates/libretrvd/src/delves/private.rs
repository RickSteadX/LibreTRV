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
//! [`GatewayKinds`] is the narrowest stand-in for D0b's libretrv-content readers of 0x3da (the
//! item's min depth, forced entries, tier, cap) and of the placed prefab's 0x3b4 s1 f13 (the depth
//! selector); landing switches [`GatewayKinds::read`] to them.
//!
//! [`Ask::Rush`]: super::Ask::Rush

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, LazyLock};

use libretrv_content::Install;
use libretrv_content::binfab::{self, Value};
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

/// The gateway items trvd serves, by item path ([`GatewayKinds::get`]).
#[derive(Debug, Clone, Default)]
pub(crate) struct GatewayKinds {
    by_item: HashMap<String, GatewayKind>,
}

impl GatewayKinds {
    /// The kinds `kinds` (made-up ones in tests).
    pub(crate) fn from_kinds(kinds: impl IntoIterator<Item = GatewayKind>) -> Self {
        let by_item = kinds.into_iter();
        let by_item = by_item.map(|kind| (kind.item.to_ascii_lowercase(), kind));
        Self {
            by_item: by_item.collect(),
        }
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
                let Some((min_depth, forced, tier, cap)) = depth_gate(&prefab) else {
                    continue;
                };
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
                kinds.push(GatewayKind {
                    kind: row.name.clone(),
                    item: item.to_owned(),
                    min_depth,
                    forced,
                    tier,
                    cap: u32::try_from(cap).unwrap_or(0),
                    selector: selector(&placed),
                });
            }
        }
        Ok(Self::from_kinds(kinds))
    }
}

/// The item prefab's 0x3da f0-f3, at its defaults where it leaves a field out (FACT the schema:
/// −1, [], 0, 77); `None` without one.
fn depth_gate(prefab: &[u8]) -> Option<(i64, Vec<ForcedEntry>, i64, i64)> {
    let entity = binfab::parse_entity(prefab).ok()?;
    let doc = binfab::parse_sections(entity.component(0x3da)?);
    let fields = doc.sections.first()?;
    let int = |n: u64, default: i64| fields.get(n).and_then(Value::as_zigzag).unwrap_or(default);
    let entries = fields.get(1).and_then(Value::as_items).unwrap_or_default();
    let forced = entries
        .iter()
        .filter_map(Value::as_object)
        .map(|entry| ForcedEntry {
            name: entry.str(0).unwrap_or_default().to_owned(),
            location: entry.get(1).and_then(Value::as_zigzag).unwrap_or_default(),
            frequency: entry.get(2).and_then(Value::as_zigzag).unwrap_or_default(),
        });
    Some((int(0, -1), forced.collect(), int(2, 0), int(3, 77)))
}

/// The placed prefab's 0x3b4 s1 f13, false where it leaves it out (FACT the schema's default).
fn selector(prefab: &[u8]) -> bool {
    let Some(entity) = binfab::parse_entity(prefab).ok() else {
        return false;
    };
    let Some(body) = entity.component(0x3b4) else {
        return false;
    };
    let doc = binfab::parse_sections(body);
    let flag = doc.sections.get(1).and_then(|section| section.get(13));
    flag.is_some_and(|value| value.as_varint().is_some_and(|bits| bits != 0))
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
