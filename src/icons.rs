//! The pictures on buttons, drawn as lines so that they are sharp at any size.

use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, epaint::PathShape, pos2};

/// Lines in a square of 16 x 16, written like the path of an SVG file. Only `M`, `L`, `C` and
/// `Z` are known.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Icon(&'static str);

pub const FIND: Icon = Icon(
    "M2.8 7C2.8 4.68 4.68 2.8 7 2.8C9.32 2.8 11.2 4.68 11.2 7 \
     C11.2 9.32 9.32 11.2 7 11.2C4.68 11.2 2.8 9.32 2.8 7ZM10.2 10.2L13.5 13.5",
);
pub const SAVE: Icon = Icon(
    "M2.5 2.5L11.1 2.5L13.5 4.9L13.5 13.5L2.5 13.5ZM5 2.8L5 6.2L10 6.2L10 2.8 \
     M5 13.3L5 9.5L11 9.5L11 13.3",
);
pub const UNDO: Icon = Icon(
    "M5.5 3L2.5 6L5.5 9M2.8 6L10 6C11.93 6 13.5 7.57 13.5 9.5 \
     C13.5 11.43 11.93 13 10 13L6 13",
);
pub const REDO: Icon = Icon(
    "M10.5 3L13.5 6L10.5 9M13.2 6L6 6C4.07 6 2.5 7.57 2.5 9.5 \
     C2.5 11.43 4.07 13 6 13L10 13",
);
pub const GET: Icon = Icon("M8 2.5L8 10.5M4.6 7.2L8 10.6L11.4 7.2M3 13.5L13 13.5");
pub const PLAY: Icon = Icon("M4.5 2.8L13 8L4.5 13.2Z");
pub const PAUSE: Icon = Icon("M5.2 3L5.2 13M10.8 3L10.8 13");
pub const STEP: Icon = Icon("M3 3.2L10 8L3 12.8ZM12.8 3L12.8 13");
pub const STOP: Icon = Icon("M3.5 3.5L12.5 3.5L12.5 12.5L3.5 12.5Z");
pub const RECORD: Icon = Icon(
    "M3.5 8C3.5 5.51 5.51 3.5 8 3.5C10.49 3.5 12.5 5.51 12.5 8 \
     C12.5 10.49 10.49 12.5 8 12.5C5.51 12.5 3.5 10.49 3.5 8Z",
);
pub const BEFORE: Icon = Icon("M3.2 3L3.2 13M13 3.2L6 8L13 12.8Z");
pub const AFTER: Icon = STEP;
pub const KEY: Icon = Icon("M8 2.5L13.5 8L8 13.5L2.5 8Z");
pub const SELECT: Icon = Icon("M3.5 2.5L12.5 7.5L8.5 8.7L6.7 12.7Z");
pub const MOVE: Icon = Icon(
    "M8 1.8L8 14.2M1.8 8L14.2 8M6.3 3.5L8 1.8L9.7 3.5M6.3 12.5L8 14.2L9.7 12.5 \
     M3.5 6.3L1.8 8L3.5 9.7M12.5 6.3L14.2 8L12.5 9.7",
);
pub const ROTATE: Icon = Icon(
    "M13.3 8C13.29 10.49 11.54 12.65 9.1 13.16C6.66 13.68 4.19 12.43 3.17 10.15 \
     C2.14 7.88 2.84 5.2 4.85 3.72C6.86 2.23 9.63 2.35 11.5 4M11.8 1.5L11.8 4.4 \
     L8.9 4.4",
);
pub const SCALE: Icon =
    Icon("M2.5 8.5L7.5 8.5L7.5 13.5L2.5 13.5ZM9 7L13.5 2.5M10 2.5L13.5 2.5L13.5 6");
pub const SNAP: Icon = Icon(
    "M3 2.5L3 8.2C3 10.96 5.24 13.2 8 13.2C10.76 13.2 13 10.96 13 8.2L13 2.5L10 2.5 \
     L10 8.1C10 9.2 9.1 10.1 8 10.1C6.9 10.1 6 9.2 6 8.1L6 2.5ZM3 5L6 5M10 5L13 5",
);
pub const MEASURE: Icon =
    Icon("M1.8 10.6L10.6 1.8L14.2 5.4L5.4 14.2ZM4 8.4L5.5 9.9M6.2 6.2L8.4 8.4M8.4 4L9.9 5.5");
