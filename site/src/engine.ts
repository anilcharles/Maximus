// What the pages say about the engine, read from the engine's own files, so that they can't disagree.
import settings from '../../src/settings.rs?raw';
import editor from '../../src/editor_windows.rs?raw';
import explained from '../../src/editor_ui.rs?raw';
import paths from '../../src/path_settings.rs?raw';
import graph from '../../src/material_graph.rs?raw';
import cues from '../../src/cues.rs?raw';
import synths from '../../src/synth.rs?raw';
import tools from '../../src/tools.rs?raw';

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

type Named = [string, string];
/** Rust code with the strings that go over several lines on one. */
const joined = (code: string) => code.replace(/\\\n\s*/g, '');
function need<T>(list: T[], what: string): T[] {
  if (!list.length) throw new Error(`the engine's files have no ${what}`);
  return list;
}

/** What the editor says about each technique, by its name on the command line. */
const EXPLAINED = new Map(need([...joined(explained).matchAll(/Technique \{\s*name: "([^"]+)",\s*title: "([^"]+)",\s*about: "([^"]+)",\s*more: "([^"]+)",\s*\}/g)], 'techniques')
  .map(([, id, title, about, more]) => [id, [title, `${about} ${more}`] as Named]));
export const techniques = (...ids: string[]): Named[] => ids.map((id) => {
  const known = EXPLAINED.get(id);
  if (!known) throw new Error(`editor_ui.rs explains no technique ${id}`);
  return known;
});

/** The settings of Path Traced in a group: Sampling 0, Denoising 1, Light Paths 2, Clamping 3. */
export const pathOptions = (group: number): Named[] => need([...joined(paths).replaceAll(/name: CLEAN_UP/g, 'name: "Clean Up"').replaceAll(/name: DEVICE/g, 'name: "Device"').replaceAll(/name: METHOD/g, 'name: "Method"')
  .matchAll(/PathOption \{\s*group: GROUPS\[(\d)\],\s*name: "([^"]+)",\s*about: "([^"]+)",\s*more: "([^"]+)"/g)]
  .filter(([, at]) => Number(at) === group), `path options ${group}`).map(([, , name, about, more]) => [name, `${about} ${more}`]);

/** The names of all material nodes, by their group. */
export const NODES: Named[] = (() => {
  const groups = new Map<string, string[]>();
  for (const [, name, group] of graph.matchAll(/^ {8}name: "([^"]+)",\n {8}group: "([^"]+)",/gm)) groups.set(group, [...groups.get(group) ?? [], name]);
  return need([...groups], 'material nodes').map(([group, names]) => [group, names.join(', ')]);
})();

/** The nodes of Sound Cues and of Synths, with what each does. */
const facts = (code: string): Named[] => need([...joined(code).matchAll(/=> \(\s*"([^"]+)",\s*"[^"]*",\s*"([^"]+)",?\s*\)/g)], 'nodes of sounds')
  .map(([, name, about]): Named => [name, about + '.']).filter(([name]) => name !== 'Output' && name !== 'Comment');
export const CUE_NODES = facts(cues);
export const SYNTH_NODES = facts(synths);

/** What an AI tool can do, as the editor names it. */
export const TOOLS = need([...tools.matchAll(/tool!\(\s*"[^"]+",\s*"([^"]+)",/g)], 'tools').map(([, title]) => title);
