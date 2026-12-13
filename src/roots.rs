//! TreeRootsDecorator (canopy's length 5, penetrability 1, no exposed provider).
use mod_api::{
    BlockState, BlockUpdateFlags, LegacyRandom, LevelHost, LevelWriteHost, RandomSource,
};

type Pos = [i32; 3];
const SIDES: [Pos; 6] = [
    [1, 0, 0],
    [-1, 0, 0],
    [0, 1, 0],
    [0, -1, 0],
    [0, 0, 1],
    [0, 0, -1],
];
fn add(a: Pos, b: Pos) -> Pos {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub(crate) fn paths(random: &mut LegacyRandom) -> Vec<Vec<Pos>> {
    let count = 3 + random.next_int_bound(2).unwrap();
    let offset = f64::from(random.next_float());
    (0..count)
        .map(|branch| {
            let yaw = (0.3 * f64::from(branch) + offset) * std::f64::consts::TAU;
            let tilt = 0.8 * std::f64::consts::PI;
            let round = |value: f64| (value + 0.5).floor() as i32;
            let dest = [
                round(yaw.sin() * tilt.sin() * 5.0),
                -branch - 2 + round(tilt.cos() * 5.0),
                round(yaw.cos() * tilt.sin() * 5.0),
            ];
            crate::canopy::line([0, -1, 0], dest)
        })
        .collect()
}

fn tagged(level: &dyn LevelHost, state: BlockState, tag: &str) -> bool {
    level.block_in_tag(state.block(), tag) == Some(true)
}

fn soft(level: &dyn LevelHost, state: BlockState) -> bool {
    matches!(
        level.state_block(state),
        Some("minecraft:air" | "minecraft:cave_air" | "minecraft:void_air")
    ) || tagged(level, state, "minecraft:replaceable")
}

pub(crate) fn grow(level: &mut dyn LevelWriteHost, origin: Pos, random: &mut LegacyRandom) {
    let (Some(root), Some(live)) = (
        level.block_state_id("twilightforest:root"),
        level.block_state_id("twilightforest:liveroot_block"),
    ) else {
        return;
    };
    for path in paths(random) {
        for relative in path {
            let pos = add(origin, relative);
            if !level.is_loaded(pos) {
                break;
            }
            let Some(state) = level.block_state(pos) else {
                break;
            };
            if tagged(level, state, "twilightforest:tree_roots_skip") {
                continue;
            }
            let valid = if soft(level, state) {
                SIDES.iter().any(|offset| {
                    let p = add(pos, *offset);
                    level.is_loaded(p) && level.block_state(p).is_some_and(|s| !soft(level, s))
                })
            } else {
                tagged(level, state, "twilightforest:worldgen_replaceables")
                    && !tagged(level, state, "minecraft:features_cannot_replace")
            };
            if !valid {
                break;
            }
            let state = if random.next_int_bound(7).unwrap() == 6 {
                live
            } else {
                root
            };
            level.set_block(
                pos,
                state,
                BlockUpdateFlags::CLIENTS | BlockUpdateFlags::NEIGHBORS,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn root_strands_start_below_tree_and_stay_within_length_bounds() {
        for seed in 0..100 {
            let roots = paths(&mut LegacyRandom::new(seed));
            assert!((3..=4).contains(&roots.len()));
            for path in roots {
                assert_eq!(path.first(), Some(&[0, -1, 0]));
                assert!(
                    path.iter()
                        .all(|[x, y, z]| x.abs() <= 3 && z.abs() <= 3 && (-9..=-1).contains(y))
                );
                assert!(path.windows(2).all(|p| p[1][1] <= p[0][1]));
            }
        }
    }
}
