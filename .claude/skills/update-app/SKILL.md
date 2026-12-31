---
name: update-app
description: Build Maximus and put the new version into /Applications/Maximus.app on this Mac. Use after finishing any change to the engine, and when the user says the app is old, unchanged, or doesn't show a new feature.
---

# Updating the installed app

`cargo build` doesn't touch `/Applications/Maximus.app`. That is a separate copy, so it stays old
until this runs:

```sh
.claude/skills/update-app/update.sh
```

It builds the engine, replaces the one in the app, adds the denoiser for path-traced pictures and what the processor needs to path trace, signs the app for this Mac and checks the
signature. The app opens the start screen.

- If Maximus is open, the script stops. Ask the user to save and quit; don't close it for them.
- If the app doesn't exist, the script says so. It doesn't make a new one.
- Afterwards, open the app and look at it before saying that it is updated. Quit only the copy you
  started.

This is only for this Mac. Other people get the engine from a GitHub release.
