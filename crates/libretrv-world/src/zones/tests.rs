//! Tests of the zone layout on made-up scenarios. The layout's agreement with an official world
//! is `the_port_gives_every_cell_the_zone_the_client_gave_it` in tests/it/map_parity.rs.

use super::*;

/// A made-up adventure-like scenario: a world edge at ring 12, fixed start hexes, a ring band and
/// weighted zones with least distances.
fn spec(zones: Vec<ZoneRule>) -> ScenarioSpec {
    ScenarioSpec {
        hex_size: [100.0, 100.0],
        jitter_factor: 0.8,
        noise_scale: [250.0, 250.0],
        ring_random: true,
        cell_seeds: CellSeeds::Integer,
        zones,
        zone_test: ZoneTest::Centre,
    }
}

fn adventure() -> ScenarioSpec {
    spec(vec![
        ZoneRule::new(Placement::Ring, 12, 12),
        ZoneRule::new(Placement::Fixed, 0, 0),
        ZoneRule::new(Placement::Fixed, 2, -1),
        ZoneRule::new(Placement::Ring, 5, 5),
        ZoneRule::new(Placement::Weighted, 10, 0),
        ZoneRule::new(Placement::Weighted, 30, 3),
        ZoneRule::new(Placement::Weighted, 60, 6),
    ])
}

/// Every hex within `n` rings of the origin.
fn disc(n: u32) -> Vec<Hex> {
    (0..=n).flat_map(|ring| Hex::ORIGIN.ring(ring)).collect()
}

#[test]
fn fixed_hexes_win_over_everything() {
    let mut zones = adventure().zones;
    // A scattered zone and a ring zone that both cover the fixed hex (2, -1), at distance 2.
    zones.push(ZoneRule {
        placement: Placement::Scattered,
        a: 2,
        b: 2,
        count: 12,
    });
    zones.push(ZoneRule::new(Placement::Ring, 0, 3));
    let layout = ZoneLayout::new(&spec(zones), 9);
    assert_eq!(layout.zone_of(Hex::ORIGIN), Some(1));
    assert_eq!(layout.zone_of(Hex::new(2, -1)), Some(2));
}

#[test]
fn scattered_hexes_win_over_rings_and_weights() {
    let mut zones = adventure().zones;
    zones.push(ZoneRule {
        placement: Placement::Scattered,
        a: 5,
        b: 5,
        count: 6,
    });
    let layout = ZoneLayout::new(&spec(zones), 9);
    let scattered: Vec<Hex> = Hex::ORIGIN
        .ring(5)
        .into_iter()
        .filter(|&h| layout.zone_of(h) == Some(7))
        .collect();
    assert_eq!(scattered.len(), 6);
    // The rest of ring 5 is the ring zone's.
    assert!(
        Hex::ORIGIN
            .ring(5)
            .into_iter()
            .filter(|h| !scattered.contains(h))
            .all(|h| layout.zone_of(h) == Some(3))
    );
}

#[test]
fn ring_zones_win_over_weights_and_the_outermost_takes_what_lies_beyond() {
    let layout = ZoneLayout::new(&adventure(), 4);
    for hex in Hex::ORIGIN.ring(5) {
        assert_eq!(layout.zone_of(hex), Some(3), "{hex:?}");
    }
    for n in [12, 13, 20, 40] {
        for hex in Hex::ORIGIN.ring(n) {
            assert_eq!(layout.zone_of(hex), Some(0), "{hex:?}");
        }
    }
}

#[test]
fn weighted_zones_keep_their_least_distance() {
    let layout = ZoneLayout::new(&adventure(), 4);
    for hex in disc(11) {
        let d = hex.distance(Hex::ORIGIN);
        match layout.zone_of(hex) {
            Some(5) => assert!(d >= 3, "{hex:?}"),
            Some(6) => assert!(d >= 6, "{hex:?}"),
            Some(_) => {}
            None => panic!("no zone at {hex:?}"),
        }
    }
    // Far enough out, all three weighted zones occur.
    let mut wide = adventure();
    wide.zones[0] = ZoneRule::new(Placement::Ring, 40, 40);
    let wide = ZoneLayout::new(&wide, 4);
    let seen: HashSet<usize> = disc(39)
        .into_iter()
        .filter(|h| h.distance(Hex::ORIGIN) >= 6)
        .filter_map(|h| wide.zone_of(h))
        .collect();
    assert!(
        seen.contains(&4) && seen.contains(&5) && seen.contains(&6),
        "{seen:?}"
    );
}

