//! Where the quests' givers and targets stand (data/reach.yaml; the quest framework's C4): a
//! quest trvd serves holds a step a player can reach, each of its givers (an NPC whose adventure
//! source pool holds it, `crate::world::host::adventures`) standing somewhere and each of its
//! `interacted` parts with a target that stands. What stands only in a world a config switch
//! serves is a [`SwitchRow`]: with the switch off, startup names the quests that then wait
//! ([`warn_switches`]). What stands nowhere trvd serves is a [`LeftOut`], with why. The census
//! test holds every served quest of the install to the hub, the adventure worlds and the delves.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use libretrv_content::tables::{Activities, Activity, Objective};
use serde::Deserialize;
use tracing::warn;

use crate::config::Config;
pub(crate) use libretrv_world::golden_thread::Switch;

const REACH_YAML: &str = include_str!("../../../data/reach.yaml");

/// data/reach.yaml.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReachData {
    /// The prefabs that stand only in a world a config switch serves.
    pub(crate) switches: Vec<SwitchRow>,
    /// The givers and targets that stand in no world trvd serves.
    #[allow(dead_code, reason = "the census test's and the file's readers'")]
    pub(crate) left_out: Vec<LeftOut>,
}

/// Whether `config` serves `switch`'s world.
pub(crate) fn on(switch: Switch, config: &Config) -> bool {
    match switch {
        Switch::GeodeHub => config.world.geode_hub.is_some(),
        Switch::Dungeons => config.world.dungeons.is_some(),
        Switch::Everdark => config.world.everdark,
        Switch::Drowned => config.world.drowned,
        Switch::Skylands => config.world.skylands,
    }
}

/// A row of `switches`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SwitchRow {
    /// The prefab, `prefabs/` and `.binfab` left out.
    pub(crate) prefab: String,
    /// The switch whose world stands it.
    pub(crate) needs: Switch,
    /// Its source mark.
    #[allow(dead_code, reason = "the file's provenance line")]
    pub(crate) src: String,
}

/// A row of `left_out`.
#[allow(dead_code, reason = "the census test's and the file's readers'")]
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LeftOut {
    /// The prefab, `prefabs/` and `.binfab` left out.
    pub(crate) prefab: String,
    /// Why no world trvd serves stands it.
    pub(crate) why: String,
    /// Its source mark.
    pub(crate) src: String,
}

/// The built-in data/reach.yaml.
pub(crate) fn data() -> &'static ReachData {
    static DATA: LazyLock<ReachData> =
        LazyLock::new(|| serde_norway::from_str(REACH_YAML).expect("data/reach.yaml"));
    &DATA
}

/// The install's activity files whose adventures no yearly event gives (FACT, the files'
/// names: their adventures' givers stand all year): beside them a thread's steps and the
/// expertise files' are none of an event's.
const NON_EVENT_FILES: [&str; 15] = [
    "adventurecrystal_auto",
    "adventures",
    "bomberroyale_daily_adventures",
    "depths_threads",
    "fishing_adventures",
    "geode_npc_adventures",
    "geodian_phase2_thread",
    "geodian_thread",
    "good_karma_non_repeatable",
    "good_karma_repeatable",
    "hidden_badge_thread",
    "luxion_lands",
    "npc_adventures",
    "pvp_daily_adventures",
    "tinyquests",
];

/// Whether `activity` of `book` is none of a yearly event's ([`NON_EVENT_FILES`]).
pub(crate) fn non_event(book: &Activities, activity: &Activity) -> bool {
    let file = activity.file.as_str();
    book.thread_of(&activity.id).is_some()
        || NON_EVENT_FILES.contains(&file)
        || (file.starts_with("expertise_") && file != "expertise_test")
}

/// Each adventure of `book` with its givers: the prefabs whose adventure source pools hold it.
pub(crate) fn givers(book: &Activities) -> BTreeMap<&str, Vec<&str>> {
    let mut givers: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (prefab, source) in &book.sources {
        for (id, _) in &source.pool {
            givers.entry(id.as_str()).or_default().push(prefab.as_str());
        }
    }
    givers
}

