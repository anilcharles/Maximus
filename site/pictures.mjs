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
  await part(path.join(root, 'assets/material-editor.png'), 'nodes.jpg', 790, 400, 2490, 1290);
  await part(path.join(assets, 'editor-wood.jpg'), 'wood-rules.jpg', 3012, 1180, 820, 1030);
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
