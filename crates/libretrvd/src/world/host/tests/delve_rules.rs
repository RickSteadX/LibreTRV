//! A delve's world rules on the world host (D10, `delves::rules`): its rides barred, its placing
//! refused and its digging kept, the ally re-made at a tier start's move, and the Depth Charge
//! through the generic thrower.

use libretrv_content::tables::{
    AbilityUse, AbilityUses, IDENTITY_COMPONENT, ItemCatalog, ItemDef, MOUNT_DATA_COMPONENT,
    MeleeShape, PlaceableItem, PlaceableItems, PlacementMaterial, Prefab, Prefabs, UseKind,
};
use libretrv_world::abilities::AbilityInput;
use libretrv_world::ability_entities::ShotHit;
use libretrv_world::delves::{DelveData, DelveOrder};
use libretrv_world::{
    Block, BlockPos, DelveKind, ItemStack, PROTECTED_CELL_BIT, Position, Rotation,
};

use super::*;
use crate::world::actions::{Actions, Answer};
use crate::world::build::{self, BuildRequest};

/// A made-up mount: an item holding 0xA0 that moves as kind 0 (FACT, a mount's 0xA0 s1 f5).
const MOUNT: &str = "collections/mount/zq_rules_mount";
/// A made-up colour block from the bag.
const BLUE: &str = "placeable/block/color/zq_rules_blue";
/// A made-up stone block, kind 3 (hardness 200, maximum 600: no delve tier scales it).
const STONE: &str = "placeable/block/textured/zq_rules_stone";
/// The Depth Charge (FACT, gap-1-5 §2).
const BOMB: &str = "item/delve/bomb";
/// The Blooming Delevant, a delve-usable mount (its 0x68 f4, FACT).
const DELEVANT: &str = "collections/mount/mammoth_geode_red";

/// The install's Depth Charge and the prefabs its throw reaches, read from their files: its 0x72
/// bullet, and the explosion that bullet's 0x146 spawns on its contact. `None` without
/// `TRV_INSTALL` (printed).
fn bomb_chain() -> Option<(AbilityUse, Vec<Prefab>)> {
    let Some(root) = std::env::var_os("TRV_INSTALL") else {
        eprintln!("TRV_INSTALL is not set: the Depth Charge's part skipped");
        return None;
    };
    let install = libretrv_content::Install::open(root).unwrap();
    let file = |path: &str| {
        let entry = install.entry(&format!("prefabs/{path}.binfab")).unwrap();
        install.read_entry(entry).unwrap()
    };
    let bomb = AbilityUse::read(BOMB, &file(BOMB)).unwrap();
    let UseKind::Thrower(throw) = &bomb.kind else {
        panic!("the bomb is no thrower: {:?}", bomb.kind);
    };
    let bullet = Prefab::read(&throw.bullet, &file(&throw.bullet)).unwrap();
    let blast = bullet
        .spawner
        .as_ref()
        .expect("its contact's spawn")
        .prefab
        .clone();
    let blast = Prefab::read(&blast, &file(&blast)).unwrap();
    Some((bomb, vec![bullet, blast]))
}

/// The placeholder content with [`MOUNT`], [`BLUE`] and [`STONE`], and the Depth Charge when
/// `bomb` holds it.
fn content(bomb: Option<&(AbilityUse, Vec<Prefab>)>) -> Arc<libretrv_world::WorldContent> {
    let mut content = Arc::unwrap_or_clone(tables::placeholder());
    let placeable = |path: &str, block_type, value| PlaceableItem {
        path: path.into(),
        material: PlacementMaterial {
            block_type,
            flags: 0,
            value,
        },
        places: None,
    };
    let items = PlaceableItems {
        items: vec![placeable(BLUE, 24, 0x1638), placeable(STONE, 3, 0)],
    };
    content.blocks = std::mem::take(&mut content.blocks)
        .with_items(&items)
        .unwrap();
    let mount = ItemDef {
        components: vec![IDENTITY_COMPONENT, MOUNT_DATA_COMPONENT],
        conveyance_kinds: vec![0],
        ..ItemDef::new(MOUNT)
    };
    let blue = ItemDef {
        category: "Blocks".into(),
        stackable: true,
        ..ItemDef::new(BLUE)
    };
    let delevant = ItemDef {
        components: vec![IDENTITY_COMPONENT, MOUNT_DATA_COMPONENT],
        conveyance_kinds: vec![0],
        delve_usable: true,
        ..ItemDef::new(DELEVANT)
    };
    content.items = ItemCatalog::from_items(vec![mount, delevant, blue]).into();
    if let Some((bomb, prefabs)) = bomb {
        let prefabs = content
            .prefabs
            .iter()
            .cloned()
            .chain(prefabs.iter().cloned());
        content.prefabs = Prefabs::from_prefabs(prefabs);
        content.abilities = AbilityUses::from_uses([bomb.clone()]).with_readiness(&content.prefabs);
    }
    Arc::new(content)
}

