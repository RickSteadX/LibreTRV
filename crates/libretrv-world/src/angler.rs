//! The Depths of the Angler's catch procs: what a fisher's held fishing upgrades add to its catches
//! (the install's `abilities/progression/fishing`,
//! [`ProcPrefab`](libretrv_content::tables::ProcPrefab)).

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

pub use libretrv_content::tables::CAUGHT;
use libretrv_content::tables::{
    CatchProc, FishingBook, OPEN_CATCH, POOL_CATCH, ProcLink, item_rarity,
};

use crate::abilities::PROGRESSION_WORN;
use crate::combat::Dice;
use crate::{Registry, SessionId};

/// `KFishingEvent` 3: a pool's last catch.
pub const POOL_EMPTIED: i64 = 3;

/// How many links a chain is followed (the install's go four deep).
const DEPTH: usize = 8;

/// A fisher's Depths as its catches test them.
#[derive(Debug, Default, Clone)]
pub(crate) struct Angler {
    /// Its catch procs, each under its prefab key.
    procs: Vec<(String, CatchProc)>,
    /// The book's prefabs whose conditions hold on it.
    allowed: BTreeSet<String>,
}

/// What a proc gives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Extra {
    /// This many of an item.
    Item(String, u32),
    /// One more fish of the catch's liquid of this rarity.
    Fish(i64),
    /// What data/loot_tags.yaml gives this tag.
    Tag(String),
    /// The emptied pool stays.
    Refill,
}

/// A catch as the procs hear it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Heard<'a> {
    /// The `KFishingEvent`.
    pub(crate) event: i64,
    /// The fish's prefab key.
    pub(crate) fish: &'a str,
    /// Whether it came from a pool.
    pub(crate) pooled: bool,
    /// The liquid's name (data/fishing.yaml's), for a bonus fish's tag.
    pub(crate) liquid: &'a str,
}

impl Angler {
    /// What its procs hearing `heard` give, drawn from `dice`, their cooldowns in `cooling`.
    pub(crate) fn fire(
        &self,
        book: &FishingBook,
        heard: Heard<'_>,
        dice: &mut Dice,
        (cooling, now): (&mut BTreeMap<String, Instant>, Instant),
    ) -> Vec<Extra> {
        let place = if heard.pooled { POOL_CATCH } else { OPEN_CATCH };
        let mut out = Vec::new();
        for (key, proc) in &self.procs {
            let hears = proc.events.contains(&heard.event)
                && proc.kinds & place != 0
                && (proc.fish.is_empty() || proc.fish.iter().any(|fish| fish == heard.fish));
            if !hears || cooling.get(key).is_some_and(|until| now < *until) {
                continue;
            }
            if f64::from(dice.unit()) >= proc.chance {
                continue;
            }
            if proc.cooldown > 0.0 {
                let wait = Duration::from_secs_f64(proc.cooldown.min(86_400.0));
                cooling.insert(key.clone(), now + wait);
            }
            if heard.event == POOL_EMPTIED {
                out.push(Extra::Refill);
                continue;
            }
            self.run(book, &proc.effect, heard.liquid, dice, (&mut out, 0));
        }
        out
    }

    /// The effect `path` run: what it gives added to `out`.
    fn run(
        &self,
        book: &FishingBook,
        path: &str,
        liquid: &str,
        dice: &mut Dice,
        (out, depth): (&mut Vec<Extra>, usize),
    ) {
        let Some(prefab) = book.proc(path).filter(|_| depth < DEPTH) else {
            return;
        };
        if !self.allowed.contains(path) {
            return;
        }
        match &prefab.link {
            ProcLink::Each(each) => {
                for path in each {
                    self.run(book, path, liquid, dice, (out, depth + 1));
                }
            }
            ProcLink::Pick(entries) => {
                let total: f32 = entries.iter().map(|(_, weight)| weight.max(0.0)).sum();
                let mut at = dice.unit() * total;
                let picked = entries.iter().find(|(_, weight)| {
                    at -= weight.max(0.0);
                    at < 0.0
                });
                if let Some((path, _)) = picked.filter(|(path, _)| !path.is_empty()) {
                    self.run(book, path, liquid, dice, (out, depth + 1));
                }
            }
            ProcLink::Drop { item, count, tag } => {
                if !item.is_empty() && *count > 0 {
                    out.push(Extra::Item(item.clone(), *count));
                } else if let Some(rarity) = bonus_rarity(tag, liquid) {
                    out.push(Extra::Fish(rarity));
                } else if !tag.is_empty() {
                    out.push(Extra::Tag(tag.clone()));
                }
            }
            ProcLink::Proc(_) => {}
        }
    }
}