pub const EYE: Icon = Icon(
    "M1.5 8C1.5 8 4 3.8 8 3.8C12 3.8 14.5 8 14.5 8C14.5 8 12 12.2 8 12.2 \
     C4 12.2 1.5 8 1.5 8ZM6.2 8C6.2 7.01 7.01 6.2 8 6.2C8.99 6.2 9.8 7.01 9.8 8 \
     C9.8 8.99 8.99 9.8 8 9.8C7.01 9.8 6.2 8.99 6.2 8Z",
);
pub const SHUT: Icon = Icon(
    "M1.5 7C1.5 7 4 11 8 11C12 11 14.5 7 14.5 7M4 10L2.8 11.8M8 11L8 13.2M12 10 \
     L13.2 11.8",
);
pub const PLUS: Icon = Icon("M8 3L8 13M3 8L13 8");
pub const FOLD: Icon = Icon("M5.5 3L10.5 8L5.5 13");
pub const DOWN: Icon = Icon("M4 6L8 10L12 6");
pub const UP: Icon = Icon("M4 10L8 6L12 10");
pub const FOLD_ALL: Icon = Icon("M4.5 7L8 3.5L11.5 7M4.5 12.5L8 9L11.5 12.5");
pub const UNFOLD_ALL: Icon = Icon("M4.5 3.5L8 7L11.5 3.5M4.5 9L8 12.5L11.5 9");
pub const CLOSED: Icon = Icon("M6 4L10 8L6 12");
pub const BACK: Icon = Icon(
    "M3 5.5L9.5 5.5C11.43 5.5 13 7.07 13 9C13 10.93 11.43 12.5 9.5 12.5L5 12.5 \
     M5.5 3L3 5.5L5.5 8",
);
pub const CUBE: Icon =
    Icon("M8 1.8L13.5 5L13.5 11L8 14.2L2.5 11L2.5 5ZM2.5 5L8 8.2L13.5 5M8 8.2L8 14.2");
pub const PLANE: Icon = Icon("M8 4.5L14.5 8L8 11.5L1.5 8Z");
pub const SPHERE: Icon = Icon(
    "M2.3 8C2.3 4.85 4.85 2.3 8 2.3C11.15 2.3 13.7 4.85 13.7 8 \
     C13.7 11.15 11.15 13.7 8 13.7C4.85 13.7 2.3 11.15 2.3 8ZM2.3 8 \
     C4.3 10.2 11.7 10.2 13.7 8",
);
pub const TORUS: Icon = Icon(
    "M1.7 8C1.7 5.63 4.52 3.7 8 3.7C11.48 3.7 14.3 5.63 14.3 8 \
     C14.3 10.37 11.48 12.3 8 12.3C4.52 12.3 1.7 10.37 1.7 8ZM5.6 7.5 \
     C5.6 6.84 6.67 6.3 8 6.3C9.33 6.3 10.4 6.84 10.4 7.5C10.4 8.16 9.33 8.7 8 8.7 \
     C6.67 8.7 5.6 8.16 5.6 7.5Z",
);
pub const POST: Icon = Icon(
    "M5.5 3.5L5.5 12.5C5.5 13.9 10.5 13.9 10.5 12.5L10.5 3.5M5.5 3.5 \
     C5.5 2.84 6.62 2.3 8 2.3C9.38 2.3 10.5 2.84 10.5 3.5C10.5 4.16 9.38 4.7 8 4.7 \
     C6.62 4.7 5.5 4.16 5.5 3.5Z",
);
pub const ROCK: Icon = Icon(
    "M2 11.5L4 6.5L7.5 4L12 6L14 11.5L11 13L4.5 13ZM7.5 4L8.5 8.5L14 11.5M8.5 8.5 \
     L4.5 13",
);
pub const TREE: Icon = Icon(
    "M8 14L8 8M8 11L10.5 9M8 1.8C11 1.8 13 3.8 12.5 6.3C12 9 10 9.5 8 9.5 \
     C6 9.5 4 9 3.5 6.3C3 3.8 5 1.8 8 1.8Z",
);
pub const GRASS: Icon =
    Icon("M8 13.5C8 9 7.5 6 6 3M5 13.5C5 11 4 8.5 2 7M11 13.5C11 10 11.8 7.5 14 5.5");
