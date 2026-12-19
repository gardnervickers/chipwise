// Move types, as the server names them, with the colour their path is drawn
// in, whether they belong to the travel overlay, and their playback label.
// Light, saturated colours read over the grey part, blue, orange and purple
// picks, the stock and the navy background; rapids stay the quietest.
import * as THREE from 'three';

export const MOVES = {
  cut:{label:'Cutting', color:0xffdf45},
  rapid:{label:'Rapid', color:0xa8b5c9, travel:true},
  lead:{label:'Lead in/out', color:0x50f5b4},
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
