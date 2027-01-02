// The pages about what Maximus can do, in the order in which they lead from one to the next.
import editor from './assets/editor-yard.jpg';
import models from './assets/card-models.jpg';
import wood from './assets/editor-wood.jpg';
import mountains from './assets/editor-mountains.jpg';
import film from './assets/forest.jpg';
import nodes from './assets/nodes.jpg';
import harbor from './assets/harbor.jpg';
import cameras from './assets/card-cameras.jpg';
import code from './assets/code.jpg';
import physics from './assets/card-physics.jpg';
import animation from './assets/card-animation.jpg';
import sound from './assets/card-mixer.jpg';
import worlds from './assets/peaks.jpg';
import tools from './assets/editor-agents.jpg';

export const GROUPS = ['Build', 'Light and film', 'Play', 'And more'] as const;
export const FEATURES = [
  { id: 'editor', group: 'Build', picture: editor, name: 'The editor', line: 'Build, light and play a scene in one window.' },
  { id: 'models', group: 'Build', picture: models, name: 'Models', line: 'Bring in glTF and FBX files, or shape your own.' },
  { id: 'procedural-generation', group: 'Build', picture: wood, name: 'Procedural generation', line: 'Write the rules of a forest, and the forest grows by them.' },
  { id: 'landscapes', group: 'Build', picture: mountains, name: 'Landscapes', line: 'Mountains, valleys and rivers, carved by water.' },
  { id: 'light', group: 'Light and film', picture: film, name: 'Light', line: 'Realtime while you work, path traced for the final picture.' },
  { id: 'materials', group: 'Light and film', picture: nodes, name: 'Materials', line: 'Connect nodes and watch the surface change.' },
  { id: 'effects', group: 'Light and film', picture: harbor, name: 'Water, weather and fire', line: 'Waves, mist, clouds, rain, snow, smoke, fire and sparks.' },
  { id: 'cameras', group: 'Light and film', picture: cameras, name: 'Cameras and film looks', line: 'Real lenses, film colors and pictures of any size.' },
  { id: 'game-code', group: 'Play', picture: code, name: 'Game code', line: 'Rules in Rust that compile while you type.' },
  { id: 'physics', group: 'Play', picture: physics, name: 'Physics', line: 'Let things fall and crash, and let whole buildings collapse.' },
  { id: 'animation', group: 'Play', picture: animation, name: 'Animation and characters', line: 'Keys on a timeline, and characters that walk and run.' },
  { id: 'sound', group: 'Play', picture: sound, name: 'Sound', line: 'Sounds with a place, a Mixer, and music on the beat.' },
  { id: 'large-worlds', group: 'And more', picture: worlds, name: 'Large worlds', line: 'Detail up close, and speed far away.' },
  { id: 'ai-tools', group: 'And more', picture: tools, name: 'AI tools', line: 'Let an AI build in the editor with you.' },
] as const;
export type Id = (typeof FEATURES)[number]['id'];
