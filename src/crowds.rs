//! Large crowds. Every character that moves by itself needs its own copy of its meshes, because they bend
//! with its bones, so only some fit into a scene. The others share copies: characters that look alike and
//! play the same animation are drawn with one of a few copies, each at another place in the animation.

use std::collections::{HashMap, HashSet};

/// How many copies of a look are there at most for one animation.
const MOST_PHASES: usize = 16;

/// The part of the room that shared copies can take.
const SHARED_ROOM: u64 = 2;

/// What characters have to have in common to share a copy.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Kind {
    /// The places of its meshes in the library.
    pub meshes: Vec<usize>,
    /// Tells its cast from others: with other files or not In Place, the same model has other animations.
    pub cast: usize,
    /// The place of the animation in the cast.
    pub clip: usize,
    /// The bits of the number.
    pub speed: u32,
    pub repeats: bool,
    /// What its face does besides that, with the bits of each number.
    pub face: Vec<(String, u32)>,
    pub blinks: bool,
}

/// A character that wants to move.
#[derive(Clone, Debug)]
pub struct Wish {
    /// Nothing if it plays nothing that others could share.
    pub kind: Option<Kind>,
    /// Where in the animation it starts, from 0 to 1.
    pub phase: f32,
    /// What a copy takes.
    pub bytes: u64,
    pub needs: Needs,
}

/// Who gets a copy of their own first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Needs {
    /// Scripts move it, something hangs on it, parts of it swing or it plays only once, which only works
    /// well with its own copy.
    Own,
    Any,
    /// One of the many that a generator places.
    Shared,
}

/// What moves a character.
#[derive(Clone, PartialEq, Debug)]
pub enum Copy {
    Own,
    /// It is drawn like all others with the same kind and phase.
    Shared(Kind, usize, f32),
    /// There is no room, so it stands still.
    None,
}

/// How many phases each kind has, and what all of them take. Every kind gets as many as fit into `most`, and
/// the most common ones come first if not even one each fits.
fn phases<'a>(
    wishes: impl Iterator<Item = &'a Wish>,
    most: u64,
) -> (HashMap<&'a Kind, usize>, u64, bool) {
    // How many want each kind, in the order of the first of them.
    let mut kinds: Vec<(&Kind, usize, u64)> = Vec::new();
    let mut known = HashMap::new();
    for wish in wishes {
        let Some(kind) = &wish.kind else { continue };
        let at = *known.entry(kind).or_insert(kinds.len());
        if at == kinds.len() {
            kinds.push((kind, 0, wish.bytes));
        }
        kinds[at].1 += 1;
    }
    kinds.sort_by_key(|(_, count, _)| std::cmp::Reverse(*count));
    let needed = |phases: usize| -> u64 {
        let bytes = kinds
            .iter()
            .map(|(_, count, bytes)| phases.min(*count) as u64 * bytes);
        bytes.sum()
    };
    let phases = (1..=MOST_PHASES)
        .rev()
        .find(|phases| needed(*phases) <= most);
    let phases = phases.unwrap_or(1);
    let mut taken = 0;
    let mut shared = HashMap::new();
    for (kind, count, bytes) in &kinds {
        let phases = phases.min(*count);
        let more = taken + phases as u64 * bytes;
        if more <= most {
            taken = more;
            shared.insert(*kind, phases);
        }
    }
    let all_fit = shared.len() == kinds.len();
    (shared, taken, all_fit)
}

/// Decides for each character what moves it, within `room`. If all fit, each that can have its own copy has
/// one.
pub fn share(wishes: &[Wish], room: u64) -> Vec<Copy> {
    let own = wishes.iter().filter(|wish| wish.needs != Needs::Shared);
    let own: u64 = own.map(|wish| wish.bytes).sum();
    let always = wishes.iter().filter(|wish| wish.needs == Needs::Shared);
    let enough = room.checked_sub(own).map(|left| phases(always, left));
    let (shared, taken, _) = match enough {
        Some(found) if found.2 => found,
        _ => phases(wishes.iter(), room / SHARED_ROOM),
    };
    let mut room = room - taken;
    let mut copies = vec![Copy::None; wishes.len()];
    let mut order: Vec<usize> = (0..wishes.len()).collect();
    order.sort_by_key(|&index| wishes[index].needs);
    for index in order {
        let wish = &wishes[index];
        if wish.needs != Needs::Shared && wish.bytes <= room {
            room -= wish.bytes;
            copies[index] = Copy::Own;
        } else if let Some(kind) = &wish.kind
            && let Some(&phases) = shared.get(kind)
        {
            let wanted = wish.phase.clamp(0.0, 1.0);
            let (nearest, phase) = match (phases, kind.repeats) {
                // The first of them decides.
                (1, _) => (0, wanted),
                // The end of one that repeats is its start.
                (_, true) => {
                    let nearest = (wanted * phases as f32).round() as usize % phases;
                    (nearest, nearest as f32 / phases as f32)
                }
                (_, false) => {
                    let last = (phases - 1) as f32;
                    let nearest = (wanted * last).round();
                    (nearest as usize, nearest / last)
                }
            };
            copies[index] = Copy::Shared(kind.clone(), nearest, phase);
        }
    }
    copies
}

