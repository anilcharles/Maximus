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
// The home page shows only the code and only the nodes of two larger pictures: node pictures.mjs --parts
if (process.argv[2] === '--parts') {
  const assets = path.join(import.meta.dirname, 'src/assets');
  const part = (from, to, left, top, width, height) => sharp(from).extract({ left, top, width, height })
    .jpeg({ quality: 92, chromaSubsampling: '4:4:4' }).toFile(path.join(assets, to));
  await part(path.join(assets, 'editor-code.jpg'), 'code.jpg', 24, 262, 1740, 1130);
  await part(path.join(root, 'assets/material-editor.png'), 'nodes.jpg', 790, 400, 2490, 1290);
  process.exit();
}
// The mountains aren't one of the engine's own scenes. Their picture is Glacier Peak from height maps, with
// the ground of docs/mountains on the branch feature/mountain-ground, drawn with
//   maximus --reference --open website-view.json --size 3840x2160 --samples 200
// That scene isn't in the repository yet. This only makes its files: node pictures.mjs --mountains summit.png
// The valley is docs/valley.py, drawn the same way with `--samples 16` and then
// cleaned with Open Image Denoise: node pictures.mjs --valley valley.png
if (['--mountains', '--valley'].includes(process.argv[2])) {
  const scene = process.argv[2].slice(2);
  for (const width of [960, 1920, 2880, 3840]) {
    await sharp(process.argv[3]).resize(width).webp({ quality: 88 }).toFile(path.join(out, 'scenes', `${scene}-high-${width}.webp`));
  }
  process.exit();
}
for (const scene of ['outdoor', 'night', 'stress']) {
  for (const width of [960, 1920, 3840]) {
    await sharp(path.join(bench, `${scene}-270-high.png`)).resize(width).webp({ quality: 80 }).toFile(path.join(out, 'scenes', `${scene}-high-${width}.webp`));
  }
}
await sharp(path.join(out, 'scenes/mountains-high-3840.webp')).resize(1200, 630).jpeg({ quality: 85 }).toFile(path.join(out, 'social.jpg'));
fs.copyFileSync(path.join(root, 'assets/logo.svg'), path.join(out, 'logo.svg'));