/// A client's game actions as the game connection runs them: its inputs to its inbox and drained
/// there, its ride carried to the world host.
struct Client {
    session: SessionId,
    actions: Actions,
    game: Game,
}

impl Client {
    fn new(f: &Fixture, session: u64) -> Self {
        let mut actions = Actions::default();
        actions.follow_rides(f.host.inbox(SessionId(session)));
        // The connection's items are the world's, which name the mount.
        let mut game = Game::new(f, Instant::now());
        game.items = ItemCatalog::clone(&f.host.registry.content().items);
        Self {
            session: SessionId(session),
            actions,
            game,
        }
    }

    fn send(&mut self, f: &mut Fixture, event: &str, params: &[Param]) -> Answer {
        let now = tokio::time::Instant::now();
        let context = self.game.context(now, None);
        let mut answer = self.actions.on_event(&context, event, params).unwrap();
        let inbox = f.host.inbox(self.session).unwrap();
        for input in std::mem::take(&mut answer.inputs) {
            assert!(inbox.push(input, now.into_std()));
        }
        if let Some(riding) = answer.riding {
            f.host.ride(&mut f.store, self.session, riding);
        }
        f.host.drain_inbox(&mut f.store, self.session);
        answer
    }

    /// `SetClientMounted (state, slot)`.
    fn mounted(&mut self, f: &mut Fixture, state: u64, slot: i64) -> Answer {
        let params = [Param::Uint(state), Param::Int(slot)];
        self.send(f, net_event::SET_CLIENT_MOUNTED, &params)
    }

    /// The begin of [`MOUNT`], its counter `counter`.
    fn begin_mount(&mut self, f: &mut Fixture, counter: i64) -> Answer {
        self.begin(f, counter, MOUNT)
    }

    /// The begin of the conveyance `path`, its counter `counter`.
    fn begin(&mut self, f: &mut Fixture, counter: i64, path: &str) -> Answer {
        let params = [
            Param::Int64(7_000),
            Param::Int64(counter),
            Param::text(path.as_bytes().to_vec()),
        ];
        self.send(f, net_event::BEGIN_OR_QUEUE_INTERACTION, &params)
    }
}

/// The synthetic players, the Blooming Delevant among the mounts.
fn delevant_entry() -> Arc<HubEntry> {
    use crate::world::content::{
        COLLECTION_KINDS, EMBLEM_KIND, Equippable, PlayerBuilder, SYNTHETIC_MARK,
    };
    let collections = COLLECTION_KINDS.iter().map(|kind| {
        let made_up = |n| match kind.kind {
            EMBLEM_KIND => format!("{}/{SYNTHETIC_MARK}_effect_{n}", kind.dir),
            _ => format!("{}/{SYNTHETIC_MARK}_{n}", kind.dir),
        };
        let mut paths: Vec<String> = (1..=2).map(made_up).collect();
        if kind.kind == 2 {
            paths.push(DELEVANT.into());
        }
        let slot_type = Some(kind.slot_type);
        paths
            .into_iter()
            .map(|path| Equippable { path, slot_type })
            .collect()
    });
    let players = PlayerBuilder::synthetic().with_collections(collections.collect());
    Arc::new(HubEntry::synthetic_with(players, None).unwrap())
}

/// Where `session`'s player stands.
fn feet(f: &Fixture, session: u64) -> [f32; 3] {
    let world = f.host.registry.world_of(SessionId(session)).unwrap();
    let instance = f.host.registry.instance(world).unwrap();
    let at = instance.player(SessionId(session)).unwrap().position;
    [at.x, at.y, at.z]
}

