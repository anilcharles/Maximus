use std::collections::{HashMap, VecDeque};

use super::*;

const FRAME: f32 = 1.0 / 60.0;

fn started() -> Game {
    let mut game = last_light(LEVEL);
    press_enter(&mut game);
    game
}

fn press_enter(game: &mut Game) {
    game.hold(Key::Enter);
    game.advance(FRAME);
    game.advance(FRAME);
    game.release(Key::Enter);
}

fn exit(game: &mut Game) -> Vec3 {
    let world = game.world();
    let mut all = world.query::<(&Name, &Transform)>();
    let mut exits = all.iter(world).filter(|(name, _)| is(name, "Exit"));
    exits.next().unwrap().1.position
}

fn has_text(game: &mut Game, text: &str) -> bool {
    game.all::<Text>().iter().any(|shown| shown.text == text)
}

fn player(game: &mut Game) -> Option<Vec3> {
    let world = game.world();
    let mut players = world.query_filtered::<&Transform, With<Player>>();
    players.iter(world).next().map(|at| at.position)
}

/// The shortest way in steps of half a meter, without walking close to walls.
fn way(from: Vec3, to: Vec3, blocks: &[Block]) -> Vec<Vec3> {
    let cell = |at: Vec3| ((at.x * 2.0).round() as i32, (at.z * 2.0).round() as i32);
    let place = |(x, z): (i32, i32)| vec3(x as f32 / 2.0, 0.4, z as f32 / 2.0);
    let (first, last) = (cell(from), cell(to));
    let mut before = HashMap::from([(first, first)]);
    let mut next = VecDeque::from([first]);
    while let Some(now) = next.pop_front() {
        if now == last {
            let mut cells = vec![now];
            while before[cells.last().unwrap()] != *cells.last().unwrap() {
                cells.push(before[cells.last().unwrap()]);
            }
            return cells.into_iter().rev().map(place).collect();
        }
        for (x, z) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            let to = (now.0 + x, now.1 + z);
            let at = place(to);
            let is_near = at.x.abs() < 20.0 && at.z.abs() < 20.0;
            if is_near && rules::is_free([at.x, at.z], blocks) && !before.contains_key(&to) {
                before.insert(to, now);
                next.push_back(to);
            }
        }
    }
    panic!("there is no way from {from} to {to}");
}

fn blocks_of(game: &mut Game) -> Vec<Block> {
    let world = game.world();
    let mut objects = world.query_filtered::<(&Name, &Transform), Seen>();
    blocks(&objects.query(world))
}

/// Walks to a place with the keys of a player, and throws a flare when a shade comes close. Returns
/// false if the try is over.
fn walk_to(game: &mut Game, to: Vec3) -> bool {
    const KEYS: [Key; 4] = [Key::D, Key::A, Key::S, Key::W];
    let blocks = blocks_of(game);
    let Some(from) = player(game) else {
        return false;
    };
    for place in way(from, to, &blocks) {
        for _ in 0..120 {
            let Some(at) = player(game) else {
                return false;
            };
            let left = place - at;
            if left.with_y(0.0).length() < 0.1 {
                break;
            }
            let wanted = [left.x, -left.x, left.z, -left.z];
            for (key, wanted) in KEYS.into_iter().zip(wanted) {
                match wanted > 0.05 {
                    true => game.hold(key),
                    false => game.release(key),
                }
            }
            let world = game.world();
            let mut shades = world.query::<(&Transform, &Shade)>();
            let is_close = |(shade, state): (&Transform, &Shade)| {
                state.afraid == 0.0 && shade.position.distance(at) < 1.6
            };
            match shades.iter(world).any(is_close) {
                true => game.hold(Key::Space),
                false => game.release(Key::Space),
            }
            game.advance(FRAME);
        }
    }
    KEYS.into_iter().for_each(|key| game.release(key));
    true
}

fn embers(game: &mut Game) -> Vec<Vec3> {
    let world = game.world();
    let mut embers = world.query_filtered::<&Transform, With<Ember>>();
    embers.iter(world).map(|at| at.position).collect()
}

/// Finds the closest ember again and again, and then leaves.
fn play_well(game: &mut Game) {
    let mut left = embers(game);
    while !left.is_empty() {
        let at = player(game).expect("the light went out");
        let blocks = blocks_of(game);
        left.sort_by_key(|ember| way(at, *ember, &blocks).len());
        assert!(walk_to(game, left[0]), "the light went out");
        left = embers(game);
    }
    for _ in 0..120 {
        game.advance(FRAME);
    }
    let exit = exit(game);
    walk_to(game, exit);
    game.advance(FRAME);
    game.advance(FRAME);
}

