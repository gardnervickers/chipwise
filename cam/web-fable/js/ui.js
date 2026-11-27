// Small DOM helpers and wording. No framework.
const SVG = 'http://www.w3.org/2000/svg';

export function h(tag, props, ...children) {
  const [name, ...classes] = tag.split('.');
  const node = document.createElement(name || 'div');
  if (classes.length) node.className = classes.join(' ');
  for (const [key, value] of Object.entries(props || {})) {
    if (value == null || value === false) continue;
    if (key.startsWith('on')) node.addEventListener(key.slice(2).toLowerCase(), value);
    else if (key === 'class') node.className += ' ' + value;
    else if (key === 'style' && typeof value === 'object') Object.assign(node.style, value);
    else if (key in node && key !== 'list') node[key] = value;
    else node.setAttribute(key, value === true ? '' : value);
  }
  for (const child of children.flat(Infinity)) {
    if (child == null || child === false) continue;
    node.append(child.nodeType ? child : document.createTextNode(String(child)));
  }
  return node;
}

const paths = {
  undo: 'M9 14 4 9l5-5M4 9h10a6 6 0 0 1 0 12h-3',
  redo: 'm15 14 5-5-5-5M20 9H10a6 6 0 0 0 0 12h3',
  play: 'M7 4.5v15l12-7.5z',
  pause: 'M7 5h3.5v14H7zM13.5 5H17v14h-3.5z',
  close: 'M6 6l12 12M18 6 6 18',
  check: 'm5 12.5 4.5 4.5L19 7.5',
  alert: 'M12 8v5m0 3.5v.01M12 3 2.5 20h19z',
  info: 'M12 11v6m0-9.5v.01M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18z',
  sun: 'M12 17a5 5 0 1 0 0-10 5 5 0 0 0 0 10zM12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5',
};
export function icon(name, filled = name === 'play' || name === 'pause') {
  const svg = document.createElementNS(SVG, 'svg');
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('fill', filled ? 'currentColor' : 'none');
  svg.setAttribute('stroke', filled ? 'none' : 'currentColor');
  svg.setAttribute('stroke-width', '1.8');
  svg.setAttribute('stroke-linecap', 'round');
  svg.setAttribute('stroke-linejoin', 'round');
  const path = document.createElementNS(SVG, 'path');
  path.setAttribute('d', paths[name]);
  svg.append(path);
  return svg;
}

export function clock(seconds) {
  if (!Number.isFinite(seconds)) return '–';
  const s = Math.max(0, Math.round(seconds));
  const hours = Math.floor(s / 3600);
  const minutes = Math.floor(s % 3600 / 60);
  const rest = String(s % 60).padStart(2, '0');
  return hours ? `${hours}:${String(minutes).padStart(2, '0')}:${rest}` : `${minutes}:${rest}`;
}
export function duration(seconds) {
  const minutes = Math.round(seconds / 60);
  if (minutes < 1) return `${Math.round(seconds)} s`;
  return minutes >= 60 ? `${Math.floor(minutes / 60)} h ${minutes % 60} min` : `${minutes} min`;
}
export const trim = (value, digits = 2) => Number.isFinite(+value) ? String(+(+value).toFixed(digits)) : String(value ?? '');

// Plain words for parameter keys. Anything unknown is spaced out from its key.
const labels = {
  rpm: 'Spindle', feed: 'Feed', plunge: 'Plunge', stepdown: 'Stepdown', stepover: 'Stepover',
  leaveWalls: 'Leave on walls', leaveFloors: 'Leave on floors', stickout: 'Stickout', strategy: 'Strategy',
  cutDirection: 'Direction', radialEngagementPct: 'Engagement', thin_wall_mm: 'Thin wall', clearance: 'Clearance',
  retract: 'Retract', floorZ: 'Floor Z', totalDepth: 'Depth', pattern: 'Pattern', passAngle: 'Pass angle',
  linking: 'Linking', passes: 'Passes', peck: 'Peck', depth: 'Depth', depthZ: 'Depth Z', holdingTabs: 'Holding tabs',
  breakthrough: 'Breakthrough', tapMode: 'Tap mode', pitch: 'Pitch', thread: 'Thread', ra: 'Surface Ra',
  chamferWidth: 'Chamfer width', angle: 'Angle', finishStrategy: 'Finish strategy',
};
export const labelFor = (key) => labels[key]
  || key.replace(/_mm$/, '').replace(/_/g, ' ').replace(/([a-z])([A-Z])/g, '$1 $2').replace(/^./, (c) => c.toUpperCase());

export const choices = {
  cutDirection: ['climb', 'conventional'],
  pattern: ['parallel', 'zigzag', 'offset'],
  linking: ['oneWay', 'zigzag'],
  tapMode: ['floating', 'rigid'],
};
export const problemTitle = {
  left: 'Material left on the part', gouge: 'Cuts into the part', collision: 'Collision',
  fixture: 'Hits a fixture', holder: 'Holder contact', rapid_into_stock: 'Rapid move through stock',
  limit: 'Outside machine limits',
};
export const sentence = (text) => String(text || '').replace(/^./, (c) => c.toUpperCase());
