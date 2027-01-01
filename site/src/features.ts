// The pages about what Maximus can do, in the order in which they lead from one to the next.
export const FEATURES = [
  { id: 'editor', name: 'The editor', line: 'Build, light and play a scene in one window.' },
  { id: 'procedural-generation', name: 'Procedural generation', line: 'Write the rules of a forest, and the forest grows by them.' },
  { id: 'light', name: 'Light', line: 'Realtime while you work, path traced for the final picture.' },
  { id: 'materials', name: 'Materials', line: 'Connect nodes and watch the surface change.' },
  { id: 'game-code', name: 'Game code', line: 'Rules in Rust that compile while you type.' },
] as const;
export type Id = (typeof FEATURES)[number]['id'];