pub const TERRAIN: Icon = Icon("M1.5 12.5L6 4.5L9 9.5L11 6.5L14.5 12.5ZM4.6 7L6 8L7.4 6.9");
/// A loudspeaker with waves.
pub const SOUND: Icon = Icon(
    "M2.2 6L4.8 6L8.2 3L8.2 13L4.8 10L2.2 10ZM10.3 6C11.3 7.1 11.3 8.9 10.3 10\
     M12.2 4.2C14.3 6.3 14.3 9.7 12.2 11.8",
);
/// A Sound Cue: two boxes whose lines meet in a third.
pub const CUE: Icon = Icon(
    "M1.8 2.8L5.8 2.8L5.8 6.4L1.8 6.4ZM1.8 9.6L5.8 9.6L5.8 13.2L1.8 13.2Z \
     M10.6 6.2L14.2 6.2L14.2 9.8L10.6 9.8ZM5.8 4.6L8.2 4.6L8.2 11.4L5.8 11.4M8.2 8L10.6 8",
);
/// A synth: a wave that changes its shape.
pub const SYNTH: Icon = Icon(
    "M1.5 10.5C2.2 4.5 4 2.8 5.2 6C6.2 8.8 6.6 13.2 8.2 13C9.8 12.8 9 3.2 10.6 3.2\
     L12.2 3.2L12.2 12.6L14.5 12.6",
);
/// Music: sections beside each other, and layers below each other.
pub const MUSIC: Icon = Icon(
    "M2 2.5L6.6 2.5L6.6 6.6L2 6.6ZM9.4 2.5L14 2.5L14 6.6L9.4 6.6Z\
     M2 9.4L6.6 9.4L6.6 13.5L2 13.5ZM9.4 9.4L14 9.4L14 13.5L9.4 13.5Z",
);
/// Three sliders of a mixer.
pub const GROUP: Icon = Icon("M3 13.5L3 8M8 13.5L8 2.5M13 13.5L13 6");
pub const LOWER: Icon = Icon("M8 3L8 12.5M4.2 8.8L8 12.6L11.8 8.8");
/// Rings that get weaker.
pub const REACH: Icon = Icon(
    "M7 8C7 7.45 7.45 7 8 7C8.55 7 9 7.45 9 8C9 8.55 8.55 9 8 9C7.45 9 7 8.55 7 8Z\
     M5.2 5.2C3.7 6.7 3.7 9.3 5.2 10.8M10.8 5.2C12.3 6.7 12.3 9.3 10.8 10.8\
     M3.4 3.4C0.9 5.9 0.9 10.1 3.4 12.6M12.6 3.4C15.1 5.9 15.1 10.1 12.6 12.6",
);
/// A box with a soft one around it.
pub const VOLUME: Icon = Icon(
    "M5 5.5L8 4L11 5.5L11 10.5L8 12L5 10.5ZM5 5.5L8 7L11 5.5M8 7L8 12M2 4.5L2 2.5L4 2.5M12 2.5\
     L14 2.5L14 4.5M14 11.5L14 13.5L12 13.5M4 13.5L2 13.5L2 11.5",
);
/// Things that rules placed inside a box.
pub const GENERATOR: Icon = Icon(
    "M2 5L2 2L5 2M11 2L14 2L14 5M14 11L14 14L11 14M5 14L2 14L2 11M5.5 4.5L7.2 7.5L3.8 7.5Z \
     M10.8 5.5L12.5 8.5L9.1 8.5ZM7.5 9L9.2 12L5.8 12Z",
);
pub const DECAL: Icon = Icon(
    "M8 2L14 5.2L8 8.4L2 5.2ZM2 5.2L2 7M14 5.2L14 7M8 8.4L8 9.6M5 11.8C5 11 6.3 10.6 8 10.6 \
     C9.7 10.6 11 11 11 11.8C11 12.8 9.7 13.4 8 13.4C6.3 13.4 5 12.8 5 11.8Z",
);
pub const WATER: Icon = Icon(
    "M1.8 5.5C3.3 4 4.9 4 6.4 5.5C7.9 7 9.5 7 11 5.5C12.1 4.4 13.1 4.2 14.2 4.6M1.8 9 \
     C3.3 7.5 4.9 7.5 6.4 9C7.9 10.5 9.5 10.5 11 9C12.1 7.9 13.1 7.7 14.2 8.1M1.8 12.5 \
     C3.3 11 4.9 11 6.4 12.5C7.9 14 9.5 14 11 12.5C12.1 11.4 13.1 11.2 14.2 11.6",
);
pub const SMOKE: Icon = Icon(
    "M5 14.2C3 12.4 6.6 11 5 8.6C3.6 6.4 5.4 4.4 7.6 4.6M8.6 14.2C7 12.6 10.6 11 9.2 8.8C8 6.8 \
     10 5.6 11.8 6.2M7.6 4.6C7.6 1.6 12 1.2 12.4 3.8",
);
pub const DUST: Icon = Icon(
    "M4 4L4.8 4M9 2.8L9.8 2.8M12.4 6.4L13.2 6.4M6.6 7.4L7.4 7.4M2.8 10L3.6 10M10 10.4L10.8 10.4M6 13L6.8 13M13 13.2L13.8 13.2",
);
pub const FIRE: Icon = Icon(
    "M8 1.8C8.6 4.6 12.4 6.4 12.4 10C12.4 12.6 10.4 14.2 8 14.2C5.6 14.2 3.6 12.6 3.6 10C3.6 8.2 4.6 7.2 5.4 \
     6C5.8 7 6.2 7.4 6.8 7.6C7.4 5.6 6.8 3.6 8 1.8M8 14.2C6.8 14.2 6.2 13.2 6.2 12.2C6.2 11 7.4 10.4 8 9.2C8.6 \
     10.4 9.8 11 9.8 12.2C9.8 13.2 9.2 14.2 8 14.2",
);
pub const RAIN: Icon = Icon(
    "M4.4 9.2C2.8 9.2 1.8 8.2 1.8 6.8C1.8 5.4 2.8 4.4 4.2 4.4C4.6 2.8 6 1.8 7.8 1.8C9.8 1.8 11.2 3 11.6 \
     4.6C13.2 4.6 14.2 5.6 14.2 7C14.2 8.4 13.2 9.2 11.8 9.2L4.4 9.2M5.4 11.2L4.6 13.8M8.4 11.2L7.6 13.8M11.4 11.2L10.6 \
     13.8",
);
pub const SNOW: Icon = Icon(
    "M8 1.8L8 14.2M2.6 4.9L13.4 11.1M13.4 4.9L2.6 11.1M6.2 2.8L8 4.4L9.8 2.8M6.2 13.2L8 11.6L9.8 13.2M2.6 7L4.9 \
     6.2L4.4 3.9M13.4 9L11.1 9.8L11.6 12.1M13.4 7L11.1 6.2L11.6 3.9M2.6 9L4.9 9.8L4.4 12.1",
);
pub const SPARKS: Icon = Icon(
    "M8 14.2L8 10.4M6.6 9.4L4.4 6.2M9.4 9.4L11.6 6.2M8 7.6L8 3.4M4.8 11L2.2 10M11.2 11L13.8 10M3.4 \
     4.4L2.8 3.4M12.6 4.4L13.2 3.4",
);
pub const LAMP: Icon = Icon(
    "M4.2 6.5C4.2 4.4 5.9 2.7 8 2.7C10.1 2.7 11.8 4.4 11.8 6.5 \
     C11.8 8.6 10.1 10.3 8 10.3C5.9 10.3 4.2 8.6 4.2 6.5ZM6.5 10L6.5 12.5L9.5 12.5 \
     L9.5 10M7 14.2L9 14.2",
);
pub const SUN: Icon = Icon(
    "M5 8C5 6.34 6.34 5 8 5C9.66 5 11 6.34 11 8C11 9.66 9.66 11 8 11C6.34 11 5 9.66 5 8Z \
     M8 1.5L8 3M8 13L8 14.5M1.5 8L3 8M13 8L14.5 8M3.4 3.4L4.5 4.5M11.5 11.5L12.6 12.6 \
     M12.6 3.4L11.5 4.5M4.5 11.5L3.4 12.6",
);
pub const SKY: Icon = Icon(
    "M4.5 12.5C2.8 12.5 1.8 11.4 1.8 10C1.8 8.7 2.8 7.7 4.1 7.6C4.4 5.6 6 4.3 8 4.3 \
     C9.8 4.3 11.3 5.5 11.8 7.1C13.2 7.2 14.2 8.4 14.2 9.8C14.2 11.3 13.1 12.5 11.6 12.5Z",
);
pub const CAMERA: Icon =
    Icon("M1.8 5L10 5L10 12L1.8 12ZM10 8L14.2 5.6L14.2 11.4L10 9M3.6 2.9L6.4 2.9");
