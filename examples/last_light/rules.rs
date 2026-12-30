//! The rules of Last Light: plain functions that know nothing about the engine.
//!
//! Each one has a contract. `requires` says what has to be true before it is called, and `ensures`
//! what is true afterwards. Kani proves them for every value there is within the limits below, not
//! only for the examples in a test:
//!
//! ```sh
//! kani examples/last_light/rules.rs -Z function-contracts --target-dir target/kani
//! ```
//!
//! It takes a few minutes. Only Kani reads the contracts. The game is built without them.

/// How much light is left. It is always from 0 to `FULL`.
#[derive(Clone, Copy, PartialEq, Debug)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub struct Light(f32);

impl Light {
    pub const FULL: Self = Self(100.0);

    pub fn left(self) -> f32 {
        self.0
    }

    pub fn is_out(self) -> bool {
        self.0 <= 0.0
    }

    pub fn is_valid(self) -> bool {
        (0.0..=Self::FULL.0).contains(&self.0)
    }

    /// Burns some of it. Less than nothing counts as nothing, here and below, because the amounts
    /// come from a file that anyone can change.
    #[cfg_attr(kani, kani::requires(self.is_valid()))]
    #[cfg_attr(kani, kani::ensures(|now: &Self| now.is_valid() && now.0 <= self.0))]
    pub fn burn(self, amount: f32) -> Self {
        Self((self.0 - amount.max(0.0)).max(0.0))
    }

    /// Adds some, but never more than fits.
    #[cfg_attr(kani, kani::requires(self.is_valid()))]
    #[cfg_attr(kani, kani::ensures(|now: &Self| now.is_valid() && now.0 >= self.0))]
    pub fn feed(self, amount: f32) -> Self {
        Self((self.0 + amount.max(0.0)).min(Self::FULL.0))
    }

    /// Pays for a flare. Nothing if there isn't enough, so a flare never puts the light out.
    #[cfg_attr(kani, kani::requires(self.is_valid()))]
    #[cfg_attr(kani, kani::ensures(|now: &Option<Self>| {
        now.is_none_or(|now| now.is_valid() && !now.is_out())
    }))]
    pub fn flare(self, cost: f32) -> Option<Self> {
        let cost = cost.max(0.0);
        (self.0 > cost).then_some(Self(self.0 - cost))
    }
}

/// How many embers were found, of how many.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub struct Embers {
    found: u32,
    all: u32,
}

impl Embers {
    pub fn new(all: u32) -> Self {
        Self { found: 0, all }
    }

    pub fn found(self) -> u32 {
        self.found
    }

    pub fn all(self) -> u32 {
        self.all
    }

    pub fn is_valid(self) -> bool {
        self.found <= self.all
    }

    #[cfg_attr(kani, kani::requires(self.is_valid()))]
    #[cfg_attr(kani, kani::ensures(|now: &Self| now.is_valid() && now.all == self.all))]
    pub fn find(self) -> Self {
        let more = u32::from(self.found < self.all);
        Self {
            found: self.found + more,
            ..self
        }
    }

    /// The gate opens with the last ember, and not before.
    #[cfg_attr(kani, kani::requires(self.is_valid()))]
    #[cfg_attr(kani, kani::ensures(|open: &bool| *open == (self.found == self.all)))]
    pub fn open_the_gate(self) -> bool {
        self.found >= self.all
    }
}

/// Where the middle of the player can't be, seen from above: x, and z.
#[derive(Clone, Copy, PartialEq, Debug)]
#[cfg_attr(kani, derive(kani::Arbitrary))]
pub struct Block {
    pub from: [f32; 2],
    pub to: [f32; 2],
}

impl Block {
    fn holds(&self, at: [f32; 2]) -> bool {
        (self.from[0] < at[0] && at[0] < self.to[0]) && (self.from[1] < at[1] && at[1] < self.to[1])
    }
}

/// The longest step along x or z, in meters. Blocks are thicker, so nothing gets to the other side.
pub const LONGEST_STEP: f32 = 0.5;

