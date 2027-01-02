//! Measures how many milliseconds each technique adds to a frame of the open scene, by switching one
//! after the other while the scene is shown. Only that says something about the many that have no
//! pass of their own, such as contact shadows and culling, and about those that are off.

use std::time::{Duration, Instant};

use crate::settings::{Settings, TECHNIQUES};

/// How much longer the graphics card works on a frame with each technique than without it, in
/// seconds. Below zero, it saves time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Gains(Vec<(&'static str, f32)>);

impl Gains {
    pub fn of(&self, name: &str) -> Option<f32> {
        let known = self.0.iter().find(|(known, _)| *known == name);
        known.map(|(_, time)| *time)
    }
}

/// These change the light that is gathered over many frames, so it takes longer until frames take as
/// long as they will. They come last.
/// Parts of the scene load while the last two are used.
const SLOW: [&str; 8] = [
    "sun",
    "lights",
    "sky",
    "gi",
    "demandprobes",
    "simpleleaves",
    "streaming",
    "virtualtexturing",
];
/// Without these, a huge scene can take a minute for one frame. Switching the others on there can need
/// more memory than there is.
const RISKY_OFF: [&str; 2] = ["culling", "lod"];
const RISKY_ON: [&str; 7] = [
    "gi",
    "simpleleaves",
    "virtualizedgeometry",
    "hierarchicalinstancing",
    "streaming",
    "virtualtexturing",
    "manylights",
];
const HUGE: usize = 1_000_000_000;

/// How long frames get to settle after a switch, and how many times are left out then, because they
/// can be from before it.
const SETTLES: Duration = Duration::from_millis(250);
const SETTLES_SLOWLY: Duration = Duration::from_millis(1200);
const LEFT_OUT: usize = 3;
/// How many times count, or fewer if that takes too long.
const TIMES: usize = 7;
const LONGEST: Duration = Duration::from_secs(3);
/// A technique that isn't ready by then, such as voxels of very many trees, gets no number.
const LOADS: Duration = Duration::from_secs(40);
/// What Resolution is with Upscaling, if it is 100% without.
const SMALLER: u32 = 67;
/// Without any time for so long, there won't be one.
const GIVES_UP: Duration = Duration::from_secs(90);

/// One technique after the other, and the usual settings before and after each.
pub struct Measuring {
    usual: Settings,
    names: Vec<&'static str>,
    /// Even ones are the usual settings, odd ones have a technique switched.
    step: usize,
    since: Option<Instant>,
    /// Since when the technique gets ready.
    loads_since: Option<Instant>,
    left_out: usize,
    times: Vec<f32>,
    /// The result of each step.
    known: Vec<f32>,
}

/// If a technique can be measured in a scene with so many triangles.
pub fn can_measure(name: &str, settings: Settings, triangles: usize) -> bool {
    let risky: &[&str] = match settings.has(name) {
        true => &RISKY_OFF,
        false => &RISKY_ON,
    };
    triangles < HUGE || !risky.contains(&name)
}

impl Measuring {
    /// `works` says which techniques do something in the scene.
    pub fn new(usual: Settings, works: impl Fn(&str) -> bool) -> Self {
        let mut names: Vec<_> = (TECHNIQUES.iter().map(|(name, _)| *name))
            .filter(|name| works(name))
            .collect();
        names.sort_by_key(|name| SLOW.contains(name));
        Self {
            usual,
            names,
            step: 0,
            since: None,
            loads_since: None,
            left_out: 0,
            times: Vec::new(),
            known: Vec::new(),
        }
    }

    /// What the person chose.
    pub fn usual(&self) -> Settings {
        self.usual
    }

