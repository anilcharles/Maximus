// Checks the built site (npm test builds it first): links, and that it says what the engine does.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { gunzipSync } from 'node:zlib';

const root = path.join(import.meta.dirname, '..');
const repo = path.join(root, '..');
const dist = path.join(root, 'dist');
const BASE = '/Maximus/';
const read = (file) => fs.readFileSync(path.join(repo, file), 'utf8');
const pages = new Map(fs.readdirSync(dist, { recursive: true }).filter((f) => f.endsWith('.html'))
  .map((f) => [BASE + f.replace(/index\.html$/, ''), fs.readFileSync(path.join(dist, f), 'utf8')]));
const text = (html) => html.replace(/<(script|style)[\s\S]*?<\/\1>/g, '').replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ');
const isFile = (pathname) => pathname.startsWith(BASE) && fs.statSync(path.join(dist, pathname.slice(BASE.length)), { throwIfNoEntry: false })?.isFile();

function broken(link, page) {
  const { pathname, hash } = new URL(link, 'http://site' + page);
  const target = pages.get(pathname);
  if (!target) return !isFile(pathname);
  return hash && !target.includes(`id="${hash.slice(1)}"`);
}

test('links, pictures and anchors in the website exist', () => {
  const bad = [];
  for (const [page, html] of pages) {
    const links = [...html.matchAll(/ (?:href|src)="([^"]+)"/g)].map((m) => m[1]);
    for (const [, set] of html.matchAll(/ srcset="([^"]+)"/g)) links.push(...set.split(', ').map((s) => s.split(' ')[0]));
    for (const link of links) if (!/^(https?|data):/.test(link) && broken(link, page)) bad.push(`${page}: ${link}`);
  }
  assert.deepEqual(bad, []);
});

test('links from the repository to the website exist', () => {
  const git = spawnSync('git', ['grep', '-hIoE', '--untracked', 'https://anilcharles\\.github\\.io/Maximus/[A-Za-z0-9_./#-]*', '--', '.', ':!*CHANGELOG.md', ':!site/test'], { cwd: repo, encoding: 'utf8' });
  const links = [...new Set(git.stdout.split('\n').filter(Boolean).map((u) => u.replace(/\.$/, '')))];
  assert.ok(links.length, git.stderr);
  assert.deepEqual(links.filter((link) => broken(new URL(link).pathname + new URL(link).hash, BASE)), []);
});

test('the summit has its pictures, and the menu leads to pages', () => {
  for (const width of [960, 1920, 2880, 3840]) assert.ok(isFile(`${BASE}img/scenes/mountains-high-${width}.webp`), `${width}`);
  const menu = pages.get(BASE).match(/<nav aria-label="Main">([\s\S]*?)<\/nav>/)[1];
  for (const [, link] of menu.matchAll(/ href="([^"]+)"/g)) assert.ok(!link.includes('#'), link);
});

test('the menu and the front page lead to the downloads, one for each system', () => {
  for (const page of [BASE, `${BASE}docs/`]) assert.ok(pages.get(page).includes(`href="${BASE}download/"`), page);
  const workflow = read('.github/workflows/release.yml');
  const page = pages.get(BASE + 'download/');
  const files = [...read('site/src/release.ts').matchAll(/ file: '(maximus-([a-z0-9-]+)\.[a-z.]+)'/g)];
  assert.equal(files.length, 3);
  for (const [, , name] of files) assert.ok(workflow.includes(`{ name: ${name},`), name);
  // The files of a version, and a word for each that is missing or still being built. Or that there is none yet.
  const offered = files.filter(([, file]) => page.includes(`/${file}"`)).length;
  if (offered) assert.equal(offered + page.split('Not available in this version').length - 1, files.length);
  else assert.ok(page.includes('The first version is not out yet'));
});

test('every feature has a page, which the list of features shows', () => {
  const ids = [...read('site/src/features.ts').matchAll(/ id: '([^']+)'/g)].map((m) => m[1]);
  assert.ok(ids.length);
  for (const id of ids) {
    assert.ok(pages.has(`${BASE}features/${id}/`), id);
    assert.ok(pages.get(BASE + 'features/').includes(`href="${BASE}features/${id}/"`), id);
  }
});

// The page is off as long as its file is called _assets.astro.
const off = !fs.existsSync(path.join(root, 'src/pages/assets.astro')) && 'the Assets page is off';
test('the Assets page offers every file of every model, and has what the viewer loads', { skip: off }, () => {
  const { tag, viewer, models } = JSON.parse(read('site/src/models.json'));
  assert.equal(read('site/public/shade/version.txt'), viewer, 'run models/shade.mjs: the shadows belong to another version of the models');
  const page = pages.get(BASE + 'assets/');
  for (const { id, lods } of models) for (const [lod, { files }] of lods.entries()) {
    for (const { file } of Object.values(files)) assert.ok(page.includes(`/releases/download/${tag}/${file}`), file);
    const scene = `${id}/lod${lod}.gltf`;
    assert.ok(isFile(`${BASE}models/${scene}`), scene);
    const { buffers, images, meshes, accessors } = JSON.parse(fs.readFileSync(path.join(dist, 'models', scene), 'utf8'));
    for (const { uri } of [...buffers.filter((b) => b.uri), ...images]) assert.ok(isFile(`${BASE}models/${id}/${uri}`), uri);
    const corners = meshes.reduce((n, { primitives: [part] }) => n + accessors[part.attributes.POSITION].count, 0);
    assert.equal(gunzipSync(fs.readFileSync(path.join(dist, 'shade', id, `lod${lod}.bin`))).length, corners, `the shade of ${scene}`);
    assert.ok(isFile(`${BASE}shade/${id}/floor.webp`));
  }
});

test('the docs list every control of the editor, and only options the engine has', () => {
  const docs = text(pages.get(BASE + 'docs/'));
  const controls = read('src/editor_windows.rs').split('const CONTROLS')[1].split('\n];')[0];
  const keys = [...controls.matchAll(/\(\s*"([^"]*)",\s*"[^"]*",?\s*\)/g)]
    .map((m) => m[1].replaceAll('⌘ ', 'Cmd or Ctrl ').replaceAll('⇧ ', 'Shift '));
  assert.ok(keys.length > 50);
  for (const key of keys) assert.ok(docs.includes(key), key);
  const main = read('src/main.rs');
  for (const [option] of docs.matchAll(/(?<= )--[a-z][a-z-]+/g)) {
    if (!['--release', '--features'].includes(option)) assert.ok(main.includes(`"${option}"`), option);
  }
});
