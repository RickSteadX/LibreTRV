//! The world quests' credit at their end (`WorldHost::world_quests_done`) and the install's quest
//! names against data/world_quests.yaml.

use super::adventures::{content, pebble_host};
use super::*;
use libretrv_content::tables::{Activities, Activity, Objective, player_metric};
use libretrv_world::dungeon_runs::ChestRole;

/// A world quest's end credits its player as the official server does, in the end's routing
/// (OBSERVED: the QuestRewardsGranted frame): an unnamed quest moves no objective that names its
/// quests; the named one completes Clear a Cursed Skull Pile at once, with `OnCompletedObjective`;
/// both count QuestsCompleted and DungeonsRank1Completed by their lair chest; and the chest's break
/// after them counts neither again.
#[test]
fn a_quests_end_credits_its_name_and_counters_and_its_chest_does_not_again() {
    const SKULLS: &str = "adventure_cursed_vale_skulls_01";
    const BEES: &str = "quest_assault_bees";
    let mut content = content();
    let mut book = Activities::clone(&content.activities);
    let skulls = Activity {
        id: SKULLS.into(),
        category: 5,
        objective: Objective {
            kind: "quest".into(),
            count: 1,
            targets: vec!["quest_assault_wraiths".into(), BEES.into()],
            ..Objective::default()
        },
        ..Activity::default()
    };
    book.by_id.insert(skulls.id.clone(), skulls);
    book.active_limits.clear();
    content.activities = Arc::new(book);
    let (mut f, mut to_alice) = pebble_host(900_010, content);
    let session = SessionId(1);
    f.host
        .accept_adventure(&mut f.store, session, SKULLS, (0, true))
        .unwrap();
    drain(&mut to_alice);
    let counts = |f: &Fixture| {
        let tally = f.host.members[&session].tally.as_ref().unwrap();
        let at = |name| player_metric(name).unwrap() as usize;
        ["QuestsCompleted", "DungeonsRank1Completed"].map(|name| tally.values()[at(name)])
    };
    let completed = |f: &Fixture| {
        let record = f.host.members[&session].quests.as_ref().unwrap().record();
        record.completed.contains_key(SKULLS)
    };
    let before = counts(&f);
    let ended = |name: Option<&str>| {
        let done = WorldEvent::QuestCompleted {
            player: libretrv_world::EntityId(41),
            name: name.map(str::to_owned),
            chest: Some(ChestRole::Lair),
        };
        Outgoing::new(session, done)
    };
    f.host.route_with_progress(&mut f.store, vec![ended(None)]);
    assert!(!completed(&f), "an unnamed quest");
    drain(&mut to_alice);
    f.host
        .route_with_progress(&mut f.store, vec![ended(Some(BEES))]);
    assert!(completed(&f), "the named one");
    let told: Vec<String> = drain_frames(&mut to_alice)
        .iter()
        .flat_map(|frame| names(frame))
        .collect();
    assert!(
        told.iter().any(|name| name == "OnCompletedObjective"),
        "{told:?}"
    );
    assert_eq!(counts(&f), before.map(|count| count + 2));
    let broken = WorldEvent::ChestBroken {
        role: ChestRole::Lair,
        at: [0.0; 3],
        biome: None,
    };
    f.host
        .route_with_progress(&mut f.store, vec![Outgoing::new(session, broken)]);
    assert_eq!(
        counts(&f),
        before.map(|count| count + 2),
        "the chest counts nothing"
    );
}

/// The quest names trvd's worlds produce, ASCII case folded: data/world_quests.yaml's assaults,
/// the delves' boss rows, the Shadow Tower's room assaults and Titans, the Everdark's Colosseum.
pub(super) fn produced_quests() -> BTreeSet<String> {
    use libretrv_world::delves::{DelveData, plan};
    use libretrv_world::tower::TowerData;
    use libretrv_world::world_quests::WorldQuests;
    let tower = TowerData::builtin();
    let delves = &DelveData::builtin().plan.bosses.rows;
    (WorldQuests::builtin().assault_names().map(str::to_owned))
        .chain(delves.iter().map(|(boss, ..)| plan::lair_entry(boss)))
        .chain(tower.floor_types.iter().map(|kind| kind.quest.clone()))
        .chain(tower.floors.iter().map(|floor| floor.set.clone()))
        .chain(
            (libretrv_world::worlds::adventure2::colosseum().into_iter())
                .map(|colosseum| colosseum.quest.clone()),
        )
        .map(|name| name.to_ascii_lowercase())
        .collect()
}

/// The quest names data/world_quests.yaml lists as blocked, ASCII case folded, each row saying
/// what it waits for.
pub(super) fn blocked_quests() -> BTreeSet<String> {
    let world = libretrv_world::world_quests::WorldQuests::builtin();
    (world.blocked.iter())
        .inspect(|blocked| assert!(!blocked.waits.is_empty()))
        .flat_map(|blocked| &blocked.names)
        .map(|name| name.to_ascii_lowercase())
        .collect()
}

/// With the install `TRV_INSTALL` names: every quest name an objective's `quest` filter names is
/// one trvd's worlds produce (data/world_quests.yaml's assaults, the delves' boss rows, the Shadow
/// Tower's room assaults and Titans, the Everdark's Colosseum) or one data/world_quests.yaml lists as blocked, with what it
/// waits for; no name is both, and every blocked name is the install's.
#[test]
fn every_quest_name_the_installs_objectives_filter_on_is_produced_or_blocked() {
    let Some(root) = std::env::var_os("TRV_INSTALL").map(std::path::PathBuf::from) else {
        eprintln!("TRV_INSTALL is not set: skipped");
        return;
    };
    if !root.join("manifest.txt").is_file() {
        eprintln!("no TRV install at {}: skipped", root.display());
        return;
    }
    let content = tables::from_install(&root).expect("the content loads");
    let quests = content.activities.by_id.values();
    let quests = quests.filter(|activity| activity.objective.kind.eq_ignore_ascii_case("quest"));
    let mut named: BTreeSet<String> = quests
        .flat_map(|activity| &activity.objective.targets)
        .map(|name| name.to_ascii_lowercase())
        .collect();
    let (produced, blocked) = (produced_quests(), blocked_quests());
    let both: Vec<&String> = produced.intersection(&blocked).collect();
    assert!(both.is_empty(), "produced and blocked: {both:?}");
    let stale: Vec<&String> = blocked.difference(&named).collect();
    assert!(
        stale.is_empty(),
        "blocked, but no objective names them: {stale:?}"
    );
    named.retain(|name| !produced.contains(name) && !blocked.contains(name));
    assert!(named.is_empty(), "neither produced nor blocked: {named:?}");
}
