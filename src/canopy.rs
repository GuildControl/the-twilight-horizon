//! Canopy tree geometry from 4.11.4066, shared by sapling growth and future decoration.
use mod_api::{BlockState, BlockUpdateFlags, Flow, LegacyRandom, LevelWriteHost, RandomSource};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

type Pos = [i32; 3];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Material {
    Log,
    Wood,
    Leaf(u8),
    Firefly(u8),
}

pub(crate) const SIDES: [(&str, Pos); 4] = [
    ("north", [0, 0, -1]),
    ("east", [1, 0, 0]),
    ("south", [0, 0, 1]),
    ("west", [-1, 0, 0]),
];

pub(crate) fn decorate(blocks: &mut BTreeMap<Pos, Material>, random: &mut LegacyRandom) {
    let mut logs: Vec<_> = blocks
        .iter()
        .filter_map(|(point, material)| {
            matches!(material, Material::Log | Material::Wood).then_some(*point)
        })
        .collect();
    logs.sort_by_key(|point| point[1]);
    if logs.is_empty() {
        return;
    }
    for _ in 0..2 {
        let _ = random.next_float();
        let anchor = logs[random.next_int_bound(logs.len() as i32).unwrap() as usize];
        let side = random.next_int_bound(4).unwrap() as usize;
        blocks
            .entry(add(anchor, SIDES[side].1))
            .or_insert(Material::Firefly(side as u8));
    }
}

