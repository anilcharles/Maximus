// Puts what the 3D viewer of the Assets page loads into public/models, from the GitHub release that
// src/models.json names. A web page can't load files from a release itself, so they are part of the site.
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';

const site = path.join(import.meta.dirname, '..');
const { tag, viewer } = JSON.parse(fs.readFileSync(path.join(site, 'src/models.json')));
const to = path.join(site, 'public/models');
const mark = path.join(to, 'version.txt');
if (!fs.existsSync(mark) || fs.readFileSync(mark, 'utf8') !== viewer) {
  const answer = await fetch(`https://github.com/anilcharles/Maximus/releases/download/${tag}/viewer.tar.gz`);
  if (!answer.ok) throw new Error(`${tag}/viewer.tar.gz: ${answer.status}`);
  const pack = Buffer.from(await answer.arrayBuffer());
  const found = createHash('sha256').update(pack).digest('hex');
  if (found !== viewer) throw new Error(`viewer.tar.gz of ${tag} is not the file that src/models.json names`);
  fs.rmSync(to, { recursive: true, force: true });
  fs.mkdirSync(to, { recursive: true });
  execFileSync('tar', ['xz', '-C', to], { input: pack });
  fs.writeFileSync(mark, viewer);
}
