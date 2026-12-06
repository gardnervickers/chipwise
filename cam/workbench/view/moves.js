// Move types, as the server names them, with the colour their path is drawn
// in and the word the playback bar shows for them.
import * as THREE from 'three';

export const MOVES = {
  cut:{label:'Cutting', color:0xdff0ff},
  rapid:{label:'Rapid', color:0x4a6a99},
  lead:{label:'Lead in/out', color:0x7ee2a8},
  ramp:{label:'Ramp', color:0xc49bff},
  plunge:{label:'Plunge', color:0xff8fd0},
  link:{label:'Link', color:0x5fc9c2},
  retract:{label:'Retract', color:0x8f88d8},
};

const colors = new Map(Object.entries(MOVES).map(([name, {color}]) => [name, new THREE.Color(color)]));
const OTHER = new THREE.Color(MOVES.cut.color);

export const moveColor = (name) => colors.get(name) ?? OTHER;
export const moveLabel = (name) => MOVES[name]?.label ?? '';
export const moveCss = (name) => `#${(MOVES[name]?.color ?? MOVES.cut.color).toString(16).padStart(6, '0')}`;