/// Looking through a camera, and no longer.
pub const PILOT: Icon = Icon("M8 2.2L13 13.4L8 10.6L3 13.4Z");
pub const LEAVE: Icon =
    Icon("M9 2.8L2.8 2.8L2.8 13.2L9 13.2M6.2 8L13.6 8M10.8 5.2L13.6 8L10.8 10.8");
pub const FRAME: Icon = Icon(
    "M2 5.5L2 3L4.5 3M11.5 3L14 3L14 5.5M14 10.5L14 13L11.5 13M4.5 13L2 13L2 10.5 \
     M5.5 6L10.5 6L10.5 10L5.5 10Z",
);
pub const THIRDS: Icon =
    Icon("M2 3L14 3L14 13L2 13ZM6 3L6 13M10 3L10 13M2 6.3L14 6.3M2 9.7L14 9.7");
pub const PIN: Icon = Icon("M5 2.5L11 2.5M6 2.5L6 7L4 9.5L12 9.5L10 7L10 2.5M8 9.5L8 14");
pub const PICTURE: Icon =
    Icon("M2 3L14 3L14 13L2 13ZM2.2 11L5.8 7.2L8.4 10L10.3 8.2L13.8 11.4M10.6 5.6L10.6 5.7");
pub const FOLDER: Icon = Icon("M1.8 4L1.8 12.5L14.2 12.5L14.2 5.2L7.8 5.2L6.5 3.5L1.8 3.5Z");
pub const FILE: Icon = Icon("M3.5 1.8L9.5 1.8L12.5 4.8L12.5 14.2L3.5 14.2ZM9.5 2L9.5 5L12.5 5");
pub const TICK: Icon = Icon("M3 8.5L6.2 11.5L13 4.5");
pub const INFO: Icon = Icon(
    "M2.3 8C2.3 4.85 4.85 2.3 8 2.3C11.15 2.3 13.7 4.85 13.7 8 \
     C13.7 11.15 11.15 13.7 8 13.7C4.85 13.7 2.3 11.15 2.3 8ZM8 7.3L8 10.7M8 5.1 \
     L8 5.2",
);
pub const WARN: Icon = Icon("M8 2.5L14 13L2 13ZM8 6.5L8 9.7M8 11.3L8 11.4");
pub const ERROR: Icon = Icon(
    "M2.3 8C2.3 4.85 4.85 2.3 8 2.3C11.15 2.3 13.7 4.85 13.7 8 \
     C13.7 11.15 11.15 13.7 8 13.7C4.85 13.7 2.3 11.15 2.3 8ZM6 6L10 10M10 6L6 10",
);
/// Nothing, but it takes the same room.
pub const EMPTY: Icon = Icon("");
pub const IMAGE: Icon = Icon("M2 3L14 3L14 13L2 13ZM2 11L6 7L9 10L11 8L14 11M10.2 5.8L10.3 5.8");
pub const CODE: Icon = Icon("M5.2 4.2L1.6 8L5.2 11.8M10.8 4.2L14.4 8L10.8 11.8M9.1 3L6.9 13");
/// What players see over the game, and its parts.
pub const SCREEN: Icon =
    Icon("M1.8 3L14.2 3L14.2 11L1.8 11ZM5.5 13.5L10.5 13.5M4.5 5.8L8 5.8M4.5 8.2L10 8.2");
