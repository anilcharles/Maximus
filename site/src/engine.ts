// What the pages say about the engine, read from the engine's own files, so that they can't disagree.
import settings from '../../src/settings.rs?raw';
import editor from '../../src/editor_windows.rs?raw';
import results from '../../docs/rendering-experiments.md?raw';

const base = import.meta.env.BASE_URL.replace(/\/?$/, '/');
export const url = (path = '') => base + path;
export const REPO = 'https://github.com/anilcharles/Maximus';

/** The pairs of strings in a list of settings.rs. */
function pairs(list: string): [string, string][] {
  const body = settings.match(new RegExp(`const ${list}: [^=]+= &\\[([\\s\\S]*?)\\n\\];`))?.[1];
  const found = [...(body ?? '').matchAll(/\(\s*"([^"]*)",\s*"([^"]*)",?\s*\)/g)];
  if (!found.length) throw new Error(`settings.rs has no ${list}`);
  return found.map(([, name, text]) => [name, text]);
}

export const TECHNIQUES = pairs('TECHNIQUES');
export const PRESETS = pairs('PRESETS').map(([name, text]) => {
  const list = text.split('+');
  return { name, scale: Number(list.find((t) => t.startsWith('scale'))!.slice(5)), techniques: list.filter((t) => !t.startsWith('scale')) };
});

/** Every key and mouse button, as the editor itself lists them. */
export const CONTROLS = (() => {
  const body = editor.match(/const CONTROLS: [^=]+= &\[([\s\S]*?)\n\];/)?.[1] ?? '';
  const readable = (keys: string) => keys.replaceAll('⌘ ', 'Cmd or Ctrl ').replaceAll('⇧ ', 'Shift ');
  const sections = [...body.matchAll(/"([^"]+)",\s*&\[([\s\S]*?)\n {8}\]/g)].map(([, title, list]) => ({
    title,
    keys: [...list.matchAll(/\(\s*"([^"]*)",\s*"([^"]*)",?\s*\)/g)].map(([, key, what]) => [readable(key), what]),
  }));
  if (!sections.length) throw new Error('editor_windows.rs has no CONTROLS');
  return sections;
})();

/** One row of the table under "### Presets" in the results. */
export interface Result { scene: string; preset: string; flip: number; gpu: number; gpu99: number; cpu: number }
const table = results.split('### Presets\n')[1]?.split(/\n##/)[0] ?? '';
export const RESULTS: Result[] = table.split('\n').filter((row) => /^\| \w+ \| \w+ \| [\d.]+ /.test(row)).map((row) => {
  const [scene, preset, ...numbers] = row.split('|').slice(1, -1).map((cell) => cell.trim());
  const [flip, gpu, gpu99, cpu] = numbers.map(Number);
  return { scene, preset, flip, gpu, gpu99, cpu };
});
if (RESULTS.length !== 20) throw new Error(`expected 20 rows of preset results, found ${RESULTS.length}`);

export const result = (scene: string, preset: string) => RESULTS.find((r) => r.scene === scene && r.preset === preset)!;

/** The most time a frame may take for 60 frames per second. */
export const BUDGET = 16.6;

export const SCENES = [
  { name: 'outdoor', title: 'Outdoor', about: 'Trees, grass and rocks in the evening', alt: 'A forest clearing with tall grass and shadows of the trees across it' },
  { name: 'stress', title: 'Stress', about: '11,910 objects between high walls', alt: 'Hundreds of colorful spheres, rings and spiked shapes above a gray floor' },
  { name: 'night', title: 'Night', about: '160 lamps between houses', alt: 'A dark street between houses, lit by warm and colored lamps' },
  { name: 'indoor', title: 'Indoor', about: 'Two rooms and a window', alt: 'A room with a red wall, lit through a window' },
];
