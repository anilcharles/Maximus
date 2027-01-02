"""Makes the people of the city, each with the movements that it needs. See compose.py."""

import importlib.util
import sys

from fetch import OUT, ROOT

spec = importlib.util.spec_from_file_location("template_models", ROOT / "docs" / "templates" / "models.py")
models = importlib.util.module_from_spec(spec)
spec.loader.exec_module(models)
models.OUT = OUT

# Name here: folder and name at Rocketbox, and the animation of each movement.
PEOPLE = {
    "woman-walking": ("Professions", "Business_Female_01", {"Walk": "xy/f_walk_neutral_01"}),
    "woman-dress": ("Adults", "Female_Adult_03",
                    {"Talk": "static/f_gestic_talk_relaxed_01", "Idle": "static/f_idle_neutral_02"}),
    "woman-casual": ("Adults", "Female_Adult_08",
                     {"Walk": "xy/f_walk_neutral_01", "Idle": "static/f_idle_look_around_01"}),
    "woman-phone": ("Adults", "Female_Adult_12",
                    {"Phone": "static/f_cell_phone_textmessage", "Walk": "xy/f_walk_neutral_01"}),
    "woman-runner": ("Professions", "Sports_Female_02", {"Run": "xy/f_run_neutral_01"}),
    "man-suit": ("Professions", "Business_Male_03",
                 {"Walk": "xy/m_walk_neutral_01", "Talk": "static/m_gestic_talk_neutral_01"}),
    "man-casual": ("Adults", "Male_Adult_05",
                   {"Walk": "xy/m_walk_neutral_01", "Talk": "static/m_gestic_talk_relaxed_01"}),
    "man-young": ("Adults", "Male_Adult_11",
                  {"Walk": "xy/m_walk_neutral_01", "Idle": "static/m_idle_neutral_01"}),
    "man-older": ("Adults", "Male_Adult_16",
                  {"Idle": "static/m_idle_look_around_01", "Walk": "xy/m_walk_neutral_01"}),
}

if __name__ == "__main__":
    OUT.mkdir(parents=True, exist_ok=True)
    for name in sys.argv[1:] or PEOPLE:
        kind, source, models.MOVES = PEOPLE[name]
        models.PEOPLE = {name: source}
        models.person(name, kind, has_jump=False, images="AUTO")