pub const PANEL: Icon = Icon("M2 3L14 3L14 13L2 13ZM2 6L14 6M6.5 6L6.5 13");
pub const LETTER: Icon = Icon("M3.5 5L3.5 3L12.5 3L12.5 5M8 3L8 13M6 13L10 13");
pub const BAR: Icon = Icon("M1.8 6L14.2 6L14.2 10L1.8 10ZM8.5 6L8.5 10");
pub const BUTTON: Icon = Icon("M1.8 4.5L14.2 4.5L14.2 11.5L1.8 11.5ZM5.5 8L10.5 8");
pub const SLIDER: Icon = Icon("M1.8 6.5L14.2 6.5L14.2 9.5L1.8 9.5ZM1.8 8L9 8M9 4L9 12");
pub const SWITCH: Icon = Icon("M3 3L13 3L13 13L3 13ZM5.5 8L7.3 10L10.7 6");
pub const MATERIAL: Icon = Icon(
    "M2.3 8C2.3 4.85 4.85 2.3 8 2.3C11.15 2.3 13.7 4.85 13.7 8 \
     C13.7 11.15 11.15 13.7 8 13.7C4.85 13.7 2.3 11.15 2.3 8ZM5 7.2 \
     C5.2 5.9 6.1 5 7.4 4.8",
);
/// To the middle, and everything.
pub const TARGET: Icon = Icon(
    "M8 2L8 5M8 11L8 14M2 8L5 8M11 8L14 8M5.5 8C5.5 6.6 6.6 5.5 8 5.5 \
     C9.4 5.5 10.5 6.6 10.5 8C10.5 9.4 9.4 10.5 8 10.5C6.6 10.5 5.5 9.4 5.5 8Z",
);
pub const FIT: Icon = Icon(
    "M2.5 6L2.5 2.5L6 2.5M10 2.5L13.5 2.5L13.5 6M13.5 10L13.5 13.5L10 13.5 \
     M6 13.5L2.5 13.5L2.5 10M5.5 5.5L10.5 5.5L10.5 10.5L5.5 10.5Z",
);
/// Nothing, where something else is drawn.
pub const NONE: Icon = Icon("M8 8");
pub const AGENT: Icon = Icon("M2 3L14 3L14 13L2 13ZM4.6 6L6.8 8L4.6 10M8.4 10.4L11.4 10.4");
pub const SHELL: Icon = Icon("M3 4.5L6.5 8L3 11.5M8 11.5L13 11.5");
pub const CLOSE: Icon = Icon("M4 4L12 12M12 4L4 12");
pub const GEAR: Icon = Icon(
    "M5.8 8C5.8 6.78 6.78 5.8 8 5.8C9.22 5.8 10.2 6.78 10.2 8 \
     C10.2 9.22 9.22 10.2 8 10.2C6.78 10.2 5.8 9.22 5.8 8ZM8 1.8L8 4.1M8 11.9 \
     L8 14.2M1.8 8L4.1 8M11.9 8L14.2 8M3.6 3.6L5.2 5.2M10.8 10.8L12.4 12.4M12.4 3.6 \
     L10.8 5.2M5.2 10.8L3.6 12.4",
);

