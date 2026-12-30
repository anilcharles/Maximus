// What the pages say about the engine, read from the engine's own files, so that they can't disagree.
import settings from '../../src/settings.rs?raw';
import editor from '../../src/editor_windows.rs?raw';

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
