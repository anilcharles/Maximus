// The levels of detail of a model, made with meshoptimizer: node lods.mjs WORK MODEL
// Reads WORK/<model>/source.glb. Writes lod<n>.glb to download, and WORK/web/<model>/, what the
// website shows: the same triangles, packed small, sharing one set of pictures.
import fs from 'node:fs';
import path from 'node:path';
import { NodeIO } from '@gltf-transform/core';
import { ALL_EXTENSIONS, EXTMeshoptCompression } from '@gltf-transform/extensions';
import { compactPrimitive, dedup, flatten, join, prune, quantize, reorder, weld } from '@gltf-transform/functions';
import { MeshoptDecoder, MeshoptEncoder, MeshoptSimplifier } from 'meshoptimizer';
import sharp from 'sharp';

const [work, name] = process.argv.slice(2);
const model = JSON.parse(fs.readFileSync(path.join(import.meta.dirname, 'models.json')))[name];
await Promise.all([MeshoptDecoder.ready, MeshoptEncoder.ready, MeshoptSimplifier.ready]);
const io = new NodeIO().registerExtensions(ALL_EXTENSIONS).registerDependencies({ 'meshopt.decoder': MeshoptDecoder, 'meshopt.encoder': MeshoptEncoder });
const folder = path.join(work, name);
const web = path.join(work, 'web', name);
fs.rmSync(web, { recursive: true, force: true });
fs.mkdirSync(web, { recursive: true });
fs.mkdirSync(path.join(work, 'out'), { recursive: true });

/** Takes away the triangles that change the shape by less than `error` metres. */
function simplify(doc, error) {
  for (const mesh of doc.getRoot().listMeshes()) for (const part of mesh.listPrimitives()) {
    const position = part.getAttribute('POSITION').getArray();
    const normal = part.getAttribute('NORMAL').getArray();
    const uv = part.getAttribute('TEXCOORD_0')?.getArray();
    const index = part.getIndices();
    const from = new Uint32Array(index.getArray());
    const flags = error > 0.0005 ? ['ErrorAbsolute', 'Prune', 'Permissive'] : ['ErrorAbsolute'];
    const [to] = MeshoptSimplifier.simplifyWithAttributes(from, position, 3, normal, 3, [error * 0.5, error * 0.5, error * 0.5], null, 0, error, flags);
    if (!to.length) { part.dispose(); continue; }
    index.setArray(to);
    compactPrimitive(part);
  }
}

async function shrink(doc, size, format) {
  await Promise.all(doc.getRoot().listTextures().map(async (texture) => {
    const image = sharp(texture.getImage());
    const { width } = await image.metadata();
    if (width > size) image.resize(size, size);
    if (format === 'webp') texture.setImage(await image.webp({ quality: 82 }).toBuffer()).setMimeType('image/webp');
    else if (width > size) texture.setImage(await image.jpeg({ quality: 92, chromaSubsampling: '4:4:4' }).toBuffer());
  }));
}

// Copies of a part share one mesh, and each of them counts.
const triangles = (doc) => doc.getRoot().listNodes().flatMap((n) => n.getMesh()?.listPrimitives() ?? []).reduce((n, p) => n + p.getIndices().getCount() / 3, 0);
const info = [];
for (const [lod, error] of model.errors.entries()) {
  const doc = await io.read(path.join(folder, 'source.glb'));
  await doc.transform(dedup(), weld());
  if (error) simplify(doc, error);
  await doc.transform(prune());
  info.push({ triangles: triangles(doc) });
  const pictures = new Map(doc.getRoot().listTextures().map((t) => [t, t.getImage()]));
  await shrink(doc, model.textures[lod], 'jpeg');
  await io.write(path.join(folder, `lod${lod}.glb`), doc);
  fs.copyFileSync(path.join(folder, `lod${lod}.glb`), path.join(work, 'out', `${name}-lod${lod}.glb`));

  // For the website: one mesh for each material.
  for (const [texture, image] of pictures) texture.setImage(image).setMimeType('image/jpeg');
  await shrink(doc, 1024, 'webp');
  for (const mesh of doc.getRoot().listMeshes()) for (const part of mesh.listPrimitives()) {
    // Rounded to a quarter of a pixel, because that packs much smaller.
    const uv = part.getAttribute('TEXCOORD_0');
    uv?.setArray(uv.getArray().map((v) => Math.round(v * 4096) / 4096));
  }
  await doc.transform(flatten(), join({ keepNamed: false }), weld(), prune(), quantize({ quantizePosition: 16, quantizeNormal: 10, quantizeTexcoord: 14 }), reorder({ encoder: MeshoptEncoder, target: 'size' }));
  doc.createExtension(EXTMeshoptCompression).setRequired(true).setEncoderOptions({ method: EXTMeshoptCompression.EncoderMethod.FILTER });
  doc.getRoot().listBuffers()[0].setURI(`lod${lod}.bin`);
  // The same pictures for every LOD, so that they are only loaded once.
  for (const [i, texture] of doc.getRoot().listTextures().entries()) texture.setURI(`${texture.getName() || i}.webp`);
  await io.write(path.join(web, `lod${lod}.gltf`), doc);
}
fs.writeFileSync(path.join(folder, 'info.json'), JSON.stringify(info));
console.log(name, info.map((i) => i.triangles).join(' '), fs.readdirSync(web).filter((f) => f.endsWith('.bin')).map((f) => (fs.statSync(path.join(web, f)).size / 1e6).toFixed(1)).join(' '));
