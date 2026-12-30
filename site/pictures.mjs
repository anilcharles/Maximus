// Makes the website's pictures from the engine's. First, in the repository's folder:
//   the --reference commands at the end of docs/rendering-experiments.md
//   cargo run --release --features flip -- --bench --pictures-only --with none+sun+lights+sky,high
// Then: cd site && node pictures.mjs
import fs from 'node:fs';
import path from 'node:path';
import sharp from 'sharp';

const root = path.join(import.meta.dirname, '..');
const bench = path.resolve(process.argv[2] ?? path.join(root, 'target/bench'));
const out = path.join(import.meta.dirname, 'public/img');
fs.mkdirSync(path.join(out, 'scenes'), { recursive: true });
for (const scene of ['indoor', 'outdoor', 'night', 'stress']) {
  const versions = {
    off: path.join(bench, `${scene}-270-none+sun+lights+sky.png`),
    high: path.join(bench, `${scene}-270-high.png`),
    reference: path.join(root, `target/reference/${scene}-270.png`),
  };
  for (const [version, file] of Object.entries(versions)) {
    for (const width of [960, 1920]) {
      await sharp(file).resize(width).webp({ quality: 80 }).toFile(path.join(out, 'scenes', `${scene}-${version}-${width}.webp`));
    }
  }
}
await sharp(path.join(root, 'docs/images/forest.jpg')).resize(1200, 630).jpeg({ quality: 85 }).toFile(path.join(out, 'social.jpg'));
fs.copyFileSync(path.join(root, 'assets/logo.svg'), path.join(out, 'logo.svg'));