#[test]
fn the_weighted_walk_gives_the_first_zone_one_more_value() {
    // Weights 2 and 3 share draws 0 to 4: the first takes 0, 1 and 2, the second 3 and 4.
    let picks: Vec<usize> = (0..5).map(|r| weighted_pick(&[2, 3], r)).collect();
    assert_eq!(picks, [0, 0, 0, 1, 1]);
    // With equal weights of 1 the second zone is never drawn.
    assert_eq!(weighted_pick(&[1, 1], 0), 0);
    assert_eq!(weighted_pick(&[1, 1], 1), 0);
    // A draw past every weight takes the last.
    assert_eq!(weighted_pick(&[1, 1], 9), 1);
}

#[test]
fn the_outer_ring_follows_the_clients_test() {
    assert_eq!(outer_ring(&[]), i32::MIN);
    assert_eq!(outer_ring(&[ZoneRule::new(Placement::Ring, 2, 9)]), 9);
    // b of i32::MAX makes the outermost ring 0, as FUN_140947f30 does.
    assert_eq!(
        outer_ring(&[ZoneRule::new(Placement::Ring, 0, i32::MAX)]),
        0
    );
}

#[test]
fn rings_shared_by_angle_follow_the_sector_formula() {
    let mut s = spec(vec![
        ZoneRule::new(Placement::Ring, 0, 8),
        ZoneRule::new(Placement::Ring, 0, 8),
        ZoneRule::new(Placement::Ring, 0, 8),
    ]);
    s.ring_random = false;
    let layout = ZoneLayout::new(&s, 1);
    assert_eq!(layout.zone_of(Hex::ORIGIN), Some(0));
    let mut seen = HashSet::new();
    for hex in Hex::ORIGIN.ring(4) {
        let zone = layout.zone_of(hex).unwrap();
        assert_eq!(zone, angle_sector(hex, 4, 3));
        seen.insert(zone);
    }
    assert_eq!(seen.len(), 3);
    // (3, -1) lies about 19° below the x axis: (−19° + 180°) / 360° of 18 sectors is 8.04.
    assert_eq!(angle_sector(Hex::new(3, -1), 3, 25), 8);
}

#[test]
fn rings_shared_at_random_draw_per_hex() {
    let layout = ZoneLayout::new(
        &spec(vec![
            ZoneRule::new(Placement::Ring, 0, 8),
            ZoneRule::new(Placement::Ring, 0, 8),
        ]),
        77,
    );
    let zones: Vec<usize> = disc(8)
        .into_iter()
        .filter_map(|h| layout.zone_of(h))
        .collect();
    let first = zones.iter().filter(|&&z| z == 0).count();
    assert!(
        first > zones.len() / 4 && first < zones.len() * 3 / 4,
        "{first} of {}",
        zones.len()
    );
    // The draw for a hex: xorshift128 from w = 12345 r + 1103515245 q + seed.
    let hex = Hex::new(3, -1);
    let w = (hex.r as u32)
        .wrapping_mul(12_345)
        .wrapping_add((hex.q as u32).wrapping_mul(1_103_515_245))
        .wrapping_add(77);
    let expected = (rng::XorShift128::new(w).next_u32() % 2) as usize;
    assert_eq!(layout.zone_of(hex), Some(expected));
}

#[test]
fn an_empty_scenario_has_no_zone_and_a_weightless_one_falls_back_to_the_first() {
    let layout = ZoneLayout::new(&spec(Vec::new()), 3);
    assert_eq!(layout.zone_of(Hex::ORIGIN), None);
    assert_eq!(layout.zone_at(10.0, 10.0), None);
    let far = ZoneLayout::new(&spec(vec![ZoneRule::new(Placement::Weighted, 5, 99)]), 3);
    assert_eq!(far.zone_of(Hex::new(1, 1)), Some(0));
    let other = ZoneLayout::new(&spec(vec![ZoneRule::new(Placement::from_mode(4), 1, 1)]), 3);
    assert_eq!(other.zone_of(Hex::new(1, 1)), Some(0));
}

#[test]
fn the_layout_is_a_function_of_its_seed() {
    let a = ZoneLayout::new(&adventure(), 1_234);
    let b = ZoneLayout::new(&adventure(), 1_234);
    let c = ZoneLayout::new(&adventure(), 1_235);
    let hexes = disc(11);
    let za: Vec<_> = hexes.iter().map(|&h| a.zone_of(h)).collect();
    let zb: Vec<_> = hexes.iter().map(|&h| b.zone_of(h)).collect();
    let zc: Vec<_> = hexes.iter().map(|&h| c.zone_of(h)).collect();
    assert_eq!(za, zb);
    assert_ne!(za, zc);
    for i in -50..50 {
        let (x, z) = (i as f32 * 37.3, i as f32 * -21.9);
        assert_eq!(a.cell_at(x, z), b.cell_at(x, z));
    }
}