/// The cell holding `at`.
fn cell_of(at: [f32; 3]) -> [i32; 3] {
    at.map(|v| v.floor() as i32)
}

fn block_at(f: &Fixture, session: u64, pos: [i32; 3]) -> Block {
    let world = f.host.registry.world_of(SessionId(session)).unwrap();
    let instance = f.host.registry.instance(world).unwrap();
    instance.block_at(build::block_pos(pos))
}

fn blue(f: &Fixture, session: u64) -> u64 {
    let inventory = f.host.registry.inventory(SessionId(session)).unwrap();
    inventory.count_of(BLUE)
}

/// The events to `session` among `events`.
fn to(events: &[Outgoing], session: u64) -> Vec<&WorldEvent> {
    let to = SessionId(session);
    events
        .iter()
        .filter(|out| out.to == to)
        .map(|out| &out.event)
        .collect()
}

/// Plan D10's world rules (kind 17), on Alice and Bob in a depth-23 delve and Carol in the hub:
/// - **rides**: the join bars Mount, Cart and Boat in Alice's 0xA2 f6 and her inbox, her
///   `SetClientMounted` of a mount keeps her on foot told to nobody, her mount's begin is
///   cancelled and told to no one else; wings still glide; Carol in the hub mounts, her begin
///   told and left standing;
/// - **placing**: Alice's block from the bag is refused, the cell and her bag as they were;
///   Carol's is placed; Alice's dig of an unprotected cell of the ground takes it;
/// - **the Depth Charge** (with `TRV_INSTALL`): the install's chain `item/delve/bomb` →
///   `abilities/item/delve_bomb_projectile` → `abilities/item/bomb_explosion`, its explosion
///   power 500, block damage 250 and a sphere of 4 (FACT, gap-1-5 §2); thrown at a stone wall
///   in the delve, it wears each wall cell within 4 of the blast by trunc(250 (1 − d/4)), power
///   500, none beyond (OBSERVED rule, gap-1-5 §4);
/// - **the ally**: Alice's ally, after her server-side move to tier 1's start (the lair
///   prompt's answer, the portal's own move), is made anew beside her at the next tick.
#[test]
fn a_delve_bars_mounts_and_placing_keeps_digging_and_brings_the_ally_and_the_bomb() {
    let chain = bomb_chain();
    let mut f =
        Fixture::start_with_content(None, synthetic(), None, FIRST_ID, content(chain.as_ref()));
    let (alice, bob, carol) = (f.account("Alice"), f.account("Bob"), f.account("Carol"));
    let (mut to_carol, _) = f.join(3, carol, 43);
    let order = DelveOrder::private(&DelveData::builtin().world, 23, vec![alice, bob]);
    let hub = f.hub;
    let world = f
        .host
        .serve_delve(&mut f.store, &order, 7, 1_000)
        .unwrap()
        .world
        .id;
    f.hub = world;
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.join(2, bob, 42);
    f.hub = hub;

    // Rides: barred at the join, to her client and her connection.
    const BARRED: u8 = 0b1011;
    assert_eq!(f.host.barred_rides(world), BARRED);
    assert_eq!(f.host.barred_rides(hub), 0);
    let joined = drain(&mut to_alice);
    assert!(joined.contains(&protocol::no_ride_update(41, BARRED)));
    assert_eq!(f.host.inbox(SessionId(1)).unwrap().barred_rides(), BARRED);
    assert_eq!(f.host.inbox(SessionId(3)).unwrap().barred_rides(), 0);
    let (mut a, mut c) = (Client::new(&f, 1), Client::new(&f, 3));
    let refused = a.mounted(&mut f, 1, 12);
    assert!(refused.others.is_empty() && refused.riding.is_none());
    let mounted = c.mounted(&mut f, 1, 12);
    assert!(!mounted.others.is_empty() && mounted.riding.is_some());
    c.mounted(&mut f, 0, 12);
    // Her mount's begin is cancelled to her; Carol's is left to her ride.
    drain(&mut to_alice);
    drain(&mut to_carol);
    // The others are told nothing of hers, which would toggle their copy of her mount state.
    assert!(a.begin_mount(&mut f, 5).others.is_empty());
    assert!(!c.begin_mount(&mut f, 5).others.is_empty());
    let cancel = |entity| protocol::cancel_interaction(entity, 5);
    assert!(drain(&mut to_alice).contains(&cancel(41)));
    assert!(!drain(&mut to_carol).contains(&cancel(43)));
    // Wings still glide.
    let glide = a.mounted(&mut f, 2, protocol::WINGS_SLOT);
    assert!(!glide.others.is_empty() && glide.riding.is_some());
    a.mounted(&mut f, 0, protocol::WINGS_SLOT);

    // Placing: refused in the delve, the cell and the bag kept; placed in the hub, off its plaza.
    f.step(3, [40.0, 0.0, 0.0]);
    for account in [alice, carol] {
        let items = [ItemStack::new(BLUE, 5)];
        let granted = f.host.grant_items(
            &mut f.store,
            Actor::server(),
            "inventory.grant",
            account,
            &items,
            "test",
        );
        granted.unwrap();
    }
    let now = Instant::now();
    let place = |pos| BuildRequest::Place {
        pos,
        item: bytes::Bytes::from_static(BLUE.as_bytes()),
        to: None,
        tool: 0,
    };
    for (session, placed) in [(1, false), (3, true)] {
        let [x, y, z] = cell_of(feet(&f, session));
        let cell = [x + 1, y + 1, z];
        assert!(block_at(&f, session, cell).is_air(), "{cell:?}");
        f.host
            .build(&mut f.store, SessionId(session), place(cell), now);
        assert_eq!(
            !block_at(&f, session, cell).is_air(),
            placed,
            "session {session}"
        );
        assert_eq!(blue(&f, session), if placed { 4 } else { 5 });
    }
    // Digging: an unprotected cell of the ground under her is taken.
    let [x, y, z] = cell_of(feet(&f, 1));
    let instance = f.host.registry.instance(world).unwrap();
    let dug = (1..=6)
        .flat_map(|down| {
            (-3..=3).flat_map(move |dx| (-3..=3).map(move |dz| [x + dx, y - down, z + dz]))
        })
        .find(|&pos| {
            let cell = instance.cell_at(build::block_pos(pos), false);
            cell.is_some_and(|cell| cell.kind != 0 && cell.data & PROTECTED_CELL_BIT == 0)
        })
        .expect("an unprotected cell of the start room's ground");
    f.host.build(
        &mut f.store,
        SessionId(1),
        BuildRequest::Destroy { pos: dug },
        now,
    );
    assert!(block_at(&f, 1, dug).is_air(), "{dug:?}");

    // The Depth Charge, thrown along +x at a stone wall 4 to 12 ahead.
    if let Some((bomb, prefabs)) = &chain {
        let UseKind::Thrower(throw) = &bomb.kind else {
            unreachable!()
        };
        assert_eq!(throw.bullet, "abilities/item/delve_bomb_projectile");
        let [bullet, blast] = &prefabs[..] else {
            unreachable!()
        };
        let spawned = &bullet.spawner.as_ref().unwrap().prefab;
        assert_eq!(spawned, "abilities/item/bomb_explosion");
        let explosion = blast.explosion.as_ref().expect("the blast's 0xB2");
        let (power, damage) = (explosion.hit.hit.power, explosion.hit.hit.block_damage);
        assert_eq!((power, damage), (Some(500), 250));
        let Some(MeleeShape::Sphere { radius }) = explosion.shape else {
            panic!("{:?}", explosion.shape);
        };
        assert_eq!(radius, 4.0);
        let stone = build::item_block(&f.host.registry.content().blocks, STONE.as_bytes()).unwrap();
        let [x, y, z] = cell_of(feet(&f, 1));
        // The wall from 4 ahead, its foot a cell under hers; air before it down to her feet.
        let mut wall = BTreeSet::new();
        let cells = (1..=12)
            .flat_map(|dx| (-1..=6).flat_map(move |dy| (-5..=5).map(move |dz| [dx, dy, dz])));
        for [dx, dy, dz] in cells {
            let pos = BlockPos::new(x + dx, y + dy, z + dz);
            let block = match (dx >= 4, dy >= 0) {
                (true, _) => Block::Palette(stone),
                (false, true) => Block::Air,
                (false, false) => continue,
            };
            f.host
                .registry
                .edit_block(SessionId(1), pos, block)
                .unwrap();
            if dx >= 4 {
                wall.insert(pos);
            }
        }
        let t0 = Instant::now();
        let (item, counter, path) = (9_000, 21, BOMB.to_owned());
        let inputs = [
            AbilityInput::Begin {
                item,
                counter,
                path: path.clone(),
                hit: ShotHit::Full,
            },
            AbilityInput::Throw {
                item,
                counter,
                direction: [1.0, 0.0, 0.0],
                container: 0,
            },
            AbilityInput::End {
                counter,
                path,
                until: None,
            },
        ];
        let mut events = Vec::new();
        for input in inputs {
            events.extend(f.host.registry.ability_input(SessionId(1), input, t0));
        }
        for tick in 1..=20 {
            events.extend(f.host.registry.tick(t0 + Duration::from_millis(40 * tick)));
        }
        let told = to(&events, 1);
        let blasts: Vec<[f32; 3]> = (told.iter())
            .filter_map(|event| match event {
                WorldEvent::AbilityEntitySpawned(view) if view.prefab == *spawned => {
                    Some(view.position)
                }
                _ => None,
            })
            .collect();
        let [at] = blasts[..] else {
            panic!("one blast: {blasts:?}");
        };
        let falloff = |pos: BlockPos| {
            let [dx, dy, dz] = [pos.x, pos.y, pos.z].map(|v| v as f32 + 0.5);
            let [dx, dy, dz] = [at[0] - dx, at[1] - dy, at[2] - dz];
            let d = (dz * dz + dy * dy + dx * dx).sqrt();
            (d, ((1.0 - (1.0 / radius) * d) * damage as f32) as i64)
        };
        let worn: BTreeMap<BlockPos, u32> = (told.iter())
            .filter_map(|event| match event {
                WorldEvent::BlockDamaged {
                    pos,
                    amount,
                    power: 500,
                    hitter,
                } if *hitter == EntityId(41) => Some((*pos, *amount)),
                _ => None,
            })
            .collect();
        for (&pos, &amount) in &worn {
            let (d, most) = falloff(pos);
            assert!(
                d < radius && i64::from(amount) <= most,
                "{pos} {amount} at {d}"
            );
        }
        // Each wall cell within the sphere takes its falloff whole (none is worn out at 600).
        let reached: BTreeMap<BlockPos, u32> = (wall.iter())
            .filter_map(|&pos| {
                let (_, amount) = falloff(pos);
                Some((pos, u32::try_from(amount).ok().filter(|&a| a > 0)?))
            })
            .collect();
        assert!(reached.len() > 20, "{at:?}: {reached:?}");
        let walled: BTreeMap<BlockPos, u32> = (worn.iter())
            .filter(|(pos, _)| wall.contains(pos))
            .map(|(pos, amount)| (*pos, *amount))
            .collect();
        assert_eq!(walled, reached);
    }

    // The ally: Bob stands at tier 1's start; Alice's answer to the lair prompt moves her there.
    let npc = "collections/pet/zq_rules_pet_npc".to_owned();
    let now = Instant::now();
    let (ally, _) = f
        .host
        .registry
        .set_ally(SessionId(1), Some(npc.clone()), now)
        .unwrap();
    let ally = ally.unwrap();
    let [ax, ay, az] = DelveData::builtin().station.portal.arrive;
    let arrival = Position::new(832.0 + ax, ay, az);
    f.host
        .registry
        .move_player(SessionId(2), arrival, Rotation::default(), [0.0; 3])
        .unwrap();
    f.host.registry.delve_ahead(SessionId(1), now).unwrap();
    let here = feet(&f, 1);
    assert!(here[0] >= 832.0, "{here:?}");
    let told = f.host.registry.tick(now + Duration::from_millis(40));
    let remade = to(&told, 1).into_iter().find_map(|event| match event {
        WorldEvent::AllySpawned(view) if view.owner == EntityId(41) => Some(view.clone()),
        _ => None,
    });
    let remade = remade.expect("the ally made anew");
    assert!(remade.ally != ally && remade.npc == npc);
    let gap = |a: [f32; 3]| ((a[0] - here[0]).powi(2) + (a[2] - here[2]).powi(2)).sqrt();
    assert!(
        gap(remade.position) <= tuning().allies.start_after,
        "{remade:?} {here:?}"
    );
    let now_at = f
        .host
        .registry
        .ally_of(SessionId(1), now + Duration::from_millis(40))
        .unwrap();
    assert_eq!(now_at.ally, remade.ally);
}