pub fn is_free(at: [f32; 2], blocks: &[Block]) -> bool {
    !blocks.iter().any(|block| block.holds(at))
}

/// Goes a step, first along x and then along z. A block stops only the part that leads into it, so
/// that one slides along walls.
#[cfg_attr(kani, kani::requires(proofs::is_near(from) && proofs::is_near(way)))]
#[cfg_attr(kani, kani::requires(is_free(from, blocks)))]
#[cfg_attr(kani, kani::ensures(|at: &[f32; 2]| is_free(*at, blocks)))]
pub fn step(from: [f32; 2], way: [f32; 2], blocks: &[Block]) -> [f32; 2] {
    let mut at = from;
    for axis in 0..2 {
        let mut next = at;
        next[axis] += way[axis].clamp(-LONGEST_STEP, LONGEST_STEP);
        if is_free(next, blocks) {
            at = next;
        }
    }
    at
}

#[cfg(kani)]
mod proofs {
    use super::*;

    /// Within a kilometer of the middle, where a level is.
    pub fn is_near(at: [f32; 2]) -> bool {
        at.iter().all(|part| part.abs() <= 1000.0)
    }

    #[kani::proof_for_contract(Light::burn)]
    fn burning_stays_within_the_limits() {
        let light: Light = kani::any();
        light.burn(kani::any());
    }

    #[kani::proof_for_contract(Light::feed)]
    fn feeding_stays_within_the_limits() {
        let light: Light = kani::any();
        light.feed(kani::any());
    }

    #[kani::proof_for_contract(Light::flare)]
    fn a_flare_never_puts_the_light_out() {
        let light: Light = kani::any();
        light.flare(kani::any());
    }

    #[kani::proof_for_contract(Embers::find)]
    fn no_more_embers_are_found_than_there_are() {
        let embers: Embers = kani::any();
        embers.find();
    }

    #[kani::proof_for_contract(Embers::open_the_gate)]
    fn the_gate_needs_every_ember() {
        let embers: Embers = kani::any();
        embers.open_the_gate();
    }

    /// With two blocks anywhere, of any size.
    #[kani::proof_for_contract(step)]
    #[kani::unwind(3)]
    fn a_step_never_ends_in_a_wall() {
        let blocks: [Block; 2] = kani::any();
        step(kani::any(), kani::any(), &blocks);
    }

    /// With one block that is at least 1 m thick, anywhere. `axis` is the one it is thick along, and
    /// the player starts on one side of it.
    fn cannot_jump(axis: usize, starts_before: bool) {
        let other = 1 - axis;
        let block: Block = kani::any();
        kani::assume(is_near(block.from) && is_near(block.to));
        kani::assume(block.to[axis] - block.from[axis] >= 1.0);
        let from: [f32; 2] = kani::any();
        let way: [f32; 2] = kani::any();
        kani::assume(is_near(from) && is_near(way));
        let is_before = |at: [f32; 2]| at[axis] <= block.from[axis];
        let is_behind = |at: [f32; 2]| at[axis] >= block.to[axis];
        let is_between =
            |at: [f32; 2]| block.from[other] < at[other] && at[other] < block.to[other];
        kani::assume(is_between(from));
        kani::assume(if starts_before {
            is_before(from)
        } else {
            is_behind(from)
        });
        let at = step(from, way, &[block]);
        // Around its end is a fair way to the other side.
        if is_between(at) {
            assert!(if starts_before {
                is_before(at)
            } else {
                is_behind(at)
            });
        }
    }

    #[kani::proof]
    #[kani::unwind(3)]
    fn a_step_never_jumps_right() {
        cannot_jump(0, true);
    }

    #[kani::proof]
    #[kani::unwind(3)]
    fn a_step_never_jumps_left() {
        cannot_jump(0, false);
    }

    #[kani::proof]
    #[kani::unwind(3)]
    fn a_step_never_jumps_down() {
        cannot_jump(1, true);
    }

    #[kani::proof]
    #[kani::unwind(3)]
    fn a_step_never_jumps_up() {
        cannot_jump(1, false);
    }
}
