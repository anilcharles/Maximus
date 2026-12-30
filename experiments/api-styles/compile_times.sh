#!/bin/bash
# How long it takes to build each game again after a small change, in milliseconds. Debug build.
# Run it in this folder, with nothing else running.
set -e
cargo build --quiet
for style in a_systems b_objects c_chosen; do
  file=src/bin/$style.rs
  cp "$file" /tmp/style.rs
  trap 'cp /tmp/style.rs "$file"' EXIT
  times=()
  for change in 1 2 3 4 5 6 7; do
    # Another health for the enemies is a real change, which the compiler can't skip.
    sed "s/30\.0/3$change.0/" /tmp/style.rs > "$file"
    start=$(date +%s%N)
    cargo build --quiet --bin $style
    times+=($((($(date +%s%N) - start) / 1000000)))
  done
  cp /tmp/style.rs "$file"
  echo "$style: $(printf '%s\n' "${times[@]}" | sort -n | paste -sd' ')"
done