/// The `interacted` parts of `activity` that name their targets.
pub(crate) fn interacted(activity: &Activity) -> impl Iterator<Item = &Objective> {
    let objective = &activity.objective;
    let parts = std::iter::once(objective).chain(objective.any.iter().map(|(_, part)| part));
    parts.filter(|part| part.kind_folded() == "interacted" && !part.targets.is_empty())
}

impl ReachData {
    /// The adventures of `book` that wait while `switch` is off, in id order: those of no yearly
    /// event ([`non_event`]) all of whose givers, or all the targets of one of whose
    /// `interacted` parts, stand only in its world, but the thread steps that then complete at
    /// once (data/golden_thread.yaml `auto_complete`).
    pub(crate) fn needing(&self, book: &Activities, switch: Switch) -> Vec<String> {
        let only = |prefab: &str| {
            (self.switches.iter())
                .any(|row| row.needs == switch && row.prefab.eq_ignore_ascii_case(prefab))
        };
        let threads = libretrv_world::golden_thread::ThreadData::builtin();
        let givers = givers(book);
        let mut quests: Vec<String> = (book.by_id.values())
            .filter(|activity| non_event(book, activity))
            .filter(|activity| !threads.completes_at_once(&activity.id, |of| of != switch))
            .filter(|activity| {
                let given = givers.get(activity.id.as_str());
                let given = given.is_some_and(|of| of.iter().all(|giver| only(giver)));
                given || interacted(activity).any(|part| part.targets.iter().all(|t| only(t)))
            })
            .map(|activity| activity.id.clone())
            .collect();
        quests.sort_unstable();
        quests
    }
}

