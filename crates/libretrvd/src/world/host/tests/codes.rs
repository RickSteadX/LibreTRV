//! Redeem codes and referrals through the world host: a code's claim in the window once a player,
//! and an invited player at mastery 20 paying its inviter's Refer-A-Friend badge.

use super::*;
use libretrv_store::auth::{CodeKind, NewCode, digest};

use super::super::claims::{AdHoc, Gift, RedeemRefusal};
use crate::identity::codes::redeem_digest;

/// A redeem code for two stones, typed with any case, dashes or spaces, drops its claim in the
/// window of each player once, one try in data/rewards.yaml's pace, as many players as its uses.
#[test]
fn a_redeem_code_drops_its_claim_once_a_player() {
    let (mut f, alice, mut to_alice, _) = gifting();
    let gift = Gift::AdHoc(AdHoc {
        items: vec![("item/zq_stone".to_owned(), 2)],
        text: "$AdHocClaim_SpecialCampaignItem".to_owned(),
    });
    let claim = serde_json::to_string(&gift).unwrap();
    let code = NewCode {
        kind: CodeKind::Redeem,
        code: digest("WINTER2026"),
        account: None,
        uses: 1,
        expires_at: None,
        note: None,
        inviter: None,
        claim: Some(&claim),
    };
    f.store.auth().create_code(Actor::server(), &code).unwrap();
    let bob = f.account("Bob");
    let (mut to_bob, _) = f.join(2, bob, 42);
    drain(&mut to_bob);
    let t0 = Instant::now();
    let redeem = |f: &mut Fixture, account, typed: &str, secs| {
        let at = t0 + Duration::from_secs(secs);
        f.host
            .redeem_code(&mut f.store, account, redeem_digest(typed), at)
    };

    assert_eq!(redeem(&mut f, alice, "x", 0), Err(RedeemRefusal::Unknown));
    assert_eq!(
        redeem(&mut f, alice, "winter 2026", 1),
        Err(RedeemRefusal::TooSoon)
    );
    assert_eq!(redeem(&mut f, alice, "winter-2026", 3), Ok(()));
    // Listed at once: the window's update reaches her.
    assert!(!drain(&mut to_alice).is_empty());
    let rows = f.store.claims().list(alice).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].adhoc,
        serde_json::to_value(&gift)
            .ok()
            .and_then(|g| g.get("ad_hoc").cloned())
    );
    assert_eq!(
        redeem(&mut f, alice, "WINTER2026", 6),
        Err(RedeemRefusal::Redeemed)
    );
    // Its one use is spent: Bob is refused.
    assert_eq!(
        redeem(&mut f, bob, "WINTER2026", 6),
        Err(RedeemRefusal::Unknown)
    );
    assert!(f.store.claims().list(bob).unwrap().is_empty());
}

