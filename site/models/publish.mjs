// The last step of build.sh: writes src/models.json, which the page is made from, and packs what the viewer loads.
//   node publish.mjs WORK TAG
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';

const [work, tag] = process.argv.slice(2);
const models = JSON.parse(fs.readFileSync(path.join(import.meta.dirname, 'models.json')));
const out = path.join(work, 'out');
const FORMATS = { glb: '.glb', fbx: '.fbx', obj: '-obj.zip', usdz: '.usdz' };
const pack = path.join(out, 'viewer.tar.gz');
// Without the extra files that a Mac's tar adds.
execFileSync('tar', ['-czf', pack, '-C', path.join(work, 'web'), '.'], { env: { ...process.env, COPYFILE_DISABLE: '1' } });
const list = Object.entries(models).map(([id, { name, about, license, textures }]) => {
  const info = JSON.parse(fs.readFileSync(path.join(work, id, 'info.json')));
  const lods = info.map(({ triangles }, lod) => ({
    triangles, texture: textures[lod],
    files: Object.fromEntries(Object.entries(FORMATS).map(([format, end]) => {
      const file = `${id}-lod${lod}${end}`;
      return [format, { file, size: fs.statSync(path.join(out, file)).size }];
    })),
  }));
  return { id, name, about, license, lods };
});
const viewer = createHash('sha256').update(fs.readFileSync(pack)).digest('hex');
fs.writeFileSync(path.join(import.meta.dirname, '../src/models.json'), JSON.stringify({ tag, viewer, models: list }, null, 1) + '\n');