fn add(a: Pos, b: Pos) -> Pos {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// Same dominant-axis ties and strict error comparison as VoxelBresenhamIterator.
pub(crate) fn line(from: Pos, to: Pos) -> Vec<Pos> {
    let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let abs = d.map(i32::abs);
    let major = if abs[0] >= abs[1] && abs[0] >= abs[2] {
        0
    } else if abs[1] >= abs[2] {
        1
    } else {
        2
    };
    let (a, b) = match major {
        0 => (1, 2),
        1 => (0, 2),
        _ => (1, 0),
    };
    let mut error = [2 * abs[a] - abs[major], 2 * abs[b] - abs[major]];
    let mut p = from;
    let mut points = Vec::new();
    for _ in 0..=abs[major] {
        points.push(p);
        for (i, axis) in [a, b].into_iter().enumerate() {
            if error[i] > 0 {
                p[axis] += if d[axis] < 0 { -1 } else { 1 };
                error[i] -= 2 * abs[major];
            }
            error[i] += 2 * abs[axis];
        }
        p[major] += if d[major] < 0 { -1 } else { 1 };
    }
    points
}

fn leaf_blob(center: Pos, random: &mut LegacyRandom, leaves: &mut BTreeSet<Pos>) {
    let radius = 4.123_105_5f32;
    let vertical = 1.5f32;
    let bias = -0.2f32;
    // The original samples even constant-radius nextInt(1) providers.
    let _ = random.next_int_bound(1);
    let _ = random.next_int_bound(1);
    for x in -4i32..=4 {
        for z in -4i32..=4 {
            for y in -1i32..=1 {
                let accepted = if x == 0 && z == 0 {
                    true
                } else if y == 0 {
                    (x * x + z * z) as f32 <= radius * radius
                } else {
                    (x * x + z * z) as f32 * vertical * vertical
                        + (y as f32 - bias).powi(2) * radius * radius
                        <= radius * radius * vertical * vertical
                };
                if accepted {
                    leaves.insert(add(center, [x, y, z]));
                }
            }
        }
    }
    for _ in 0..24 {
        let yaw = random.next_float() * std::f32::consts::TAU;
        let pitch = random.next_float() * 2.0 - 1.0;
        let unit = (1.0 - pitch * pitch).sqrt();
        // Mth uses a 65536-entry sine table, including float index multiplication.
        let trig = |offset: i32| {
            let index = ((yaw * 10_430.378 + offset as f32) as i32) & 65535;
            (f64::from(index) * std::f64::consts::TAU / 65536.0).sin() as f32
        };
        let dx = unit * trig(16384) * (radius - 1.0);
        let dz = unit * trig(0) * (radius - 1.0);
        let p = add(
            center,
            [
                (dx + ((dx as i32) >> 31) as f32) as i32,
                (pitch * (vertical + 0.25) + bias) as i32,
                (dz + ((dz as i32) >> 31) as f32) as i32,
            ],
        );
        for offset in [[0, 0, 0], [1, 0, 0], [0, 0, 1], [1, 0, 1]] {
            leaves.insert(add(p, offset));
        }
    }
}

pub(crate) fn geometry(random: &mut LegacyRandom) -> (i32, BTreeMap<Pos, Material>) {
    let height = 20 + random.next_int_bound(6).unwrap() + random.next_int_bound(6).unwrap();
    let mut blocks = BTreeMap::new();
    for y in 0..=height {
        blocks.insert([0, y, 0], Material::Log);
    }
    let mut crowns = vec![[0, height, 0]];
    let branches = 3 + random.next_int_bound(2).unwrap();
    let offset = f64::from(random.next_float());
    for branch in 0..branches {
        let src = [0, height - 12 + branch, 0];
        let yaw = (0.3 * f64::from(branch) + offset) * std::f64::consts::TAU;
        let tilt = 0.2 * std::f64::consts::PI;
        // Java Math.round: floor(value + 0.5), including negative halves.
        let round = |v: f64| (v + 0.5).floor() as i32;
        let dest = add(
            src,
            [
                round(yaw.sin() * tilt.sin() * 10.0),
                round(tilt.cos() * 10.0),
                round(yaw.cos() * tilt.sin() * 10.0),
            ],
        );
        for p in line(src, dest)
            .into_iter()
            .chain([[1, 0, 0], [-1, 0, 0], [0, 0, 1], [0, 0, -1]].map(|d| add(dest, d)))
        {
            blocks.insert(p, Material::Wood);
        }
        crowns.push(dest);
    }
    let mut leaves = BTreeSet::new();
    for center in crowns {
        leaf_blob(center, random, &mut leaves);
    }
    // Vanilla TreeFeature's six-neighbour leaf-distance propagation.
    let mut distances = BTreeMap::new();
    let mut queue: VecDeque<_> = blocks.keys().map(|p| (*p, 0u8)).collect();
    while let Some((p, d)) = queue.pop_front() {
        if d == 6 {
            continue;
        }
        for delta in [
            [1, 0, 0],
            [-1, 0, 0],
            [0, 1, 0],
            [0, -1, 0],
            [0, 0, 1],
            [0, 0, -1],
        ] {
            let q = add(p, delta);
            if leaves.contains(&q) && !blocks.contains_key(&q) && !distances.contains_key(&q) {
                distances.insert(q, d + 1);
                queue.push_back((q, d + 1));
            }
        }
    }
    for p in leaves {
        blocks
            .entry(p)
            .or_insert(Material::Leaf(*distances.get(&p).unwrap_or(&7)));
    }
    (height, blocks)
}

pub struct CanopySapling;

/// On 11cd443 the built-in leaf-distance cache can miss native mod wood,
/// even when the authoritative merged tag answers correctly. Keep decay,
/// but calculate distance through the public, current tag service.
pub struct TwilightLeaves;

fn update_leaf_distance(level: &mut dyn LevelWriteHost, pos: Pos, state: BlockState) -> u8 {
    let mut distance = 7u8;
    for delta in [
        [1, 0, 0],
        [-1, 0, 0],
        [0, 1, 0],
        [0, -1, 0],
        [0, 0, 1],
        [0, 0, -1],
    ] {
        let Some(neighbour) = level.block_state(add(pos, delta)) else {
            continue;
        };
        let support = if level
            .block_in_tag(neighbour.block(), "minecraft:prevents_nearby_leaf_decay")
            == Some(true)
        {
            0
        } else {
            level
                .state_property(neighbour, "distance")
                .and_then(|d| d.parse::<u8>().ok())
                .unwrap_or(7)
        };
        distance = distance.min(support.saturating_add(1));
    }
    if level
        .state_property(state, "distance")
        .and_then(|d| d.parse::<u8>().ok())
        != Some(distance)
        && let Some(next) = level.state_with_property(state, "distance", &distance.to_string())
    {
        level.set_block(
            pos,
            next,
            BlockUpdateFlags::CLIENTS | BlockUpdateFlags::NEIGHBORS,
        );
    }
    distance
}

#[mod_api::horizon_part]
impl mod_api::BlockPart for TwilightLeaves {
    fn tick_block(
        &self,
        level: &mut dyn LevelWriteHost,
        event: &mut mod_api::TickBlockEvent,
    ) -> Flow {
        update_leaf_distance(level, [event.pos.x, event.pos.y, event.pos.z], event.state);
        Flow::Cancel
    }

    fn random_tick(
        &self,
        level: &mut dyn LevelWriteHost,
        event: &mut mod_api::RandomTickEvent,
    ) -> Flow {
        let distance =
            update_leaf_distance(level, [event.pos.x, event.pos.y, event.pos.z], event.state);
        if distance < 7 {
            Flow::Cancel
        } else {
            Flow::Continue
        }
    }
}

fn advance(level: &mut dyn LevelWriteHost, pos: Pos, state: BlockState) {
    if level.state_property(state, "stage") == Some("0") {
        if let Some(next) = level.state_with_property(state, "stage", "1") {
            level.set_block(pos, next, BlockUpdateFlags::CLIENTS);
        }
        return;
    }
    let Some(mut random) = level.random() else {
        return;
    };
    let (height, mut blocks) = geometry(&mut random);
    decorate(&mut blocks, &mut random);
    level.set_random(random.clone());
    let replaceable = |level: &dyn mod_api::LevelHost, p| {
        let Some(s) = level.block_state(p) else {
            return false;
        };
        level.block_in_tag(s.block(), "minecraft:replaceable_by_trees") == Some(true)
            || matches!(
                level.state_block(s),
                Some("minecraft:air" | "minecraft:cave_air" | "twilightforest:canopy_sapling")
            )
    };
    // Preflight the complete tree before changing anything: never load chunks or grow a partial trunk.
    if blocks.keys().any(|p| !level.is_loaded(add(pos, *p))) {
        return;
    }
    for y in 0..=height + 1 {
        let radius = if y >= 20 { 5 } else { 0 };
        for x in -radius..=radius {
            for z in -radius..=radius {
                if !replaceable(level, add(pos, [x, y, z])) {
                    return;
                }
            }
        }
    }
    let Some(log) = level.block_state_id("twilightforest:canopy_log[axis=y]") else {
        return;
    };
    let Some(wood) = level.block_state_id("twilightforest:canopy_wood[axis=y]") else {
        return;
    };
    let leaves: Vec<_> = (1..=7)
        .map(|d| {
            level.block_state_id(&format!(
                "twilightforest:canopy_leaves[distance={d},persistent=false,waterlogged=false]"
            ))
        })
        .collect();
    if leaves.iter().any(Option::is_none) {
        return;
    }
    let mut insects = Vec::new();
    for (p, material) in blocks {
        let p = add(pos, p);
        if !replaceable(level, p) {
            continue;
        }
        let state = match material {
            Material::Log => log,
            Material::Wood => wood,
            Material::Leaf(d) => leaves[usize::from(d - 1)].unwrap(),
            Material::Firefly(side) => {
                insects.push((p, side));
                continue;
            }
        };
        level.set_block(
            p,
            state,
            BlockUpdateFlags::CLIENTS | BlockUpdateFlags::NEIGHBORS,
        );
    }
    for (point, side) in insects {
        let (facing, offset) = SIDES[side as usize];
        let anchor = add(point, offset.map(|delta| -delta));
        if !matches!(level.block_state(anchor), Some(state) if state == log || state == wood)
            || !matches!(
                level
                    .block_state(point)
                    .and_then(|state| level.state_block(state)),
                Some("minecraft:air" | "minecraft:cave_air" | "minecraft:void_air")
            )
        {
            continue;
        }
        if let Some(state) =
            level.block_state_id(&format!("twilightforest:firefly[facing={facing}]"))
        {
            level.set_block(
                point,
                state,
                BlockUpdateFlags::CLIENTS | BlockUpdateFlags::NEIGHBORS,
            );
        }
    }
    crate::roots::grow(level, pos, &mut random);
    level.set_random(random);
}

#[mod_api::horizon_part]
impl mod_api::BlockPart for CanopySapling {
    fn is_valid_bonemeal_target(
        &self,
        _: mod_api::LevelSide,
        _: &mut mod_api::IsValidBonemealTargetEvent,
    ) -> Option<bool> {
        Some(true)
    }

    fn is_bonemeal_success(
        &self,
        level: &mut dyn mod_api::LevelRandomHost,
        event: &mut mod_api::IsBonemealSuccessEvent,
    ) {
        if let Some(mut random) = level.random() {
            event.success = random.next_float() < 0.45;
            level.set_random(random);
        }
    }

    fn perform_bonemeal(
        &self,
        level: &mut dyn LevelWriteHost,
        event: &mut mod_api::PerformBonemealEvent,
    ) {
        advance(level, [event.pos.x, event.pos.y, event.pos.z], event.state);
    }

    fn random_tick(
        &self,
        level: &mut dyn LevelWriteHost,
        event: &mut mod_api::RandomTickEvent,
    ) -> Flow {
        let pos = [event.pos.x, event.pos.y, event.pos.z];
        if level.raw_brightness(add(pos, [0, 1, 0]), 0) >= 9 {
            if let Some(mut random) = level.random() {
                let grow = random.next_int_bound(7).unwrap() == 0;
                level.set_random(random);
                if grow {
                    advance(level, pos, event.state);
                }
            }
        }
        Flow::Cancel
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geometry_and_following_random_draw_match_independent_java_oracle() {
        // Standalone java.util.Random reference, using upstream's explicit rotational
        // spheroid fill, Mth sine table and branch iterator; excludes tree decorators.
        for (seed, height, count, expected, next) in [
            (0, 24, 512, 0xbf76126631e79364u64, -1271440420),
            (1, 27, 519, 0x0edda0ec1dd77d0b, -1700877091),
            (42, 25, 627, 0xa7b190c54202d032, 1552504506),
            (482913, 22, 621, 0x3aa74fcbeaf970e1, -478395315),
            (-1, 30, 518, 0x6bdc8ff08e1abebc, 2070242114),
            (i64::MAX, 30, 518, 0x6bdc8ff08e1abebc, 2070242114),
        ] {
            let mut random = LegacyRandom::new(seed);
            let (actual_height, blocks) = geometry(&mut random);
            let mut hash = 0xcbf29ce484222325u64;
            for ([x, y, z], material) in &blocks {
                let kind = match material {
                    Material::Log => 1i32,
                    Material::Wood => 2,
                    Material::Leaf(_) => 3,
                    Material::Firefly(_) => unreachable!(),
                };
                for value in [*x, *y, *z, kind] {
                    for byte in value.to_le_bytes() {
                        hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
                    }
                }
            }
            assert_eq!(
                (actual_height, blocks.len(), hash),
                (height, count, expected),
                "seed {seed}"
            );
            assert_eq!(random.next_int(), next, "random stream after seed {seed}");
        }
    }
    #[test]
    fn branch_line_keeps_endpoints_and_java_tie_breaks() {
        assert_eq!(
            line([0, 0, 0], [4, 2, 0]),
            vec![[0, 0, 0], [1, 0, 0], [2, 1, 0], [3, 1, 0], [4, 2, 0]]
        );
        for p in [[0, 0, 0], [-5, 8, 2], [4, -2, -7]] {
            let path = line([0, 0, 0], p);
            assert_eq!(path.last(), Some(&p));
            assert!(
                path.windows(2)
                    .all(|pair| pair[0].iter().zip(pair[1]).all(|(a, b)| a.abs_diff(b) <= 1))
            );
        }
    }
    #[test]
    fn canopy_has_tall_trunk_branch_wood_and_decaying_foliage() {
        for seed in 0..100 {
            let (height, blocks) = geometry(&mut LegacyRandom::new(seed));
            assert!((20..=30).contains(&height));
            assert_eq!(blocks.get(&[0, 0, 0]), Some(&Material::Log));
            assert!(blocks.values().any(|m| matches!(m, Material::Wood)));
            assert!(
                blocks
                    .values()
                    .filter(|m| matches!(m, Material::Leaf(_)))
                    .count()
                    > 300
            );
            assert!(
                blocks
                    .keys()
                    .all(|p| p[0].abs() <= 12 && p[2].abs() <= 12 && p[1] >= 0 && p[1] <= 33)
            );
        }
    }
}
