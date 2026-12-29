// Move types, as the server names them, with the colour their path is drawn
// in, whether they belong to the travel overlay, and their playback label.
import * as THREE from 'three';

export const MOVES = {
  cut:{label:'Cutting', color:0x77ffce},
  rapid:{label:'Rapid', color:0xeeb785, travel:true},
  lead:{label:'Lead in/out', color:0xffdf70},
  ramp:{label:'Ramp', color:0xd6a2ff},
  plunge:{label:'Plunge', color:0xff89bc},
  link:{label:'Link', color:0x49deda, travel:true},
  retract:{label:'Retract', color:0xb3abff, travel:true},
};

const colors = new Map(Object.entries(MOVES).map(([name, {color}]) => [name, new THREE.Color(color)]));
const OTHER = new THREE.Color(MOVES.cut.color);

export const moveColor = (name) => colors.get(name) ?? OTHER;
export const moveLabel = (name) => MOVES[name]?.label ?? '';
export const moveCss = (name) => `#${(MOVES[name]?.color ?? MOVES.cut.color).toString(16).padStart(6, '0')}`;
