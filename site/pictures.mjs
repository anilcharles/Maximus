// Makes the website's pictures from the engine's. First, in the repository's folder:
//   cargo run --release -- --bench --pictures-only --with high
// The website needs them in 4K, so set SIZE in src/bench.rs to 3840x2160 for that run only.
// Then: cd site && node pictures.mjs
import fs from 'node:fs';
import path from 'node:path';
import sharp from 'sharp';

const root = path.join(import.meta.dirname, '..');
const bench = path.resolve(process.argv[2] ?? path.join(root, 'target/bench'));
const out = path.join(import.meta.dirname, 'public/img');
fs.mkdirSync(path.join(out, 'scenes'), { recursive: true });
for (const scene of ['outdoor', 'night', 'stress']) {
  for (const width of [960, 1920, 3840]) {
    await sharp(path.join(bench, `${scene}-270-high.png`)).resize(width).webp({ quality: 80 }).toFile(path.join(out, 'scenes', `${scene}-high-${width}.webp`));
  }
}
// The mountains use scans that can't be in the repository, so their picture is made in the editor:
// 3840x2160, Path Traced, 200 samples. Then: node pictures.mjs ../target/bench summit.png
if (process.argv[3]) {
  for (const width of [960, 1920, 3840]) {
    await sharp(process.argv[3]).resize(width).webp({ quality: 88 }).toFile(path.join(out, 'scenes', `mountains-high-${width}.webp`));
  }
}
await sharp(path.join(root, 'docs/images/forest.jpg')).resize(1200, 630).jpeg({ quality: 85 }).toFile(path.join(out, 'social.jpg'));
fs.copyFileSync(path.join(root, 'assets/logo.svg'), path.join(out, 'logo.svg'));