/// The rarity of a bonus fish tag of `liquid`: a Depths' `<liquid>_<common|uncommon>_bonus_loot`
/// or a daily's `<liquid>_<pools|nonpools>_daily_<rarity>_loot`.
fn bonus_rarity(tag: &str, liquid: &str) -> Option<i64> {
    let rest = tag.strip_prefix(liquid)?.strip_prefix('_')?;
    let daily = ["pools_daily_", "nonpools_daily_"]
        .iter()
        .find_map(|kind| rest.strip_prefix(kind)?.strip_suffix("_loot"));
    let rarity = match daily {
        Some(rarity) => rarity,
        None => rest.strip_suffix("_bonus_loot")?,
    };
    match rarity {
        "common" => Some(item_rarity::COMMON),
        "uncommon" => Some(item_rarity::UNCOMMON),
        "rare" => Some(item_rarity::RARE),
        _ => None,
    }
}

impl Registry {
    /// The tags `session`'s player's worn progression upgrades give, lower-cased
    /// ([`crate::progression::worn_tags`]); none for a player in no world.
    #[must_use]
    pub fn progression_tags(&self, session: SessionId) -> BTreeSet<String> {
        let Some(player) = self.player(session) else {
            return BTreeSet::new();
        };
        let worn = player.worn.iter().filter(|on| on.item == PROGRESSION_WORN);
        let paths = worn.map(|on| on.path.as_str());
        crate::progression::worn_tags(&self.content().progression, paths)
    }

    /// `session`'s player's Depths at `now`, with the daily bonus fish on a Gathering Day (module
    /// docs); `None` when it holds no catch proc.
    pub(crate) fn angler(&self, session: SessionId, now: Instant) -> Option<Angler> {
        let player = self.player(session)?;
        let content = self.content();
        let book = &content.fishing;
        let worn = player.worn.iter().filter(|on| on.item == PROGRESSION_WORN);
        let effects = worn
            .flat_map(|on| crate::progression::worn_effects(&content.progression, &on.path).iter());
        let weekday = crate::crafting::weekday(self.wall_ms(now));
        let fishing = content.data.fishing();
        let daily = fishing.daily_splitter(weekday, self.bonuses().every_day);
        let effects = effects.map(String::as_str).chain(daily);
        let mut procs = Vec::new();
        let mut seen = BTreeSet::new();
        let mut todo: Vec<(String, usize)> = effects.map(|path| (path.to_owned(), 0)).collect();
        while let Some((path, depth)) = todo.pop() {
            if depth >= DEPTH || !seen.insert(path.clone()) {
                continue;
            }
            match book.proc(&path).map(|prefab| &prefab.link) {
                Some(ProcLink::Proc(proc)) => procs.push((path, proc.clone())),
                Some(ProcLink::Each(each)) => {
                    todo.extend(each.iter().map(|path| (path.clone(), depth + 1)));
                }
                _ => {}
            }
        }
        if procs.is_empty() {
            return None;
        }
        let tags = self.progression_tags(session);
        let tagged = |tag: &str| tags.contains(&tag.to_ascii_lowercase());
        let lacks = |_: &libretrv_content::tables::RecipeItem| None;
        let completed = |_: &str| false;
        let tests: crate::crafting::RequirementTests<'_> = (&lacks, &completed, &tagged);
        let allowed = (book.procs.iter())
            .filter(|(_, prefab)| self.meets(session, &prefab.requires, tests, 0))
            .map(|(path, _)| path.clone())
            .collect();
        Some(Angler { procs, allowed })
    }
}

#[cfg(test)]
mod tests {
    use libretrv_content::tables::{ProcPrefab, Requirement};

    use super::*;

    fn tags_node(kind: &str, children: Vec<Requirement>, tags: &[&str]) -> Requirement {
        let mut node = Requirement {
            kind: kind.to_owned(),
            children,
            ..Requirement::default()
        };
        if !tags.is_empty() {
            let tags = tags.iter().map(|tag| (*tag).to_owned()).collect();
            node.fields
                .push((0, libretrv_content::tables::Param::Texts(tags)));
        }
        node
    }

    fn prefab(link: ProcLink, requires: Vec<Requirement>) -> ProcPrefab {
        ProcPrefab { link, requires }
    }

