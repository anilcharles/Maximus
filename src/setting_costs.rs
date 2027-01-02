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

    pub fn set(&mut self, name: &'static str, time: f32) {
        self.0.retain(|(known, _)| *known != name);
        self.0.push((name, time));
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
/// Without any result for so long, there won't be one.
const GIVES_UP: Duration = Duration::from_secs(90);
/// How long all of it can take. A game that adds and removes things could start it anew forever.
const ALL: Duration = Duration::from_secs(600);

/// One technique after the other, and the usual settings before and after each.
pub struct Measuring {
    usual: Settings,
    /// What is still to be measured, the next one first.
    names: Vec<&'static str>,
    done: Vec<&'static str>,
    /// What was measured for the first of `names`: with the usual settings, and with it switched. After
    /// that come the usual ones again.
    known: Vec<f32>,
    /// What changed last needs longer until frames take as long as they will.
    is_slow: bool,
    began: Option<Instant>,
    since: Option<Instant>,
    /// Since when the technique gets ready.
    loads_since: Option<Instant>,
    /// When the last result came.
    result_since: Option<Instant>,
    left_out: usize,
    times: Vec<f32>,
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
        let mut measuring = Self {
            usual,
            names: Vec::new(),
            done: Vec::new(),
            known: Vec::new(),
            is_slow: false,
            began: None,
            since: None,
            loads_since: None,
            result_since: None,
            left_out: 0,
            times: Vec::new(),
        };
        measuring.change(usual, works);
        measuring
    }

    /// Goes on with other settings. What was measured stays.
    pub fn change(&mut self, usual: Settings, works: impl Fn(&str) -> bool) {
        self.usual = usual;
        let names = TECHNIQUES.iter().map(|(name, _)| *name);
        let mut names: Vec<_> = names
            .filter(|name| works(name) && !self.done.contains(name))
            .collect();
        names.sort_by_key(|name| SLOW.contains(name));
        self.names = names;
        self.disturb();
    }

    /// The picture changed, so the times of the current technique can't be compared any more.
    pub fn disturb(&mut self) {
        self.is_slow = true;
        self.known.clear();
        self.settle();
    }

    /// Counts on with the time of the one before, which was for another scene.
    pub fn replaces(mut self, old: &Self) -> Self {
        (self.began, self.result_since) = (old.began, old.result_since);
        self
    }

    /// What the person chose.
    pub fn usual(&self) -> Settings {
        self.usual
    }

    /// What is measured now.
    pub fn current(&self) -> Option<&'static str> {
        self.names.first().copied()
    }

    pub fn is_done(&self) -> bool {
        self.names.is_empty()
    }

    /// From 0 to 1.
    pub fn progress(&self) -> f32 {
        let (done, all) = (self.done.len(), self.done.len() + self.names.len());
        (done as f32 + self.known.len() as f32 / 3.0) / all.max(1) as f32
    }

    /// What is switched now.
    pub fn switched(&self) -> Option<&'static str> {
        self.current().filter(|_| self.known.len() == 1)
    }

    /// What to draw the next frame with.
    pub fn settings(&mut self, now: Instant) -> Settings {
        self.since.get_or_insert(now);
        self.result_since.get_or_insert(now);
        self.began.get_or_insert(now);
        let mut settings = self.usual;
        if let Some(name) = self.switched() {
            self.is_slow = SLOW.contains(&name);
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

    /// True if there was no result for so long that it makes no sense to wait.
    pub fn is_stuck(&self, now: Instant) -> bool {
        let is_over = |since: Option<Instant>, most| since.is_some_and(|since| now - since > most);
        is_over(self.result_since, GIVES_UP) || is_over(self.began, ALL)
    }

    /// Call instead of `add` while a technique isn't ready, and the scene is drawn without it.
    pub fn loads(&mut self, now: Instant) {
        let since = *self.loads_since.get_or_insert(now);
        self.result_since = Some(now);
        (self.since, self.left_out) = (Some(now), 0);
        self.times.clear();
        if now - since > LOADS && self.switched().is_some() {
            self.known.clear();
            self.finish(now);
            self.settle();
        }
    }

    fn settle(&mut self) {
        self.times.clear();
        (self.since, self.loads_since, self.left_out) = (None, None, 0);
    }

    fn finish(&mut self, now: Instant) -> &'static str {
        let name = self.names.remove(0);
        self.done.push(name);
        self.result_since = Some(now);
        name
    }

    /// Call with how long the graphics card worked on a frame. Returns how much longer a frame takes
    /// with a technique, once that is known.
    pub fn add(&mut self, time: f32, now: Instant) -> Option<(&'static str, f32)> {
        let since = self.since?;
        // The one before counts too, because its light can still be changing back.
        let settles = if self.is_slow {
            SETTLES_SLOWLY
        } else {
            SETTLES
        };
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
        self.settle();
        let &[before, switched, after] = self.known.as_slice() else {
            return None;
        };
        self.known = vec![after];
        // A graphics card gets slower as it gets warm.
        let more = switched - (before + after) / 2.0;
        let name = self.finish(now);
        Some((name, if self.usual.has(name) { -more } else { more }))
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
        let mut gains = Gains::default();
        while !measuring.is_done() {
            // A time is known one frame later, and the graphics card slowly gets slower.
            let before = drawn;
            drawn = measuring.settings(now);
            let cost = |name: &str, time: f32| if before.has(name) { time } else { 0.0 };
            let time = 0.010 + cost("gi", 0.002) + cost("contactshadows", 0.001)
                - cost("culling", 0.004)
                + frame as f32 * 1e-7;
            now += Duration::from_millis(16);
            frame += 1;
            if let Some((name, time)) = measuring.add(time, now) {
                gains.set(name, time);
            }
            if frame == 50 {
                // The camera moved.
                measuring.disturb();
            }
        }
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
        assert!(frame < 500, "{frame}");
    }

    #[test]
    fn a_technique_is_measured_once_it_is_ready() {
        let usual = Settings::parse("high").unwrap();
        for loads in [1, 100] {
            let mut measuring = Measuring::new(usual, |name| name == "voxeltrees");
            let start = Instant::now();
            let mut now = start;
            let mut first = None;
            let mut known = None;
            while !measuring.is_done() {
                let is_on = measuring.settings(now).has("voxeltrees");
                now += Duration::from_millis(50);
                let first = *first.get_or_insert(now);
                if is_on && now - first < Duration::from_secs(loads) {
                    measuring.loads(now);
                } else if let Some((_, time)) = measuring.add(if is_on { 0.01 } else { 0.02 }, now)
                {
                    known = Some(time);
                }
            }
            assert_eq!(known.is_some(), loads == 1, "{known:?}");
            assert!(known.is_none_or(|time| (time + 0.01).abs() < 1e-5));
        }
    }

    #[test]
    fn it_goes_on_with_other_settings() {
        let usual = Settings::parse("high").unwrap();
        let works = |name: &str| ["culling", "gtao"].contains(&name);
        let mut measuring = Measuring::new(usual, works);
        let mut now = Instant::now();
        let mut results = Vec::new();
        while !measuring.is_done() {
            measuring.settings(now);
            now += Duration::from_millis(50);
            if let Some((name, _)) = measuring.add(0.01, now) {
                results.push(name);
                let other = Settings::parse("high+streaming").unwrap();
                measuring.change(other, works);
                assert!(measuring.settings(now).has("streaming"));
            }
        }
        results.sort();
        assert_eq!(results, ["culling", "gtao"]);
    }

    #[test]
    fn it_ends_if_the_scene_always_changes() {
        let usual = Settings::parse("high").unwrap();
        let start = Instant::now();
        let mut now = start;
        let mut measuring = Measuring::new(usual, |_| true);
        while !measuring.is_stuck(now) {
            measuring.settings(now);
            now += Duration::from_secs(1);
            measuring.add(0.01, now);
            if (now - start).as_secs().is_multiple_of(30) {
                measuring = Measuring::new(usual, |_| true).replaces(&measuring);
            }
        }
        assert!(now - start <= ALL + Duration::from_secs(1));
    }

    #[test]
    fn upscaling_is_measured_with_fewer_pixels() {
        for (usual, switched) in [("high", 100), ("high-upscaling+scale100", SMALLER)] {
            let mut measuring =
                Measuring::new(Settings::parse(usual).unwrap(), |name| name == "upscaling");
            measuring.known.push(0.01);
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
