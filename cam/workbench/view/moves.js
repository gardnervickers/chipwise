// Move types, as the server names them, with the colour their path is drawn
// in and the word the playback bar shows for them. The colours are light and
// saturated so each reads over the grey part, the blue, orange and purple
// picks, the stock and the navy background; rapids stay the quietest.
import * as THREE from 'three';

export const MOVES = {
  cut:{label:'Cutting', color:0xffdf45},
  rapid:{label:'Rapid', color:0xa8b5c9},
  lead:{label:'Lead in/out', color:0x50f5b4},
  ramp:{label:'Ramp', color:0xd6a2ff},
  plunge:{label:'Plunge', color:0xff89bc},
  link:{label:'Link', color:0x49deda},
  retract:{label:'Retract', color:0xb3abff},
};

const colors = new Map(Object.entries(MOVES).map(([name, {color}]) => [name, new THREE.Color(color)]));
const OTHER = new THREE.Color(MOVES.cut.color);

export const moveColor = (name) => colors.get(name) ?? OTHER;
export const moveLabel = (name) => MOVES[name]?.label ?? '';
export const moveCss = (name) => `#${(MOVES[name]?.color ?? MOVES.cut.color).toString(16).padStart(6, '0')}`;