#[test]
fn the_maze_can_be_won_and_played_again() {
    let mut game = started();
    play_well(&mut game);
    assert!(has_text(&mut game, "You got out"));
    press_enter(&mut game);
    assert!(has_text(&mut game, "Light 100    Embers 0 of 5"));
    play_well(&mut game);
    assert!(has_text(&mut game, "You got out"));
}

#[test]
fn standing_still_loses() {
    let mut game = started();
    for _ in 0..60 * 60 {
        game.advance(FRAME);
    }
    assert!(has_text(&mut game, "Your light went out"));
}

#[test]
fn the_gate_is_closed_until_every_ember_is_found() {
    let mut game = started();
    let exit = exit(&mut game);
    let outside = [exit.x - 1.0, exit.z];
    assert!(!rules::is_free(
        [outside[0] - 1.0, exit.z],
        &blocks_of(&mut game)
    ));
    let all = embers(&mut game).len() as u32;
    let mut found = Embers::new(all);
    for _ in 0..all {
        found = found.find();
    }
    game.world().resource_mut::<Found>().0 = found;
    for _ in 0..120 {
        game.advance(FRAME);
    }
    assert!(rules::is_free(
        [outside[0] - 1.0, exit.z],
        &blocks_of(&mut game)
    ));
}

/// The rule for walls is checked after every frame, by `check_rules`.
#[test]
fn walls_stop_the_player_also_when_frames_are_slow() {
    for seconds in [FRAME, 0.05, 0.4] {
        let mut game = started();
        for keys in [[Key::W, Key::A], [Key::S, Key::D], [Key::W, Key::D]] {
            keys.into_iter().for_each(|key| game.hold(key));
            for _ in 0..(3.0 / seconds) as u32 {
                game.advance(seconds);
            }
            keys.into_iter().for_each(|key| game.release(key));
        }
    }
}

#[test]
fn a_flare_costs_light_and_scares_shades() {
    let mut game = started();
    let at = player(&mut game).unwrap();
    let world = game.world();
    let mut shades = world.query::<(&mut Transform, &mut Shade)>();
    let (mut shade, _) = shades.iter_mut(world).next().unwrap();
    shade.position = at + Vec3::X * 3.0;
    game.hold(Key::Space);
    game.advance(FRAME);
    let light = game.world().query::<&Carries>().single(game.world());
    assert!(light.unwrap().0.left() < 89.0);
    for _ in 0..60 {
        game.advance(FRAME);
    }
    let world = game.world();
    let mut shades = world.query::<(&Transform, &Shade)>();
    let far = |(shade, _): (&Transform, &Shade)| shade.position.distance(at) > 4.0;
    assert!(shades.iter(world).all(far));
}

/// The way it is saved by the editor, while the game runs.
#[test]
fn a_changed_level_is_used_for_the_next_try() {
    let file = std::env::temp_dir().join(format!("last-light-{}.json", std::process::id()));
    let level = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(LEVEL);
    let level = std::fs::read_to_string(level).unwrap();
    std::fs::write(&file, &level).unwrap();
    let mut game = last_light(file.to_str().unwrap());
    press_enter(&mut game);
    assert_eq!(embers(&mut game).len(), 5);
    let ember =
        r#"{"name": "Ember 6", "shape": "sphere", "position": [0, 0.6, 0]}, {"name": "Wall 1""#;
    let changed = level.replacen(r#"{"name": "Wall 1""#, ember, 1);
    std::fs::write(&file, changed).unwrap();
    game.reload_files();
    std::fs::remove_file(&file).unwrap();
    for _ in 0..60 * 60 {
        game.advance(FRAME);
    }
    assert!(has_text(&mut game, "Your light went out"));
    press_enter(&mut game);
    assert_eq!(embers(&mut game).len(), 6);
    // Only what the game made is seen, not the markers.
    let world = game.world();
    let mut seen = world.query_filtered::<&Name, With<Model>>();
    let is_marker = |name| MARKERS.iter().any(|kind| is(name, kind));
    assert!(!seen.iter(world).any(is_marker));
}

#[test]
fn a_wrong_number_in_the_file_breaks_no_rule() {
    for amount in [-5.0, f32::INFINITY, f32::NAN] {
        assert!(Light::FULL.burn(amount).is_valid());
        assert!(Light::FULL.burn(50.0).feed(amount).is_valid());
        assert!(Light::FULL.flare(amount).is_none_or(Light::is_valid));
    }
}
