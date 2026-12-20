//! The star chart.

use super::*;

/// The star chart's requests, on a made-up copy of its Cubesly path under the install's names. The
/// first touch makes the status with its three roots. Keys unlock a major star and pay its claim.
/// Spheres light the stars, each after its parent. The Minor Star of Light puts its 50 Light on. A
/// relog keeps it all. One key refunds the chart, its spheres back, its effects ended and its
/// paths kept.
#[test]
fn star_chart_request_flow() {
    use crate::world::content::{Catalog, PlayerBuilder, StoreData};
    use crate::world::net_event::ProgressionAsk::{self, Refund, Touch, Unlock, Upgrade};
    use libretrv_content::tables::{
        Claim, Claims, EffectDetail, Grant, ItemCatalog, ItemDef, Material, Modifier, Node, Param,
        Prefabs, ProgressionSystem, ProgressionSystems, Requirement, Root, STAT_EFFECT_COMPONENT,
        StatEffect, Upgrade as Star, prefab_key,
    };
    use libretrv_entity::{ComponentView, Obj, ObjectBuilder, Val};
    use libretrv_world::inventory::ContainerKind;

    const KEY: &str = "item/currency/progression/progression_branch_unlock";
    const SPHERE: &str = "item/currency/progression/progression_node_unlock";
    const FRAGMENT: &str = "item/dragon/egg/zq_balefire_fragment";
    const CLAIM: &str = "progression_balefire_dragon_fragment";
    const LIGHT: &str = "abilities/progression/pve/b.0.a.1.a.1_light_node_unlock_statmod";
    const STAR: &str = "gl.pve.b.0.a.1.a.1";
    let cost = |prefab: &str, count| {
        vec![Material {
            prefab: prefab.to_owned(),
            count,
        }]
    };
    let needs = |node: &str, tree: &str| {
        let text = |text: &str| Param::Text(text.to_owned());
        Some(Requirement {
            kind: "progression".to_owned(),
            fields: vec![(0, text("standard")), (1, text(node)), (2, text(tree))],
            children: Vec::new(),
        })
    };
    let node = |cost, requirement, auto_unlock| Node {
        cost,
        requirement,
        auto_unlock,
        ..Node::default()
    };
    let major = |keys, requirement| Node {
        unlock_claims: vec![CLAIM.to_owned()],
        ..node(cost(KEY, keys), requirement, false)
    };
    let roots = ["gl.gathering", "gl.pve", "gl.combat"];
    let chain = [
        "gl.pve",
        "gl.pve.b",
        "gl.pve.b.0",
        "gl.pve.b.0.a",
        "gl.pve.b.0.a.1",
    ];
    let chain = chain.iter().chain(&["gl.pve.b.0.a.1.a", STAR]);
    let mut nodes: BTreeMap<String, Node> = roots
        .iter()
        .map(|root| (root.to_string(), node(Vec::new(), None, true)))
        .collect();
    nodes.extend([
        ("gl.pve.b".to_owned(), node(Vec::new(), None, true)),
        ("gl.pve.b.0".to_owned(), major(3, needs("", "gl.pve"))),
        (
            "gl.pve.b.0.a".to_owned(),
            node(Vec::new(), needs("gl.pve.b.0", ""), true),
        ),
        (
            "gl.pve.b.0.a.1".to_owned(),
            node(Vec::new(), needs("gl.pve.b.0.a", ""), true),
        ),
        (
            "gl.pve.b.0.a.1.a".to_owned(),
            major(30, needs("gl.pve.b.0", "")),
        ),
        (
            STAR.to_owned(),
            node(Vec::new(), needs("gl.pve.b.0.a.1.a", ""), true),
        ),
    ]);
    let chain: Vec<&str> = chain.copied().collect();
    let mut upgrades: BTreeMap<String, Star> = roots
        .iter()
        .map(|root| {
            (
                root.to_string(),
                Star {
                    root: root.to_string(),
                    ..Star::default()
                },
            )
        })
        .collect();
    for pair in chain.windows(2) {
        let star = Star {
            cost: cost(SPHERE, 1),
            parent: Some(pair[0].to_owned()),
            root: "gl.pve".to_owned(),
            grant: if pair[1] == STAR {
                Grant::Effects(vec![prefab_key(LIGHT)])
            } else {
                Grant::Nothing
            },
            ..Star::default()
        };
        upgrades.insert(pair[1].to_owned(), star);
        let parent = upgrades.get_mut(pair[0]).unwrap();
        parent.children.push(pair[1].to_owned());
    }
    let chart = ProgressionSystem {
        name: "standard".to_owned(),
        roots: (roots.iter())
            .map(|root| Root {
                node: root.to_string(),
                at_creation: true,
            })
            .collect(),
        unlock_cap: -1,
        upgrade_cap: -1,
        downgrade: false,
        reset_mode: 0,
        reset_cost: cost(KEY, 1),
        nodes,
        upgrades,
    };
    let light = Modifier {
        stat: 39,
        op: 1,
        amount: 50.0,
        label: "progression_gl_physdmg_unlock".into(),
        flags: 3,
        ..Modifier::read(&Default::default())
    };
    let stats = EffectDetail::Stats(StatEffect {
        modifiers: vec![light],
        holder_is_source: false,
    });
    let effect = effect_prefab(LIGHT, vec![STAT_EFFECT_COMPONENT], -1.0, stats);
    let item = |path: &str, category: &str| ItemDef {
        category: category.into(),
        stackable: true,
        ..ItemDef::new(path)
    };
    let items = [
        item(KEY, "Currency"),
        item(SPHERE, "Currency"),
        item(FRAGMENT, "Items"),
    ];
    let fragment = Obj::new()
        .with(0, Val::Str(FRAGMENT.into()))
        .with(1, Val::Int(1));
    let mut object = ObjectBuilder::new("claimprefab").unwrap();
    object.set_in(0, 11, Val::Bool(true)).unwrap();
    object
        .set_in(1, 0, Val::List(vec![Val::Obj(fragment)]))
        .unwrap();
    let template = Claim {
        kind: "ClaimPrefab".into(),
        items: vec![(FRAGMENT.into(), 1)],
        object: object.encode(),
        auto: true,
        ..Claim::default()
    };
    let mut content = Arc::unwrap_or_clone(tables::placeholder())
        .with_items(ItemCatalog::from_items(Vec::from(items)));
    content.claims = Claims::from_claims([(CLAIM.to_owned(), template)]);
    content.prefabs = Prefabs::from_prefabs(content.prefabs.iter().cloned().chain([effect]));
    content.progression = ProgressionSystems {
        systems: [("standard".to_owned(), chart)].into(),
    };
    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, Arc::new(content));
    let classes = class_page();
    let players = PlayerBuilder::synthetic();
    let catalog = Catalog::load(
        classes,
        StoreData::builtin(),
        f.host.registry().content(),
        &players,
    );
    f.host.set_catalog(Arc::new(catalog.unwrap()));
    let alice = f.account("Alice");
    let held = [(KEY, 34), (SPHERE, 6)].map(|(prefab, count)| libretrv_store::ItemRow {
        container: ContainerKind::Currency.index(),
        slot: if prefab == KEY { 0 } else { 1 },
        prefab: prefab.into(),
        count,
        data: None,
    });
    f.store.items().write(alice, &held, &[]).unwrap();
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let alice_s = SessionId(1);
    let ask = |f: &mut Fixture, ask: ProgressionAsk| {
        f.host.progression(&mut f.store, alice_s, "standard", &ask);
    };
    let count = |f: &Fixture, prefab| {
        let inventory = f.host.registry().inventory(alice_s).unwrap();
        inventory.crafting_count(prefab)
    };
    let light_of = |f: &Fixture| f.host.registry().stats(alice_s).unwrap().value(39);
    // 0x7E8 f1's standard status in the frame, its upgrades (f0) and open nodes (f1).
    let shown = |frame: &[RawMessage]| {
        let body = deltas(frame, 41, protocol::PROGRESSION_COMPONENT)
            .pop()
            .unwrap();
        let view = ComponentView::parse_delta(protocol::PROGRESSION_COMPONENT, &body).unwrap();
        let Some(Val::StrMap(systems)) = view.get(0, 1) else {
            panic!("no f1 in {body:?}");
        };
        let [(name, Val::Obj(status))] = &systems[..] else {
            panic!("{systems:?}");
        };
        let list = |num| match status.get(0, num) {
            Some(Val::List(ids)) => ids.iter().map(|id| format!("{id:?}")).collect::<Vec<_>>(),
            other => panic!("f{num} {other:?}"),
        };
        assert_eq!(name, "standard");
        (list(0), list(1))
    };
    let quoted = |ids: &[&str]| -> Vec<String> {
        ids.iter()
            .map(|id| format!("{:?}", Val::Str((*id).to_owned())))
            .collect()
    };
    let refresh_alone = |frames: Vec<Vec<RawMessage>>| {
        assert_eq!(
            frames.iter().map(|frame| names(frame)).collect::<Vec<_>>(),
            [["ClientRefreshProgressionUI"]]
        );
    };
    let base = light_of(&f);

    // The first touch makes the status with its three roots; the second sends nothing.
    ask(&mut f, Touch);
    let frames = drain_frames(&mut to_alice);
    let [frame] = &frames[..] else {
        panic!("{} frames", frames.len());
    };
    assert_eq!(names(frame).last().unwrap(), "ClientRefreshProgressionUI");
    assert_eq!(shown(frame).0, quoted(&roots));
    ask(&mut f, Touch);
    assert!(drain(&mut to_alice).is_empty());

    // Three keys unlock the major star and pay its claim, after the answer's frame.
    ask(&mut f, Unlock("gl.pve.b.0".into()));
    let frames = drain_frames(&mut to_alice);
    assert_eq!(
        names(&frames[0]).last().unwrap(),
        "ClientRefreshProgressionUI"
    );
    assert!(
        shown(&frames[0])
            .1
            .contains(&quoted(&["gl.pve.b.0.a.1"])[0])
    );
    assert_eq!((count(&f, KEY), count(&f, FRAGMENT)), (31, 1));
    // Spheres light the stars along the path, each after its parent.
    for star in &chain[1..5] {
        ask(&mut f, Upgrade((*star).into()));
    }
    assert_eq!(count(&f, SPHERE), 2);
    drain(&mut to_alice);
    ask(&mut f, Unlock("gl.pve.b.0.a.1.a".into()));
    drain(&mut to_alice);
    ask(&mut f, Upgrade(STAR.into()));
    refresh_alone(drain_frames(&mut to_alice));
    ask(&mut f, Upgrade("gl.pve.b.0.a.1.a".into()));
    drain(&mut to_alice);
    ask(&mut f, Upgrade(STAR.into()));
    let frames = drain_frames(&mut to_alice);
    let [frame] = &frames[..] else {
        panic!("{} frames", frames.len());
    };
    assert_eq!(names(frame).last().unwrap(), "ClientRefreshProgressionUI");
    let added = map_patches(frame, 41, 1).0;
    assert!(added.iter().any(|(_, path, _)| *path == prefab_key(LIGHT)));
    assert_eq!((light_of(&f) - base, count(&f, SPHERE)), (50.0, 0));
    let sheet = f.host.registry().stats(alice_s).unwrap();
    let labels = sheet.modifiers().values().map(|m| m.label.as_str());
    assert_eq!(
        labels
            .filter(|l| *l == "progression_gl_physdmg_unlock")
            .count(),
        1
    );

    // A relog keeps the status and its Light.
    f.host.leave(&mut f.store, alice_s);
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    assert_eq!(light_of(&f) - base, 50.0);
    let profile = f.host.own_profile(&mut f.store, alice_s).unwrap();
    let held: Vec<&str> = profile.progression[0]
        .1
        .upgrades
        .iter()
        .map(String::as_str)
        .collect();
    assert_eq!(held, [&roots[..], &chain[1..]].concat());

    // One key refunds it: the spheres back, the Light gone, the paths kept, the roots again.
    ask(&mut f, Refund);
    let frames = drain_frames(&mut to_alice);
    let [frame] = &frames[..] else {
        panic!("{} frames", frames.len());
    };
    assert_eq!(names(frame).last().unwrap(), "ClientRefreshProgressionUI");
    assert_eq!(shown(frame).0, quoted(&roots));
    assert!(!map_patches(frame, 41, 1).1.is_empty());
    assert_eq!((count(&f, KEY), count(&f, SPHERE)), (0, 6));
    assert_eq!(light_of(&f), base);
    let status = &f.host.members[&alice_s].progression["standard"];
    assert_eq!(status.unlocked, ["gl.pve.b.0", "gl.pve.b.0.a.1.a"]);
    // Without a key, the next refund gets the refresh alone.
    ask(&mut f, Refund);
    refresh_alone(drain_frames(&mut to_alice));
}