/// Plan D3b's merged activation: the adds of an asset-form delve birth's batch ride in its
/// activation, activated in the same batch, as one `WORLD_ENTITY_UPDATE` of 0x58, 0x26, 0x102
/// (its f0 map, then its f1), 0x0E and 0x76 (OBSERVED delves conn 10: a monolith pack mob's
/// mutator in f0 and its `viking_dino_delve_chancetoapply` in f1); a mob of no delve birth, as
/// every other world's, keeps its adds and its activation apart.
/// fx2-world's delve-usable rides (0x68 f4; data/delves/rules.yaml) in a private delve: Bob joins with the
/// Blooming Delevant on his bar, and his 0xA2 f6 and his inbox bar Cart and Boat alone; his
/// Delevant's begin stands and its `SetClientMounted` rides. Alice joins on a made-up mount,
/// barred; choosing the Delevant there lifts her mount bar, told once to her client, and the
/// made-up mount chosen again puts it back. A public delve lets no usable ride through.
#[test]
fn a_delve_usable_mount_on_the_bar_rides_in_a_private_delve_alone() {
    const BARRED: u8 = 0b1011;
    const PASSED: u8 = 0b1010;
    let mut f = Fixture::start_with_content(None, delevant_entry(), None, FIRST_ID, content(None));
    let (alice, bob) = (f.account("Alice"), f.account("Bob"));
    let made_up = format!(
        "collections/mount/{}_1",
        crate::world::content::SYNTHETIC_MARK
    );
    for account in [alice, bob] {
        f.collect(account, &[(2, DELEVANT.to_owned()), (2, made_up.clone())]);
    }
    let chosen = serde_json::json!({ "2": DELEVANT });
    let extras = [(COLLECTIONS_KEY, &chosen)];
    f.store.profile().set_extras(bob, &extras).unwrap();
    let order = DelveOrder::private(&DelveData::builtin().world, 23, vec![alice, bob]);
    let hub = f.hub;
    let world = f
        .host
        .serve_delve(&mut f.store, &order, 7, 1_000)
        .unwrap()
        .world
        .id;
    f.hub = world;
    let (mut to_alice, _) = f.join(1, alice, 41);
    let (mut to_bob, _) = f.join(2, bob, 42);
    f.hub = hub;
    assert!(drain(&mut to_alice).contains(&protocol::no_ride_update(41, BARRED)));
    assert!(drain(&mut to_bob).contains(&protocol::no_ride_update(42, PASSED)));
    assert_eq!(f.host.inbox(SessionId(2)).unwrap().barred_rides(), PASSED);
    let mut b = Client::new(&f, 2);
    assert!(!b.begin(&mut f, 5, DELEVANT).others.is_empty());
    assert!(!drain(&mut to_bob).contains(&protocol::cancel_interaction(42, 5)));
    let rode = b.mounted(&mut f, 1, 12);
    assert!(!rode.others.is_empty() && rode.riding.is_some());

    let bars = |messages: &[RawMessage], barred| {
        let bar = protocol::no_ride_update(41, barred);
        messages.iter().filter(|message| **message == bar).count()
    };
    f.host
        .equip(&mut f.store, SessionId(1), 2, DELEVANT)
        .unwrap();
    assert_eq!(bars(&drain(&mut to_alice), PASSED), 1);
    assert_eq!(f.host.inbox(SessionId(1)).unwrap().barred_rides(), PASSED);
    f.host
        .equip(&mut f.store, SessionId(1), 2, &made_up)
        .unwrap();
    assert_eq!(bars(&drain(&mut to_alice), BARRED), 1);
    assert_eq!(f.host.inbox(SessionId(1)).unwrap().barred_rides(), BARRED);

    let (rules, items) = (
        crate::world::host::delves::rules::data(),
        &f.host.registry.content().items,
    );
    let passed = |mode, on_bar: &[(&str, usize)]| rules.passed(mode, on_bar, items);
    assert_eq!(passed(DelveKind::Private, &[(DELEVANT, 12)]), 1);
    assert_eq!(passed(DelveKind::Challenge, &[(DELEVANT, 12)]), 1);
    assert_eq!(passed(DelveKind::Public, &[(DELEVANT, 12)]), 0);
    assert_eq!(passed(DelveKind::Private, &[(MOUNT, 12)]), 0);
}