#[test]
fn integer_cell_seeds_drop_one_more_below_zero() {
    let grid = Grid::new(1_000, &adventure());
    // r = -2 puts the centre exactly at z = -3 sizes: truncated -3, then 1 less for a negative.
    let centre = Hex::new(1, -2).centre(grid.size);
    assert_eq!(centre[1], -300.0);
    let fx = {
        let q = centre[0] / grid.size[0];
        (q as i32) - i32::from(q < 0.0)
    };
    let expected = (fx as u32)
        .wrapping_mul(0x29DD_B2C5)
        .wrapping_add((-4i32 as u32).wrapping_mul(0x3691_3FED))
        .wrapping_add(1_000);
    assert_eq!(grid.cell_seed(centre), expected);
    // And a positive whole quotient is its own index.
    let up = Hex::new(-1, 2).centre(grid.size);
    assert_eq!(up[1], 300.0);
    let fx = (up[0] / grid.size[0]) as i32 - i32::from(up[0] < 0.0);
    let expected = (fx as u32)
        .wrapping_mul(0x29DD_B2C5)
        .wrapping_add(3u32.wrapping_mul(0x3691_3FED))
        .wrapping_add(1_000);
    assert_eq!(grid.cell_seed(up), expected);
}

#[test]
fn float_cell_seeds_follow_their_own_formula() {
    let mut s = adventure();
    s.cell_seeds = CellSeeds::Float;
    let grid = Grid::new(77, &s);
    let centre = Hex::new(-3, 2).centre(grid.size);
    let part = |v: f32, size: f32| {
        let inverse = 1.0 / size;
        let scaled = (v as i32) as f32 * inverse;
        if inverse * v < 0.0 {
            scaled - 1.0
        } else {
            scaled
        }
    };
    let sum =
        (part(centre[0], 100.0) * 702_395_072.0 + 77.0) + part(centre[1], 100.0) * 915_488_768.0;
    assert_eq!(grid.cell_seed(centre), (sum as i64) as u32);
    assert_ne!(
        grid.cell_seed(centre),
        Grid::new(77, &adventure()).cell_seed(centre)
    );
}

#[test]
fn sites_stay_within_their_jitter_and_their_hex() {
    let layout = ZoneLayout::new(&adventure(), 31);
    let [jx, jz] = layout.jitter();
    assert!((jx - 120.0 * (100.0 / 290.0) * 0.8).abs() < 1e-4);
    assert!((jz - 200.0 * (100.0 / 290.0) * 0.8).abs() < 1e-4);
    for hex in disc(15) {
        let centre = hex.centre(layout.hex_size());
        let site = layout.site(hex);
        assert!((site[0] - centre[0]).abs() <= jx && (site[1] - centre[1]).abs() <= jz);
        assert_eq!(Hex::at(site[0], site[1], layout.hex_size()), hex);
    }
}

#[test]
fn a_position_belongs_to_the_nearest_site() {
    let layout = ZoneLayout::new(&adventure(), 55);
    let mut checked = 0;
    for i in -120..120 {
        for j in -120..120 {
            let (x, z) = (i as f32 * 9.7 + 0.31, j as f32 * 8.9 - 0.17);
            let home = Hex::at(x, z, layout.hex_size());
            let mut near: Vec<(f64, Hex)> = (0..=3)
                .flat_map(|n| home.ring(n))
                .map(|h| (squared_to(layout.site(h), x, z), h))
                .collect();
            near.sort_by(|a, b| a.0.total_cmp(&b.0));
            if near[1].0 - near[0].0 > 1e-2 {
                assert_eq!(layout.cell_at(x, z), near[0].1, "at ({x}, {z})");
                checked += 1;
            }
        }
    }
    assert!(checked > 55_000);
}

#[test]
fn zone_at_reads_the_zone_of_the_cell() {
    let layout = ZoneLayout::new(&adventure(), 8);
    for i in -40..40 {
        let (x, z) = (i as f32 * 41.0, i as f32 * 13.0);
        assert_eq!(layout.zone_at(x, z), layout.zone_of(layout.cell_at(x, z)));
    }
}

