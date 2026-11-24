//! A progression system's rules (subclass and star chart design section 2.3) on a made-up chart:
//! a root held from creation, a major star its keys unlock, and two minor stars in a chain that
//! open with it and are upgraded by spheres, each after its tree parent.

use std::collections::BTreeMap;

use trove_content::tables::{
    Grant, Material, Node, Param, ProgressionSystem, Requirement, Root, Upgrade,
};
use trove_world::progression::{Change, Holder, Refusal, Status};

const KEY: &str = "item/key";
const SPHERE: &str = "item/sphere";

fn cost(prefab: &str, count: i64) -> Vec<Material> {
    vec![Material {
        prefab: prefab.to_owned(),
        count,
    }]
}

/// A `progression` requirement of the chart: `node` open, `tree` held.
fn needs(node: &str, tree: &str) -> Option<Requirement> {
    let text = |text: &str| Param::Text(text.to_owned());
    Some(Requirement {
        kind: "progression".to_owned(),
        fields: vec![(0, text("chart")), (1, text(node)), (2, text(tree))],
        children: Vec::new(),
    })
}

/// The chart: `r`; `r.a` (3 keys, after `r`); `r.b` (12 keys, after `r.a`); `r.a.0` and
/// `r.a.0.a`, free and open with `r.a`, a sphere each.
fn chart() -> ProgressionSystem {
    let node = |cost, requirement, auto_unlock| Node {
        cost,
        requirement,
        auto_unlock,
        ..Node::default()
    };
    let major = Node {
        unlock_claims: vec!["fragment".to_owned()],
        ..node(cost(KEY, 3), needs("", "r"), true)
    };
    let leaf = Node {
        upgrade_claims: vec!["pet".to_owned()],
        ..node(Vec::new(), needs("r.a", ""), true)
    };
    let nodes = [
        ("r", node(Vec::new(), None, true)),
        ("r.a", major),
        ("r.b", node(cost(KEY, 12), needs("r.a", ""), false)),
        ("r.a.0", node(Vec::new(), needs("r.a", ""), true)),
        ("r.a.0.a", leaf),
    ];
    let upgrade = |parent: Option<&str>, children: &[&str], effect: &str| Upgrade {
        cost: if parent.is_some() {
            cost(SPHERE, 1)
        } else {
            Vec::new()
        },
        parent: parent.map(str::to_owned),
        root: "r".to_owned(),
        children: children.iter().map(|&child| child.to_owned()).collect(),
        grant: Grant::Effects(vec![effect.to_owned()]),
    };
    let upgrades = [
        ("r", upgrade(None, &["r.a", "r.b"], "root")),
        ("r.a", upgrade(Some("r"), &["r.a.0"], "major")),
        ("r.b", upgrade(Some("r"), &[], "other")),
        ("r.a.0", upgrade(Some("r.a"), &["r.a.0.a"], "minor")),
        ("r.a.0.a", upgrade(Some("r.a.0"), &[], "light")),
    ];
    ProgressionSystem {
        name: "chart".to_owned(),
        roots: vec![Root {
            node: "r".to_owned(),
            at_creation: true,
        }],
        unlock_cap: -1,
        upgrade_cap: -1,
        reset_mode: 0,
        reset_cost: cost(KEY, 1),
        nodes: nodes
            .into_iter()
            .map(|(id, node)| (id.to_owned(), node))
            .collect(),
        upgrades: upgrades
            .into_iter()
            .map(|(id, u)| (id.to_owned(), u))
            .collect(),
    }
}

/// A player's bag.
struct Bag(BTreeMap<&'static str, i64>);

impl Holder for Bag {
    fn count(&self, prefab: &str) -> i64 {
        self.0.get(prefab).copied().unwrap_or_default()
    }

    fn meets(&self, _: &Requirement) -> bool {
        false
    }
}

fn bag(keys: i64, spheres: i64) -> Bag {
    Bag(BTreeMap::from([(KEY, keys), (SPHERE, spheres)]))
}

fn ids(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|&id| id.to_owned()).collect()
}