#[test]
fn an_asset_delve_births_adds_ride_in_its_activation() {
    use libretrv_world::delves::births::DelveBirth;
    use libretrv_world::delves::types::SpawnForm;
    use libretrv_world::effects::EffectMap;

    use crate::world::content::{MobCatalog, plain_view};

    let mut f = Fixture::start_with_content(None, synthetic(), None, FIRST_ID, content(None));
    let alice = f.account("Alice");
    let (mut to_alice, _) = f.join(1, alice, 41);
    drain(&mut to_alice);
    let session = SessionId(1);
    let data = Data::builtin();
    let now = Instant::now();
    let born = |entity: u64, delve: bool| {
        let mut view = plain_view(
            data,
            mob("tortoise"),
            entity + 1,
            [3.5, 32.0, 3.5],
            [3, 32, 3],
            0.0,
        );
        view.entity = EntityId(entity);
        view.delve = delve.then(|| {
            Box::new(DelveBirth {
                form: SpawnForm::Asset,
                tier: 0,
                dark: 0.0,
                context: 51,
                effects: Vec::new(),
            })
        });
        let add = |effect: u64, map, prefab: &str, component| {
            let event = WorldEvent::EffectAdded {
                holder: EntityId(entity),
                effect: EntityId(effect),
                map,
                prefab: prefab.to_owned(),
                component,
                source: None,
                caster: EntityId(entity),
                team: 2,
                start: now,
                // Neither adds `transient`: a hit never does, and the chance's prefab holds it (FACT).
                transient: false,
                next_tick: None,
                from: EntityId(entity),
            };
            Outgoing::new(session, event)
        };
        let activated = WorldEvent::MobActivated {
            mob: EntityId(entity),
            fighting: false,
        };
        vec![
            Outgoing::new(session, WorldEvent::MobSpawned(view)),
            add(
                entity + 4,
                EffectMap::F0,
                "abilities/delve/mutators/spawnclone_ondamage",
                0x12C,
            ),
            add(
                entity + 5,
                EffectMap::F1,
                "effects/viking_dino_delve_chancetoapply",
                0x226,
            ),
            Outgoing::new(session, activated),
        ]
    };
    // The updates of `entity` told, each its runs' components in order.
    let updates = |messages: &[RawMessage], entity: u64| -> Vec<Vec<u64>> {
        let updates = messages
            .iter()
            .filter(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID);
        let mine =
            updates.filter(|m| m.field(0).and_then(|f| f.value.as_int()) == Some(entity.into()));
        let runs = mine.filter_map(|m| Some(m.field(1)?.value.as_bytes()?.to_vec()));
        runs.map(|run| {
            let update = libretrv_entity::UpdateView::parse(&run).unwrap();
            update.wires().collect()
        })
        .collect()
    };

    f.host.route_engine(&mut f.store, born(90_000, true), now);
    let told = drain(&mut to_alice);
    assert_eq!(
        updates(&told, 90_000),
        [vec![0x58, 0x26, 0x102, 0x0E, 0x76]]
    );
    let merged = told
        .iter()
        .find(|m| m.type_id == wire::WorldEntityUpdate::TYPE_ID)
        .unwrap();
    let run = merged.field(1).unwrap().value.as_bytes().unwrap().to_vec();
    let update = libretrv_entity::UpdateView::parse(&run).unwrap();
    let effects = update.component(0x102).unwrap();
    for (map, id) in [(0, 90_004), (1, 90_005)] {
        let patch = effects.patch(0, map).unwrap();
        let keys: Vec<u64> = patch.entries.iter().map(|(key, _)| *key).collect();
        assert_eq!(keys, [id], "map f{map}");
    }

    f.host.route_engine(&mut f.store, born(91_000, false), now);
    let told = drain(&mut to_alice);
    assert_eq!(
        updates(&told, 91_000),
        [vec![0x102], vec![0x102], vec![0x58, 0x26, 0x0E, 0x76]]
    );
    let activation = protocol::object_activation(91_000, MobCatalog::activation(data));
    assert_eq!(told.last(), Some(&activation));
}