    /// The Aura's chain as the install holds it, cut to two gates: a sure proc, a pick of none or
    /// the splitter, the splitter's two gated picks and their drops.
    fn book() -> FishingBook {
        let mut book = FishingBook::default();
        let path = |name: &str| format!("abilities/progression/fishing/{name}");
        let drop = |count| ProcLink::Drop {
            item: "item/currency/progression/fishing_coin".to_owned(),
            count,
            tag: String::new(),
        };
        let proc = CatchProc {
            effect: path("coin_spawn_random"),
            chance: 1.0,
            events: vec![CAUGHT],
            kinds: 3,
            ..CatchProc::default()
        };
        let none = tags_node(
            "setnone",
            vec![tags_node("tags", vec![], &["coin_tag"])],
            &[],
        );
        let one = tags_node("tags", vec![], &["coin_tag"]);
        let rows = [
            (
                "coin_multi_spawner",
                prefab(ProcLink::Each(vec![path("coin_spawner")]), vec![]),
            ),
            ("coin_spawner", prefab(ProcLink::Proc(proc), vec![])),
            (
                "coin_spawn_random",
                prefab(
                    ProcLink::Pick(vec![
                        (String::new(), 0.0),
                        (path("coin_spawn_splitter"), 1.0),
                    ]),
                    vec![],
                ),
            ),
            (
                "coin_spawn_splitter",
                prefab(
                    ProcLink::Each(vec![
                        path("coin_spawn_random_01"),
                        path("coin_spawn_random_02"),
                    ]),
                    vec![],
                ),
            ),
            (
                "coin_spawn_random_01",
                prefab(
                    ProcLink::Pick(vec![(path("coin_spawn_01"), 1.0)]),
                    vec![none],
                ),
            ),
            (
                "coin_spawn_random_02",
                prefab(
                    ProcLink::Pick(vec![(path("coin_spawn_05"), 1.0)]),
                    vec![one],
                ),
            ),
            ("coin_spawn_01", prefab(drop(1), vec![])),
            ("coin_spawn_05", prefab(drop(5), vec![])),
        ];
        for (name, prefab) in rows {
            book.procs.insert(path(name), prefab);
        }
        book
    }

    /// A catch fires the chain down the gate its tags open, and a pool's last catch refills
    /// only through a proc that hears it, once a cooldown.
    #[test]
    fn catch_procs_follow_tag_gates() {
        let book = book();
        let allowed = |tagged: bool| -> BTreeSet<String> {
            let shut = if tagged { "random_01" } else { "random_02" };
            let keys = book.procs.keys().filter(|key| !key.ends_with(shut));
            keys.cloned().collect()
        };
        let proc = |name: &str| match &book.proc(&format!("abilities/progression/fishing/{name}")) {
            Some(prefab) => match &prefab.link {
                ProcLink::Proc(proc) => proc.clone(),
                _ => unreachable!(),
            },
            None => unreachable!(),
        };
        let procs = vec![(
            "abilities/progression/fishing/coin_spawner".to_owned(),
            proc("coin_spawner"),
        )];
        let heard = Heard {
            event: CAUGHT,
            fish: "item/fish/water/common_01",
            pooled: false,
            liquid: "water",
        };
        let (mut dice, now) = (Dice::default(), Instant::now());
        let coins = |count| {
            vec![Extra::Item(
                "item/currency/progression/fishing_coin".into(),
                count,
            )]
        };
        for (tagged, count) in [(false, 1), (true, 5)] {
            let angler = Angler {
                procs: procs.clone(),
                allowed: allowed(tagged),
            };
            let mut cooling = BTreeMap::new();
            let got = angler.fire(&book, heard, &mut dice, (&mut cooling, now));
            assert_eq!(got, coins(count), "tagged {tagged}");
            let emptied = Heard {
                event: POOL_EMPTIED,
                pooled: true,
                ..heard
            };
            assert!(
                angler
                    .fire(&book, emptied, &mut dice, (&mut cooling, now))
                    .is_empty()
            );
        }
        let reset = CatchProc {
            effect: "abilities/progression/fishing/fish_reset_pool_reset_effect".into(),
            chance: 1.0,
            events: vec![POOL_EMPTIED],
            kinds: POOL_CATCH,
            cooldown: 300.0,
            fish: Vec::new(),
        };
        let angler = Angler {
            procs: vec![("reset".into(), reset)],
            allowed: BTreeSet::new(),
        };
        let emptied = Heard {
            event: POOL_EMPTIED,
            pooled: true,
            ..heard
        };
        let mut cooling = BTreeMap::new();
        let fire = |cooling: &mut BTreeMap<String, Instant>, at, dice: &mut Dice| {
            angler.fire(&book, emptied, dice, (cooling, at))
        };
        assert_eq!(fire(&mut cooling, now, &mut dice), [Extra::Refill]);
        assert!(fire(&mut cooling, now + Duration::from_secs(299), &mut dice).is_empty());
        assert_eq!(
            fire(&mut cooling, now + Duration::from_secs(300), &mut dice),
            [Extra::Refill]
        );
        assert_eq!(
            bonus_rarity("chocolate_uncommon_bonus_loot", "chocolate"),
            Some(1)
        );
        assert_eq!(bonus_rarity("chocolate_uncommon_bonus_loot", "water"), None);
        // The daily bonus fish's drops (`abilities/daily/*_loot`).
        assert_eq!(
            bonus_rarity("water_nonpools_daily_rare_loot", "water"),
            Some(2)
        );
        assert_eq!(
            bonus_rarity("lava_pools_daily_common_loot", "lava"),
            Some(0)
        );
    }
}