#[test]
fn a_chart_unlocks_by_keys_upgrades_by_spheres_and_refunds_with_its_paths_and_roots_kept() {
    let chart = chart();
    let rich = bag(20, 10);
    let status = Status::new(&chart);
    assert_eq!(status.upgrades, ids(&["r"]));
    assert_eq!(status.open(&chart, &rich), ["r"].into());

    // Refusals before the major star: its cost, a path after it, a sphere before it opens.
    assert_eq!(status.unlock(&chart, "r.a", &bag(2, 0)), Err(Refusal::Cost));
    assert_eq!(
        status.unlock(&chart, "r.b", &rich),
        Err(Refusal::Requirement)
    );
    assert_eq!(status.upgrade(&chart, "r.a", &rich), Err(Refusal::Closed));

    // Its keys unlock it, pay its claim once, and open its minor stars.
    let unlocked = status.unlock(&chart, "r.a", &rich).unwrap();
    assert_eq!(
        (unlocked.take, unlocked.pay),
        (cost(KEY, 3), ids(&["fragment"]))
    );
    let status = unlocked.status;
    assert_eq!(
        status.open(&chart, &rich),
        ["r", "r.a", "r.a.0", "r.a.0.a"].into()
    );
    assert_eq!(status.unlock(&chart, "r.a.0", &rich), Err(Refusal::Open));

    // Spheres light the stars down the tree, a minor star only after its parent.
    assert_eq!(
        status.upgrade(&chart, "r.a.0.a", &rich),
        Err(Refusal::Parent)
    );
    let step = |status: &Status, id| status.upgrade(&chart, id, &rich).unwrap();
    let major = step(&status, "r.a");
    assert_eq!((major.take, major.wear), (cost(SPHERE, 1), ids(&["r.a"])));
    let minor = step(&major.status, "r.a.0");
    let light = step(&minor.status, "r.a.0.a");
    assert_eq!(light.pay, ids(&["pet"]));
    let status = light.status;
    assert_eq!(status.upgrade(&chart, "r.a.0.a", &rich), Err(Refusal::Held));

    // Downgrading the first minor star ends the second too and gives both spheres back.
    let down = status.downgrade(&chart, "r.a.0").unwrap();
    assert_eq!(
        (down.end, down.give),
        (ids(&["r.a.0.a", "r.a.0"]), cost(SPHERE, 2))
    );
    assert_eq!(down.status.upgrades, ids(&["r", "r.a"]));
    let again = step(&step(&down.status, "r.a.0").status, "r.a.0.a");
    assert!(again.pay.is_empty(), "a claim is paid once");

    // A refund takes its key and gives every sphere back; the path and the root stay.
    let status = again.status;
    assert_eq!(status.refund(&chart, &bag(0, 0)), Err(Refusal::Cost));
    let Change {
        status: refunded,
        take,
        give,
        wear,
        end,
        pay,
    } = status.refund(&chart, &rich).unwrap();
    assert_eq!((take, give), (cost(KEY, 1), cost(SPHERE, 3)));
    assert_eq!(end, ids(&["r.a.0.a", "r.a.0", "r.a"]));
    assert!(wear.is_empty() && pay.is_empty(), "the root stays on");
    assert_eq!(refunded.upgrades, ids(&["r"]));
    assert_eq!(refunded.refund(&chart, &rich), Err(Refusal::Nothing));
    assert_eq!(refunded.unlocked, ids(&["r.a"]));
    assert_eq!(
        refunded.open(&chart, &rich),
        ["r", "r.a", "r.a.0", "r.a.0.a"].into()
    );

    // A client's downgrade and a reset change nothing.
    assert_eq!(
        refunded.client_downgrade(&chart, "r"),
        Err(Refusal::Downgrade)
    );
    assert_eq!(refunded.reset(&chart), Err(Refusal::Reset));
}
