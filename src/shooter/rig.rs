//! Which pose of the character is shown. Each pose is a mesh of its own, as the engine has no
//! skinning.

use std::error::Error;

use glam::{Mat4, Vec2, Vec3};

/// How the character goes.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Gait {
    Walk,
    Run,
    Back,
    Left,
    Right,
}

impl Gait {
    /// From what is asked for, to the right and ahead.
    pub fn of(walk: Vec2, run: bool) -> Self {
        if walk.y < 0.0 {
            Self::Back
        } else if walk.y == 0.0 && walk.x < 0.0 {
            Self::Left
        } else if walk.y == 0.0 && walk.x > 0.0 {
            Self::Right
        } else if run {
            Self::Run
        } else {
            Self::Walk
        }
    }
}

/// Poses that follow each other.
#[derive(Clone, Copy)]
struct Clip {
    start: usize,
    count: usize,
    seconds: f32,
    /// How far one round takes the character.
    stride: f32,
}

impl Clip {
    /// The pose this far into the clip, where 1 is its end.
    fn at(&self, share: f32) -> usize {
        self.start + ((share.max(0.0) * self.count as f32) as usize).min(self.count - 1)
    }
}

/// What the character is doing.
pub struct Pose {
    /// How long ago it was shot down.
    pub dead: Option<f32>,
    pub gait: Option<Gait>,
    pub walked: f32,
    /// How much of reloading is done.
    pub reloaded: Option<f32>,
    pub time: f32,
}

pub struct Rig {
    /// Where the built-in character holds the pistol, from between its feet.
    pub grip: Vec3,
    /// Where the pistol is in each pose, for a character that says so.
    hands: Vec<Mat4>,
    idle: Option<Clip>,
    walk: Clip,
    run: Option<Clip>,
    back: Option<Clip>,
    left: Option<Clip>,
    right: Option<Clip>,
    reload: Option<Clip>,
    death: Option<Clip>,
}

impl Default for Rig {
    /// The character of docs/hero.py: one pose for standing, then 16 for walking.
    fn default() -> Self {
        Self {
            grip: Vec3::new(0.0, 1.4, 0.45),
            hands: Vec::new(),
            idle: None,
            walk: Clip {
                start: 1,
                count: 16,
                seconds: 1.0,
                stride: 1.5,
            },
            run: None,
            back: None,
            left: None,
            right: None,
            reload: None,
            death: None,
        }
    }
}

impl Rig {
    /// From level.json.
    pub fn read(level: &serde_json::Value) -> Result<Self, Box<dyn Error>> {
        let rig = &level["rig"];
        if rig.is_null() {
            return Ok(Self {
                grip: serde_json::from_value(level["grip"].clone())?,
                ..Self::default()
            });
        }
        let clip = |name: &str| {
            let clip = &rig["clips"][name];
            let whole = |key: &str| clip[key].as_u64().map(|n| n as usize);
            let number = |key: &str| clip[key].as_f64().map(|n| n as f32);
            Some(Clip {
                start: whole("start")?,
                count: whole("count").filter(|&count| count > 0)?,
                seconds: number("seconds")?.max(0.1),
                stride: number("stride")?.max(0.3),
            })
        };
        let hands: Vec<[f32; 16]> = serde_json::from_value(rig["hands"].clone())?;
        Ok(Self {
            hands: hands.iter().map(Mat4::from_cols_array).collect(),
            idle: clip("idle"),
            walk: clip("walk").ok_or("level.json has no walk for the character")?,
            run: clip("run"),
            back: clip("back"),
            left: clip("left"),
            right: clip("right"),
            reload: clip("reload"),
            death: clip("death"),
            ..Self::default()
        })
    }

    pub fn hand(&self, pose: usize) -> Option<Mat4> {
        self.hands.get(pose).copied()
    }

    pub fn shown(&self, pose: &Pose) -> usize {
        if let (Some(since), Some(death)) = (pose.dead, self.death) {
            return death.at(since / death.seconds);
        }
        if let Some(gait) = pose.gait {
            let clip = match gait {
                Gait::Walk => None,
                Gait::Run => self.run,
                Gait::Back => self.back,
                Gait::Left => self.left,
                Gait::Right => self.right,
            }
            .unwrap_or(self.walk);
            return clip.at((pose.walked / clip.stride).fract());
        }
        if let (Some(done), Some(reload)) = (pose.reloaded, self.reload) {
            return reload.at(done);
        }
        self.idle
            .map_or(0, |idle| idle.at((pose.time / idle.seconds).fract()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pose_follows_what_the_character_does() {
        let level = serde_json::json!({"rig": {"hands": [], "clips": {
            "walk": {"start": 2, "count": 4, "seconds": 1.0, "stride": 2.0},
            "death": {"start": 6, "count": 3, "seconds": 1.0, "stride": 0.0},
        }}});
        let rig = Rig::read(&level).unwrap();
        let mut pose = Pose {
            dead: None,
            gait: None,
            walked: 3.0,
            reloaded: Some(0.5),
            time: 0.0,
        };
        assert_eq!(rig.shown(&pose), 0);
        // Without a run of its own, it walks.
        pose.gait = Some(Gait::Run);
        assert_eq!(rig.shown(&pose), 4);
        pose.dead = Some(9.0);
        assert_eq!(rig.shown(&pose), 8);
    }
}
