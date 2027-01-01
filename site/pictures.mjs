// Makes the website's pictures from larger ones. In site:
//   node pictures.mjs --mountains summit.png   the summit, in four sizes, and the picture for links to the site
//   node pictures.mjs --parts                  the parts of pictures of the editor
import fs from 'node:fs';
import path from 'node:path';
import sharp from 'sharp';

const root = path.join(import.meta.dirname, '..');
const assets = path.join(import.meta.dirname, 'src/assets');
const out = path.join(import.meta.dirname, 'public/img');
fs.mkdirSync(path.join(out, 'scenes'), { recursive: true });
fs.copyFileSync(path.join(root, 'assets/logo.svg'), path.join(out, 'logo.svg'));
const [what, from] = process.argv.slice(2);
if (what === '--parts') {
  const part = (from, to, left, top, width, height) => sharp(from).extract({ left, top, width, height })
    .jpeg({ quality: 92, chromaSubsampling: '4:4:4' }).toFile(path.join(assets, to));
  await part(path.join(assets, 'editor-code.jpg'), 'code.jpg', 24, 262, 1740, 1130);
  await part(path.join(root, 'assets/material-editor.png'), 'nodes.jpg', 790, 330, 2490, 1215);
  await part(path.join(assets, 'editor-wood.jpg'), 'wood-rules.jpg', 3012, 1062, 820, 1030);
  await part(path.join(assets, 'editor-animation.jpg'), 'timeline.jpg', 8, 1606, 2400, 448);
  await part(path.join(assets, 'editor-search.jpg'), 'search.jpg', 1000, 110, 1840, 1160);
  // What the cards that lead to the pages show.
  for (const [from, left, top, width, height] of [
    ['editor-models', 1080, 870, 2000, 1250], ['editor-physics', 1100, 340, 2000, 1250],
    ['editor-animation', 630, 590, 2400, 1500], ['editor-mixer', 416, 1225, 1420, 888],
    ['editor-cameras', 842, 376, 2160, 1350],
  ]) await part(path.join(assets, `${from}.jpg`), `card-${from.replace('editor-', '')}.jpg`, left, top, width, height);
}
// The picture is Glacier Peak from height maps, with the ground of docs/mountains on the branch
// feature/mountain-ground, drawn with
//   maximus --reference --open website-view.json --size 3840x2160 --samples 200
// That scene isn't in the repository yet.
if (what === '--mountains') {
  for (const width of [960, 1920, 2880, 3840]) {
    await sharp(from).resize(width).webp({ quality: 88 }).toFile(path.join(out, 'scenes', `mountains-high-${width}.webp`));
  }
  await sharp(from).resize(1200, 630).jpeg({ quality: 85 }).toFile(path.join(out, 'social.jpg'));
}