impl Icon {
    /// The lines, each with whether its end is joined to its start.
    fn lines(self) -> Vec<(Vec<Pos2>, bool)> {
        let mut lines: Vec<(Vec<Pos2>, bool)> = Vec::new();
        let starts = self.0.match_indices(['M', 'L', 'C', 'Z']).map(|(at, _)| at);
        let ends = starts.clone().skip(1).chain([self.0.len()]);
        for (start, end) in starts.zip(ends) {
            let numbers: Vec<f32> = self.0[start + 1..end]
                .split_whitespace()
                .map(|number| number.parse().expect("icons hold numbers"))
                .collect();
            let points: Vec<_> = numbers
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&[x, y]| pos2(x, y))
                .collect();
            if self.0[start..].starts_with('M') {
                lines.push((points, false));
                continue;
            }
            let (line, closed) = lines.last_mut().expect("an icon starts with M");
            match points[..] {
                [] => *closed = true,
                [point] => line.push(point),
                [b, c, d] => {
                    let a = line[line.len() - 1];
                    line.extend((1..=8).map(|step| {
                        let t = step as f32 / 8.0;
                        let (ab, bc, cd) = (a.lerp(b, t), b.lerp(c, t), c.lerp(d, t));
                        ab.lerp(bc, t).lerp(bc.lerp(cd, t), t)
                    }));
                }
                _ => unreachable!("curves have three points"),
            }
        }
        lines
    }

    pub fn paint(self, painter: &Painter, rect: Rect, color: Color32) {
        self.paint_with(painter, rect, color, Color32::TRANSPARENT);
    }

    /// Only for icons whose shapes have no dents.
    pub fn paint_filled(self, painter: &Painter, rect: Rect, color: Color32) {
        self.paint_with(painter, rect, color, color);
    }

    fn paint_with(self, painter: &Painter, rect: Rect, color: Color32, fill: Color32) {
        let scale = rect.width() / 16.0;
        let stroke = Stroke::new((1.35 * scale).max(1.1), color);
        for (points, closed) in self.lines() {
            let points = points
                .into_iter()
                .map(|p| rect.min + p.to_vec2() * scale)
                .collect();
            let fill = if closed { fill } else { Color32::TRANSPARENT };
            painter.add(Shape::Path(PathShape {
                points,
                closed,
                fill,
                stroke: stroke.into(),
            }));
        }
    }
}