/// What all copies take together.
pub fn taken(wishes: &[Wish], copies: &[Copy]) -> u64 {
    let mut shared = HashSet::new();
    let taken = wishes.iter().zip(copies).filter(|(_, copy)| match copy {
        Copy::Own => true,
        Copy::Shared(kind, nearest, _) => shared.insert((kind, *nearest)),
        Copy::None => false,
    });
    taken.map(|(wish, _)| wish.bytes).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wish(clip: usize, phase: f32, needs: Needs) -> Wish {
        let kind = Kind {
            meshes: vec![0],
            cast: 0,
            clip,
            speed: 1.0_f32.to_bits(),
            repeats: true,
            face: Vec::new(),
            blinks: true,
        };
        Wish {
            kind: Some(kind),
            phase,
            bytes: 10,
            needs,
        }
    }

    fn count(copies: &[Copy], wanted: fn(&Copy) -> bool) -> usize {
        copies.iter().filter(|copy| wanted(copy)).count()
    }

    #[test]
    fn a_few_characters_move_by_themselves() {
        let wishes = vec![wish(0, 0.3, Needs::Any); 10];
        assert_eq!(share(&wishes, 100), vec![Copy::Own; 10]);
    }

    #[test]
    fn nobody_in_a_crowd_stands_still() {
        let wishes: Vec<_> = (0..1000)
            .map(|index| wish(index % 3, index as f32 / 1000.0, Needs::Any))
            .collect();
        for room in [60, 200, 1000, 5000] {
            let copies = share(&wishes, room);
            assert_eq!(count(&copies, |copy| *copy == Copy::None), 0, "{room}");
            assert!(taken(&wishes, &copies) <= room, "{room}");
        }
        // With room for it, those next to each other don't move as one.
        let copies = share(&wishes, 1000);
        assert!(count(&copies, |copy| *copy == Copy::Own) >= 50);
        for (wish, copy) in wishes.iter().zip(&copies) {
            if let Copy::Shared(_, _, phase) = copy {
                let off = (wish.phase - phase).abs();
                assert!(off.min(1.0 - off) <= 0.5 / 16.0 + 1e-4, "{off}");
            }
        }
    }

    #[test]
    fn those_that_scripts_move_come_first() {
        let mut wishes = vec![wish(0, 0.0, Needs::Any); 50];
        wishes.push(wish(0, 0.0, Needs::Own));
        let copies = share(&wishes, 100);
        assert_eq!(copies[50], Copy::Own);
        assert!(count(&copies, |copy| *copy == Copy::Own) < 50);
    }

    #[test]
    fn what_a_generator_places_always_shares() {
        let mut wishes = vec![wish(0, 0.5, Needs::Shared); 5];
        wishes.push(wish(1, 0.0, Needs::Any));
        let copies = share(&wishes, 1000);
        assert_eq!(copies[5], Copy::Own);
        assert_eq!(count(&copies, |copy| matches!(copy, Copy::Shared(..))), 5);
    }

    #[test]
    fn without_any_room_they_stand_still() {
        let mut wishes = vec![wish(0, 0.5, Needs::Any); 5];
        assert_eq!(share(&wishes, 5), vec![Copy::None; 5]);
        // One that plays nothing has nothing to share.
        wishes[0].kind = None;
        assert_eq!(share(&wishes, 40)[0], Copy::Own);
        assert_eq!(share(&wishes, 0)[0], Copy::None);
    }

    #[test]
    fn what_a_generator_places_takes_nothing_from_those_that_fit() {
        let mut wishes: Vec<_> = (0..90)
            .map(|index| wish(index % 10, 0.0, Needs::Own))
            .collect();
        wishes.push(wish(20, 0.0, Needs::Shared));
        let copies = share(&wishes, 1000);
        assert_eq!(copies[..90], vec![Copy::Own; 90]);
        assert!(matches!(copies[90], Copy::Shared(..)));
    }

    #[test]
    fn one_that_plays_once_stays_at_its_end() {
        let mut one = wish(0, 1.0, Needs::Shared);
        one.kind.as_mut().unwrap().repeats = false;
        for count in [1, 4, 40] {
            let copies = share(&vec![one.clone(); count], 1000);
            let Copy::Shared(_, _, phase) = copies[0] else {
                panic!("it shares");
            };
            assert_eq!(phase, 1.0);
        }
    }
}