/// At startup: for each switch `config` leaves off, warns of the adventures that then wait
/// (module docs).
pub(crate) fn warn_switches(config: &Config, book: &Activities) {
    for switch in Switch::ALL
        .into_iter()
        .filter(|switch| !on(*switch, config))
    {
        let quests = data().needing(book, switch);
        if !quests.is_empty() {
            warn!(
                switch = switch.key(),
                count = quests.len(),
                quests = %quests.join(", "),
                "a switch is off: these quests' givers or targets stand only in its world, so they wait"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use libretrv_content::dungeon::{KitLimits, load_lone, load_piece_cells, load_rooted};
    use libretrv_content::tables::{AdventureSource, activity_category};
    use libretrv_world::ShellTemplate;
    use libretrv_world::adventure::AdventureGround;
    use libretrv_world::adventure::harvest::{Form, HarvestTable};
    use libretrv_world::adventure::shrines::ShrinePads;
    use libretrv_world::adventures::AdventuresData;
    use libretrv_world::data::{Data, KitData};
    use libretrv_world::delves::DelveData;
    use libretrv_world::golden_thread::{ThreadData, Waits};
    use libretrv_world::worlds::{TierWorld, ZoneLevel};

    use super::*;
    use crate::world::content::{CapturedEntryContent, HubEntry, PlayerBuilder, spawn_prefab};

    /// A prefab as the tables and the objectives name it.
    fn folded(prefab: &str) -> String {
        let prefab = prefab
            .trim_start_matches("prefabs/")
            .trim_end_matches(".binfab");
        prefab.to_ascii_lowercase()
    }

    #[test]
    fn the_built_in_data_reads_with_a_source_on_every_row() {
        let data = data();
        let rows = (data.switches.iter())
            .map(|row| (&row.prefab, &row.src))
            .chain(data.left_out.iter().map(|row| (&row.prefab, &row.src)));
        for (prefab, src) in rows {
            assert!(!src.is_empty() && *prefab == folded(prefab), "{prefab}");
        }
        assert!(data.left_out.iter().all(|row| !row.why.is_empty()));
    }

    /// Startup's names: the Geodian Guild's adventures wait without the geode hub, the hub's
    /// pebble adventure among them, an adventure of a giver beside it does not.
    #[test]
    fn a_switch_off_names_the_adventures_only_its_world_gives() {
        let mut book = Activities::default();
        for id in ["gabbro", "both"] {
            let activity = Activity {
                id: id.into(),
                file: "geode_npc_adventures".into(),
                ..Activity::default()
            };
            book.by_id.insert(id.into(), activity);
        }
        let pool = |ids: &[&str]| AdventureSource {
            pool: ids.iter().map(|id| ((*id).to_owned(), 1.0)).collect(),
            ..AdventureSource::default()
        };
        book.sources
            .insert("npc/pebble_gabbro_aide".into(), pool(&["gabbro", "both"]));
        book.sources
            .insert("npc/delve/adventure_hub".into(), pool(&["both"]));
        assert_eq!(data().needing(&book, Switch::GeodeHub), ["gabbro"]);
    }

    /// Where trvd stands prefabs for every player: the hub (its entry's spawns and the golden
    /// thread's hub NPCs), the adventure worlds of every zone level (their pads and outposts), the
    /// Good Karma NPCs and the delves' NPCs; and, apart, the tutorial world's pads and the
    /// Shadow Tower's lobby, which `world.dungeons` serves (its kit's entity records, which the
    /// lobby places: `libretrv_world::tower::Tower::lobby_objects`).
    struct Standing {
        always: BTreeSet<String>,
        tutorial: BTreeSet<String>,
        lobby: BTreeSet<String>,
    }

    fn standing(archive: &Path, entry: &HubEntry) -> Standing {
        let mut always = BTreeSet::new();
        let (hub, _) = entry.with_npcs(
            &ThreadData::builtin().hub_npcs,
            crate::world::content::as_placed,
        );
        always.extend(
            hub.spawn_burst()
                .filter_map(spawn_prefab)
                .map(|p| folded(&p)),
        );
        let data = &KitData::builtin().spawn_shrines;
        let (pads, failed) = ShrinePads::load(archive, data, &KitLimits::DEFAULT);
        assert!(failed.is_empty(), "{failed:?}");
        let pads_of = |world: TierWorld| -> Vec<String> {
            let ground = AdventureGround::new(world, ShellTemplate::blank()).unwrap();
            let ground = ground.with_shrines(&pads);
            ground
                .shrine_objects()
                .iter()
                .map(|o| folded(&o.path))
                .collect()
        };
        let seeds = [1, 7, 1_795_000_000];
        for seed in seeds {
            for level in ZoneLevel::all() {
                always.extend(pads_of(TierWorld::new(level, seed)));
            }
        }
        for (_, outpost) in Data::builtin().outposts() {
            let path = archive.join(format!("{}.blueprint", outpost.kit));
            let kit = load_lone(&path, &KitLimits::DEFAULT).expect("an outpost reads");
            for piece in &kit.pieces {
                let cells = load_piece_cells(&piece.shape, &KitLimits::DEFAULT).unwrap();
                always.extend(cells.objects.iter().map(|object| folded(&object.prefab)));
            }
        }
        always.extend(
            Data::builtin()
                .good_karma()
                .iter()
                .map(|row| folded(&row.prefab)),
        );
        let props = DelveData::builtin().lair.props.values();
        always.extend(props.filter_map(|prop| prop.npc.as_deref()).map(folded));
        // The wild plants the worlds' harvest layers lay, by the interactive a player begins on.
        let plants = HarvestTable::builtin()
            .layers()
            .flat_map(|layer| layer.plants());
        always.extend(plants.map(|plant| match &plant.form {
            Form::Wild { interactive, .. } => folded(interactive),
            _ => folded(&plant.path),
        }));
        let tutorial = seeds
            .into_iter()
            .flat_map(|seed| pads_of(TierWorld::tutorial(seed)));
        // The lobby's kit, in the archive's `dungeon` folder, laid out as `world.dungeons` is.
        let lobby = &libretrv_world::tower::TowerData::builtin().lobby;
        let folder = archive.join("dungeon").join(&lobby.kit);
        let kit = load_rooted(&folder, &lobby.root, &KitLimits::DEFAULT).expect("the lobby reads");
        let mut objects = BTreeSet::new();
        for piece in &kit.pieces {
            let cells = load_piece_cells(&piece.shape, &KitLimits::DEFAULT).unwrap();
            objects.extend(cells.objects.iter().map(|object| folded(&object.prefab)));
        }
        Standing {
            always,
            tutorial: tutorial.collect(),
            lobby: objects,
        }
    }

    /// Whether `activity` holds a part trvd states it cannot move (data/adventures.yaml
    /// `blocked`): its type, its counter or its world.
    fn blocked(activity: &Activity) -> bool {
        use libretrv_content::tables::PLAYER_METRICS;
        let blocked = &AdventuresData::builtin().blocked;
        let objective = &activity.objective;
        let parts = std::iter::once(objective).chain(objective.any.iter().map(|(_, part)| part));
        let named = |keys: &BTreeMap<String, String>, key: &str| {
            keys.keys().any(|of| of.eq_ignore_ascii_case(key))
        };
        parts.into_iter().any(|part| {
            let metric = part.metric.and_then(|at| usize::try_from(at).ok());
            let metric = metric.and_then(|at| PLAYER_METRICS.get(at).copied());
            let world = part.world.as_deref().unwrap_or_default();
            let place = part
                .place
                .as_deref()
                .map(|place| format!("{world} {place}"));
            named(&blocked.types, &part.kind_folded())
                || metric.is_some_and(|name| blocked.metrics.contains_key(name))
                || (!world.is_empty() && named(&blocked.worlds, world))
                || place.is_some_and(|place| named(&blocked.worlds, &place))
        })
    }

    /// The served quests whose givers or targets stand nowhere `standing` says and no row of
    /// data/reach.yaml names, each said: with `tutorial`, the golden thread's steps before its
    /// start too, whose targets must stand in the tutorial world itself.
    fn unreached(book: &Activities, standing: &Standing, tutorial: bool) -> Vec<String> {
        let (threads, adventures, reach) =
            (ThreadData::builtin(), AdventuresData::builtin(), data());
        let stated = |prefab: &str| {
            let switch = reach.switches.iter().map(|row| &row.prefab);
            let left_out = reach.left_out.iter().map(|row| &row.prefab);
            switch
                .chain(left_out)
                .any(|row| row.eq_ignore_ascii_case(prefab))
        };
        // The bag's: an item or ability the player holds and uses (ours).
        let own = |prefab: &str| prefab.starts_with("item/") || prefab.starts_with("abilities/");
        // The steps that complete at once whatever the config serves.
        let auto: BTreeSet<&str> = (threads.auto_complete.iter())
            .filter(|row| !matches!(row.waits, Waits::Switch(_)))
            .map(|row| row.step.as_str())
            .collect();
        // The steps the threads run, the tutorial's apart.
        let mut steps: Vec<(&str, bool)> = Vec::new();
        for thread in &threads.threads {
            let listed = book.threads.get(thread).map_or(&[][..], Vec::as_slice);
            let start = listed.iter().position(|step| *step == threads.start);
            for (at, step) in listed.iter().enumerate() {
                let before = thread == &threads.tracked && start.is_some_and(|start| at < start);
                if !before || tutorial {
                    steps.push((step.as_str(), before));
                }
            }
        }
        let made = threads.made_threads.values().filter(|made| made.on);
        steps.extend(made.flat_map(|made| made.steps.iter().map(|step| (step.as_str(), false))));
        // The adventures the givers offer, the yearly events' and the event dailies aside.
        let givers = givers(book);
        let events: BTreeSet<String> = (adventures.events.values())
            .flat_map(|row| &row.givers)
            .map(|giver| folded(&giver.prefab))
            .collect();
        let offered = givers.iter().filter(|(id, of)| {
            let year_round = book
                .get(id)
                .is_some_and(|a| a.category != activity_category::AUTO && non_event(book, a));
            year_round && !of.iter().all(|giver| events.contains(&folded(giver)))
        });
        let given: Vec<&str> = offered.map(|(id, _)| *id).collect();
        let mut gaps = BTreeSet::new();
        let quests = steps.into_iter().chain(given.iter().map(|id| (*id, false)));
        for (id, in_tutorial) in quests {
            let Some(activity) = book.get(id).filter(|a| !auto.contains(id) && !blocked(a)) else {
                continue;
            };
            let place = if in_tutorial {
                &standing.tutorial
            } else {
                &standing.always
            };
            let stands = |prefab: &str| {
                let prefab = folded(prefab);
                // A club hero stands at its club's Rally (`libretrv_world::club_heroes`).
                let hero = book.heroes.contains_key(&prefab);
                own(&prefab) || hero || place.contains(&prefab) || {
                    // A giver of another's pool (data/adventures.yaml `giver_as`) stands for it.
                    (adventures.giver_as.iter()).any(|(npc, row)| {
                        folded(&row.giver) == prefab && place.contains(&folded(npc))
                    })
                }
            };
            let of = givers.get(id).filter(|_| !in_tutorial);
            for giver in of.into_iter().flatten() {
                if !stands(giver) && !stated(giver) && !events.contains(&folded(giver)) {
                    gaps.insert(format!("{id}: its giver {giver} stands nowhere"));
                }
            }
            // A quest none of whose givers stands is never held: its targets wait with it.
            if of.is_some_and(|of| !of.iter().any(|giver| stands(giver))) {
                continue;
            }
            for part in interacted(activity) {
                let targets = &part.targets;
                if !targets.iter().any(|t| stands(t)) && !targets.iter().any(|t| stated(t)) {
                    let place = if in_tutorial {
                        "the tutorial world"
                    } else {
                        "any world"
                    };
                    gaps.insert(format!("{id}: no target stands in {place}: {targets:?}"));
                }
            }
        }
        gaps.into_iter().collect()
    }

    /// The census (C4): over the install `TRV_INSTALL`, the hub entry `TRV_PRIVATE_ENTRY` and the
    /// archive `TRV_DUNGEON_ARCHIVE`, every quest trvd serves has each giver and a target of each
    /// `interacted` part standing, or a row of data/reach.yaml says why not; with the tutorial on,
    /// its steps find their targets in the tutorial world itself. The `world.dungeons` rows stand
    /// in the Shadow Tower's lobby.
    #[test]
    fn private_every_served_quest_has_its_givers_and_targets_standing() {
        let (Some(root), Some(entry), Some(archive)) = (
            std::env::var_os("TRV_INSTALL"),
            std::env::var_os("TRV_PRIVATE_ENTRY"),
            std::env::var_os("TRV_DUNGEON_ARCHIVE"),
        ) else {
            eprintln!("TRV_INSTALL, TRV_PRIVATE_ENTRY or TRV_DUNGEON_ARCHIVE is not set: skipped");
            return;
        };
        let root = PathBuf::from(root);
        if !root.join("manifest.txt").is_file() {
            eprintln!("no TRV install at {}: skipped", root.display());
            return;
        }
        let file = CapturedEntryContent::load(Path::new(&entry)).expect("the entry loads");
        let install = libretrv_content::Install::open(&root).expect("the install opens");
        let stats = crate::world::content::BaseStats::of(Data::builtin());
        let players = Arc::new(PlayerBuilder::load(&install, stats).expect("the players load"));
        let entry = HubEntry::new(&file, players, Some(0)).expect("the entry builds");
        let content = crate::world::tables::from_install(&root).expect("the content loads");
        let standing = standing(Path::new(&archive), &entry);
        // A `world.dungeons` row stands in the lobby that switch serves.
        let rows = data()
            .switches
            .iter()
            .filter(|row| row.needs == Switch::Dungeons);
        for row in rows {
            assert!(
                standing.lobby.contains(&row.prefab),
                "{} is not in the lobby",
                row.prefab
            );
        }
        for tutorial in [false, true] {
            let gaps = unreached(&content.activities, &standing, tutorial);
            assert!(
                gaps.is_empty(),
                "tutorial {tutorial}: {} unreached\n{}",
                gaps.len(),
                gaps.join("\n")
            );
        }
    }
}
