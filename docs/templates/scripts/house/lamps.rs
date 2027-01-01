use maximus::*;

game! {
    /// Switches the lamps with L. The strip under the kitchen cabinets and the discs in the ceiling keep glowing. It runs by itself, without an object.
    pub struct Lamps {
        /// How strong each lamp is when it is on.
        strong: Vec<(Object, f32)> = Vec::new(),
        are_off: bool = false,
    }
}

/// The objects with these names are lamps.
const NAMES: [&str; 3] = ["Dining Light", "Kitchen Light", "Living Light"];

impl Game for Lamps {
    fn start(&mut self) {
        let lamps = NAMES.iter().flat_map(|name| Object::find_all(name));
        self.strong = lamps.map(|lamp| (lamp, lamp.glow())).collect();
    }

    fn update(&mut self, _dt: f32) {
        if key_pressed(Key::L) {
            self.are_off = !self.are_off;
            for (lamp, strong) in &self.strong {
                lamp.set_glow(if self.are_off { 0.0 } else { *strong });
            }
        }
    }
}
