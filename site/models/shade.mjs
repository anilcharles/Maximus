// The soft shadows of the website's viewer, baked once: how much of the light around it reaches
// each corner of a model, and the floor below it. Run it again whenever src/models.json names a
// new viewer.tar.gz, because the corners have to be the same ones, in the same order.
//
//   python3 -m pip install embreex numpy pillow
//   (cd site/models && npm ci) && node site/models/fetch.mjs && node site/models/shade.mjs
//
// Writes public/shade/<model>/: a byte for each corner in lod<n>.bin, packed with gzip, and floor.webp.
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { gzipSync } from 'node:zlib';
import { NodeIO } from '@gltf-transform/core';
import { ALL_EXTENSIONS } from '@gltf-transform/extensions';
import { dequantize } from '@gltf-transform/functions';
import { MeshoptDecoder } from 'meshoptimizer';

const site = path.join(import.meta.dirname, '..');
const { viewer, models } = JSON.parse(fs.readFileSync(path.join(site, 'src/models.json')));
await MeshoptDecoder.ready;
const io = new NodeIO().registerExtensions(ALL_EXTENSIONS).registerDependencies({ 'meshopt.decoder': MeshoptDecoder });
const work = fs.mkdtempSync(path.join(os.tmpdir(), 'shade-'));
for (const { id, lods } of models) {
  const to = path.join(site, 'public/shade', id);
  fs.mkdirSync(to, { recursive: true });
  for (const lod of lods.keys()) {
    const doc = await io.read(path.join(site, 'public/models', id, `lod${lod}.gltf`));
    await doc.transform(dequantize());
    const points = [], normals = [], triangles = [];
    let first = 0;
    for (const mesh of doc.getRoot().listMeshes()) {
      const node = doc.getRoot().listNodes().find((n) => n.getMesh() === mesh);
      const [part, ...more] = mesh.listPrimitives();
      if (more.length) throw new Error('the viewer expects one part for each mesh');
      const m = node.getWorldMatrix();
      const p = part.getAttribute('POSITION').getArray(), n = part.getAttribute('NORMAL').getArray();
      const at = new Float32Array(p.length);
      for (let i = 0; i < p.length; i += 3) for (let k = 0; k < 3; k++) at[i + k] = m[k] * p[i] + m[4 + k] * p[i + 1] + m[8 + k] * p[i + 2] + m[12 + k];
      points.push(at);
      normals.push(new Float32Array(n)); // The models are only moved and scaled evenly.
      triangles.push(Uint32Array.from(part.getIndices().getArray(), (i) => i + first));
      first += p.length / 3;
    }
    for (const [name, parts] of Object.entries({ points, normals, triangles })) fs.writeFileSync(path.join(work, name), Buffer.concat(parts.map((a) => Buffer.from(a.buffer, a.byteOffset, a.byteLength))));
    const floor = lod === 1 ? [path.join(to, 'floor.webp')] : [];
    const { status } = spawnSync('python3', [path.join(import.meta.dirname, 'shade.py'), work, ...floor], { stdio: 'inherit' });
    if (status) process.exit(status);
    fs.writeFileSync(path.join(to, `lod${lod}.bin`), gzipSync(fs.readFileSync(path.join(work, 'shade')), { level: 9 }));
    console.log(id, lod, first, fs.statSync(path.join(to, `lod${lod}.bin`)).size);
  }
}
fs.writeFileSync(path.join(site, 'public/shade/version.txt'), viewer);
fs.rmSync(work, { recursive: true });