/// The client's warped borders: within the warp's reach of the straight ones, wavy, and the
/// outlines of neighbours meeting, so that one outline holds each position.
#[test]
fn warped_borders_stay_near_the_straight_ones_and_leave_no_gap() {
    let layout = ZoneLayout::new(&adventure(), 55);
    let (mut moved, mut near, mut gaps) = (0, 0, 0);
    for i in -200..200 {
        for j in -200..200 {
            let (x, z) = (i as f32 * 2.3 + 0.5, j as f32 * 2.1 + 0.5);
            let straight = layout.cell_at(x, z);
            let warped = layout.warped_cell_at(x, z);
            let distance = layout.border_distance(straight, x, z);
            if warped != straight {
                moved += 1;
                assert!(distance <= 14.2, "({x}, {z}) {distance}");
            }
            if distance <= BORDER_REACH {
                near += 1;
                let home = Hex::at(x, z, layout.hex_size());
                let holders = std::iter::once(home)
                    .chain(home.site_ring(1))
                    .chain(home.site_ring(2))
                    .filter(|&hex| layout.outline(hex).holds(x, z))
                    .count();
                assert!(holders <= 1, "({x}, {z}) held {holders} times");
                gaps += usize::from(holders == 0);
            }
        }
    }
    // Some tenths of the positions near a border change hex, and gaps are hairs.
    assert!(moved * 10 > near && moved * 2 < near, "{moved} of {near}");
    assert!(gaps * 1_000 < near, "{gaps} gaps of {near}");
    // Far from every border, the warp changes nothing.
    assert_eq!(layout.warped_cell_at(0.0, 0.0), layout.cell_at(0.0, 0.0));
    assert_eq!(layout.warped_zone_at(0.0, 0.0), layout.zone_at(0.0, 0.0));
}

/// A scripted source of draws.
struct Script(std::vec::IntoIter<u32>);

impl Draw for Script {
    fn next_u32(&mut self) -> u32 {
        self.0.next().expect("the script has a draw left")
    }
}

#[test]
fn scattered_zones_draw_their_hexes_from_their_rings_without_overlap() {
    let mut zones = vec![
        ZoneRule::new(Placement::Fixed, 2, -1),
        ZoneRule {
            placement: Placement::Scattered,
            a: 3,
            b: 1,
            count: 10,
        },
        ZoneRule {
            placement: Placement::Scattered,
            a: 1,
            b: 2,
            count: 5,
        },
    ];
    let drawn = scatter(&zones, 99);
    let first: Vec<Hex> = drawn
        .iter()
        .filter(|(_, z)| **z == 1)
        .map(|(h, _)| *h)
        .collect();
    let second: Vec<Hex> = drawn
        .iter()
        .filter(|(_, z)| **z == 2)
        .map(|(h, _)| *h)
        .collect();
    assert_eq!(first.len(), 10);
    assert!(second.len() <= 5);
    assert!(
        first
            .iter()
            .all(|h| (1..=3).contains(&h.distance(Hex::ORIGIN)))
    );
    assert!(!drawn.contains_key(&Hex::new(2, -1)));
    assert_eq!(scatter(&zones, 99), drawn);
    // Rings past 50 are not drawn from.
    zones[1] = ZoneRule {
        placement: Placement::Scattered,
        a: 60,
        b: 70,
        count: 3,
    };
    assert!(scatter(&zones, 99).values().all(|&z| z != 1));
}

#[test]
fn a_scattered_hex_found_free_by_the_last_redraw_is_dropped() {
    // Ring 1's six hexes in the map's order; five are taken by fixed zones.
    let cells = Hex::ORIGIN.ring(1);
    let taken: Vec<ZoneRule> = cells[..5]
        .iter()
        .map(|h| ZoneRule::new(Placement::Fixed, h.q, h.r))
        .collect();
    let scattered = ZoneRule {
        placement: Placement::Scattered,
        a: 1,
        b: 1,
        count: 1,
    };
    let mut zones = taken.clone();
    zones.push(scattered);
    let index = zones.len() - 1;
    // Five hexes are taken, so the limit is 5 redraws. The first candidate and five redraws hit
    // taken hexes; the sixth redraw finds the free one, past the limit, and it is dropped.
    let script = |draws: Vec<u32>| move |_| Script(draws.clone().into_iter());
    let late = scatter_with(&zones, script(vec![0, 1, 2, 3, 4, 0, 5, 0]));
    assert!(late.is_empty(), "{late:?}");
    // Found by the fifth redraw, within the limit, it is kept.
    let early = scatter_with(&zones, script(vec![0, 1, 2, 3, 4, 5, 0]));
    assert_eq!(early.get(&cells[5]), Some(&index));
}

#[test]
fn placements_round_trip_their_modes() {
    for mode in -2..6 {
        assert_eq!(Placement::from_mode(mode).mode(), mode);
    }
    assert_eq!(Placement::from_mode(0), Placement::Ring);
    assert_eq!(Placement::from_mode(3), Placement::Scattered);
}