    /// What is switched now, or is next.
    pub fn current(&self) -> Option<&'static str> {
        self.names.get(self.step / 2).copied()
    }

    /// From 0 to 1.
    pub fn progress(&self) -> f32 {
        self.step as f32 / self.steps() as f32
    }

    fn steps(&self) -> usize {
        self.names.len() * 2 + 1
    }

    /// What to draw the next frame with.
    pub fn settings(&mut self, now: Instant) -> Settings {
        self.since.get_or_insert(now);
        let mut settings = self.usual;
        if self.step % 2 == 1 {
            let name = self.names[self.step / 2];
            let is_on = settings.has(name);
            settings.switch(name, !is_on);
            // It saves time because fewer pixels are drawn.
            if name == "upscaling" && is_on {
                settings.scale = 100;
            } else if name == "upscaling" && settings.scale == 100 {
                settings.scale = SMALLER;
            }
        }
        settings
    }

    /// True if nothing was timed for so long that it makes no sense to wait.
    pub fn is_stuck(&self, now: Instant) -> bool {
        self.since.is_some_and(|since| now - since > GIVES_UP)
    }

    /// Call instead of `add` while a technique isn't ready, and the scene is drawn without it.
    pub fn loads(&mut self, now: Instant) {
        let since = *self.loads_since.get_or_insert(now);
        (self.since, self.left_out) = (Some(now), 0);
        self.times.clear();
        if now - since > LOADS && self.step % 2 == 1 {
            self.known.push(f32::NAN);
            self.next();
        }
    }

    fn next(&mut self) {
        self.times.clear();
        (self.since, self.loads_since, self.left_out) = (None, None, 0);
        self.step += 1;
    }

    /// Call with how long the graphics card worked on a frame. Returns all results after the last one.
    pub fn add(&mut self, time: f32, now: Instant) -> Option<Gains> {
        let since = self.since?;
        // The step before counts too, because its light can still be changing back.
        let is_slow = self.step > 0 && SLOW.contains(&self.names[(self.step - 1) / 2]);
        let settles = if is_slow { SETTLES_SLOWLY } else { SETTLES };
        if self.left_out < LEFT_OUT || now - since < settles {
            self.left_out += 1;
            return None;
        }
        self.times.push(time);
        if self.times.len() < TIMES && now - since < LONGEST {
            return None;
        }
        self.times.sort_by(f32::total_cmp);
        self.known.push(self.times[self.times.len() / 2]);
        self.next();
        (self.step == self.steps()).then(|| self.gains())
    }

    fn gains(&self) -> Gains {
        let gains = self.names.iter().enumerate().map(|(place, name)| {
            let steps = &self.known[place * 2..][..3];
            // A graphics card gets slower as it gets warm.
            let usual = (steps[0] + steps[2]) / 2.0;
            let more = steps[1] - usual;
            (*name, if self.usual.has(name) { -more } else { more })
        });
        Gains(gains.filter(|(_, time)| time.is_finite()).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_technique_gets_what_it_adds() {
        let usual = Settings::parse("high").unwrap();
        let names = ["culling", "gi", "wind", "contactshadows"];
        let mut measuring = Measuring::new(usual, |name| names.contains(&name));
        let mut now = Instant::now();
        let mut drawn = usual;
        let mut frame = 0;
        let gains = loop {
            // A time is known one frame later, and the graphics card slowly gets slower.
            let before = drawn;
            drawn = measuring.settings(now);
            let cost = |name: &str, time: f32| if before.has(name) { time } else { 0.0 };
            let time = 0.010 + cost("gi", 0.002) + cost("contactshadows", 0.001)
                - cost("culling", 0.004)
                + frame as f32 * 1e-7;
            now += Duration::from_millis(16);
            frame += 1;
            if let Some(gains) = measuring.add(time, now) {
                break gains;
            }
        };
        for (name, time) in [
            ("culling", -0.004),
            ("gi", 0.002),
            ("wind", 0.0),
            ("contactshadows", 0.001),
        ] {
            let known = gains.of(name).unwrap();
            assert!((known - time).abs() < 2e-5, "{name}: {known}");
        }
        assert_eq!(gains.of("film"), None);
        assert!(frame < 400, "{frame}");
    }

    #[test]
    fn a_technique_is_measured_once_it_is_ready() {
        let usual = Settings::parse("high").unwrap();
        for loads in [1, 100] {
            let mut measuring = Measuring::new(usual, |name| name == "voxeltrees");
            let start = Instant::now();
            let mut now = start;
            let mut first = None;
            let gains = loop {
                let is_on = measuring.settings(now).has("voxeltrees");
                now += Duration::from_millis(50);
                let first = *first.get_or_insert(now);
                if is_on && now - first < Duration::from_secs(loads) {
                    measuring.loads(now);
                } else if let Some(gains) = measuring.add(if is_on { 0.01 } else { 0.02 }, now) {
                    break gains;
                }
            };
            let known = gains.of("voxeltrees");
            assert_eq!(known.is_some(), loads == 1, "{known:?}");
            assert!(known.is_none_or(|time| (time + 0.01).abs() < 1e-5));
        }
    }

    #[test]
    fn upscaling_is_measured_with_fewer_pixels() {
        for (usual, switched) in [("high", 100), ("high-upscaling+scale100", SMALLER)] {
            let mut measuring =
                Measuring::new(Settings::parse(usual).unwrap(), |name| name == "upscaling");
            measuring.next();
            assert_eq!(measuring.settings(Instant::now()).scale, switched);
        }
    }

    #[test]
    fn nothing_freezes_a_huge_scene() {
        let high = Settings::parse("high").unwrap();
        assert!(can_measure("culling", high, 1000));
        assert!(!can_measure("culling", high, HUGE));
        assert!(!can_measure("virtualizedgeometry", high, HUGE));
        assert!(can_measure("gtao", high, HUGE));
    }
}