/// Alice invites Bob with her invite; Bob's mastery reaching 20 counts him once: Alice's own 0xA6
/// f11 says 1 and her Refer-A-Friend tier of one referral pays.
#[test]
fn an_invited_player_at_mastery_20_pays_the_inviters_referral_badge() {
    use crate::world::content::{Catalog, PlayerBuilder, StoreData};
    use crate::world::net_event::{Param, parse_params};
    use libretrv_content::tables::{BadgeGroup, BadgeTable, BadgeTier, Claim, Claims, Collectable};
    use libretrv_content::tables::{Goal, ItemDef, MasteryTable};
    use libretrv_store::auth::{Admission, SignUp};
    use libretrv_world::progress::{ProgressChange, Track};

    const DRAGON: &str = "collections/badge/referral_bronze";
    let mut object = libretrv_entity::ObjectBuilder::new("claimcollectable").unwrap();
    object
        .set_in(0, 11, libretrv_entity::Val::Bool(true))
        .unwrap();
    let claim = Claim {
        kind: "claimcollectable".into(),
        object: object.encode(),
        auto: true,
        collectables: vec![Collectable {
            kind: 14,
            key: DRAGON.into(),
        }],
        ..Claim::default()
    };
    let tier = BadgeTier {
        rank: 0,
        rewards: vec!["referral_pet_dragon".into()],
        class: "referafriend".into(),
        goal: Goal::Referrals { count: 1 },
    };
    let group = BadgeGroup {
        id: "referral_badge".into(),
        tiers: vec![tier],
    };
    let ids = [(
        "referral_pet_dragon".to_owned(),
        "badge_referral_pet_dragon".to_owned(),
    )];
    let prefabs = [(("referral_badge".to_owned(), 0), DRAGON.to_owned())];
    let badges = BadgeTable::from_parts(vec![group], ids, prefabs);
    let item = ItemDef {
        badge: Some(("referral_badge".into(), 0)),
        ..ItemDef::new(DRAGON)
    };
    let players = PlayerBuilder::synthetic().with_owned_only(14, vec![DRAGON.into()]);
    let entry = Arc::new(HubEntry::synthetic_with(players.clone(), None).unwrap());
    let mut f = heap_fixture_with(entry, vec![item], |content| {
        content.claims = Claims::from_claims([("badge_referral_pet_dragon".to_owned(), claim)]);
        content.badges = badges;
        content.mastery = MasteryTable {
            deltas: [vec![0], vec![10; 21]].concat(),
            level_rewards: vec![Vec::new(); 22],
            ..MasteryTable::default()
        };
    });
    let content = f.host.registry().content();
    let catalog = Catalog::load(class_page(), StoreData::builtin(), content, &players).unwrap();
    f.host.set_catalog(Arc::new(catalog));
    let alice = f.account("Alice");
    let invite = NewCode {
        kind: CodeKind::Invite,
        code: digest("FRIEND"),
        account: None,
        uses: 1,
        expires_at: None,
        note: None,
        inviter: Some(alice),
        claim: None,
    };
    f.store
        .auth()
        .create_code(Actor::server(), &invite)
        .unwrap();
    let sign_up = SignUp {
        login_name: "bobby",
        password_hash: "$argon2id$v=19$m=19456,t=2,p=1$c2FsdHNhbHQ$aGFzaGhhc2hoYXNoaGFzaA",
        code: Some(digest("FRIEND")),
        admission: Admission {
            open: false,
            invites: true,
            approval: false,
        },
    };
    let bob = f
        .store
        .auth()
        .sign_up(Actor::server(), &sign_up)
        .unwrap()
        .account();
    let start = Instant::now();
    let completed = |frames: &[Vec<RawMessage>]| {
        let events = frames.iter().flatten();
        let events = events.filter_map(|m| wire::WorldNetEvent::from_raw(m).ok());
        let badge = events.filter(|e| e.event_name == "OnCompletedBadge");
        badge
            .map(|e| parse_params(&e.params.bytes).unwrap())
            .collect::<Vec<_>>()
    };

    // Bob below mastery 20: nothing counts, nothing pays.
    let (mut to_alice, _) = f.join(1, alice, 41);
    f.host.think(&mut f.store, start + Duration::from_secs(1));
    assert!(completed(&drain_frames(&mut to_alice)).is_empty());
    let set = |f: &mut Fixture, level| {
        let action = ("mastery.set", Track::Trv);
        let change = ProgressChange::SetLevel(level);
        let made = f
            .host
            .change_mastery(&mut f.store, Actor::server(), action, bob, change);
        made.unwrap();
    };
    set(&mut f, 19);
    assert_eq!(f.store.auth().referrals_counted(alice).unwrap(), 0);
    // At 20 he counts: Alice is told 1 in her own 0xA6 f11, and her tier pays, once.
    set(&mut f, 20);
    f.host.think(&mut f.store, start + Duration::from_secs(2));
    let frames = drain_frames(&mut to_alice);
    let told = protocol::referrals_update(41, 1).unwrap();
    assert!(frames.iter().flatten().any(|m| *m == told));
    let text = |s: &str| Param::text(s.as_bytes().to_vec());
    let paid = completed(&frames);
    assert_eq!(paid, [vec![text("referral_badge"), Param::Int(0)]]);
    set(&mut f, 21);
    f.host.think(&mut f.store, start + Duration::from_secs(3));
    assert!(completed(&drain_frames(&mut to_alice)).is_empty());
    assert_eq!(f.store.auth().referrals_counted(alice).unwrap(), 1);
    // Her entry holds the count.
    let profile = f.host.own_profile(&mut f.store, SessionId(1)).unwrap();
    assert_eq!(profile.referrals, 1);
}
