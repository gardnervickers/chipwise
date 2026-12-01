// Bracket dimensions are in mm, from cam/samples/make_samples.py. Every face,
// cut and edge uses the orthographic Iso camera from cam/web-next/viewport.js.
window.bracketSVG = function bracketSVG(state) {
  const camera = [1, -1.35, 1.05];
  const xy = Math.hypot(camera[0], camera[1]);
  const length = Math.hypot(...camera);
  const scale = 4.139;
  const ux = -camera[1] / xy * scale;
  const vx = camera[0] / xy * scale;
  const uy = camera[0] * camera[2] / (xy * length) * scale;
  const vy = camera[1] * camera[2] / (xy * length) * scale;
  const uz = xy / length * scale;
  const originY = z => 433.2 + (25 - z) * uz;
  const project = ([x, y, z]) => [683.95 + ux*x + vx*y, originY(z) + uy*x + vy*y];
  const xyPair = p => p.map(v => v.toFixed(2)).join(' ');
  const plane = z => `matrix(${ux} ${uy} ${vx} ${vy} 683.95 ${originY(z)})`;
  const silhouette = '#5e7082';
  const outline = (stroke, width) =>
    `stroke="${stroke}" stroke-width="${width}" vector-effect="non-scaling-stroke" stroke-linejoin="round"`;
  const face = (vertices, fill, border = 'none', width = 0.65) =>
    `<path d="M${vertices.map(v => xyPair(project(v))).join(' L')} Z" fill="${fill}" ${outline(border,width)}/>`;
  const plan = (d, z, fill, border = 'none', width = 0.65) =>
    `<path d="${d}" transform="${plane(z)}" fill="${fill}" ${outline(border,width)}/>`;

  // A corner runs between its visible silhouette and its tangent on the flat.
  // Sampling the exact radius here keeps adjoining cylindrical sides and bevels coincident.
  function arc(cx, cy, radius, z, from, to) {
    const count = Math.ceil(Math.abs(to - from) / 4);
    return Array.from({length:count + 1}, (_, i) => {
      const a = (from + (to - from) * i/count) * Math.PI/180;
      return [cx + radius*Math.cos(a), cy + radius*Math.sin(a), z];
    });
  }
  function roundSide(cx, cy, radius, top, from, to, fill) {
    return face([...arc(cx,cy,radius,top,from,to), ...arc(cx,cy,radius,0,to,from)], fill);
  }

  // Each bore is a clipped wall with the real floor projected at its depth.
  // A through hole this deep shows only its wall in this view. Counterbores
  // retain the smaller opening in the floor wherever that floor is visible.
  function bore(id, [x, y, z], radius, depth, innerRadius, feature) {
    const circle = (at, r, fill, stroke = 'none', width = 0.7) =>
      `<circle cx="${x}" cy="${y}" r="${r}" transform="${plane(at)}" fill="${fill}" ${outline(stroke,width)}/>`;
    return `<g class="${feature}">
      <clipPath id="${id}-mouth">${circle(z, radius, '#fff')}</clipPath>
      <g clip-path="url(#${id}-mouth)">
        ${circle(z, radius, 'var(--hole-wall,url(#bore-wall))')}
        ${depth === null ? '' : circle(z-depth, radius, 'var(--hole-floor,#96a5b5)', '#66778a')}
        ${innerRadius ? circle(z-depth, innerRadius, '#526275', '#526275') : ''}
      </g>
      ${circle(z, radius, 'none', 'var(--hole-edge,#546679)', 1.05)}
    </g>`;
  }

  const angle = Math.atan2(vx,ux) * 180/Math.PI;
  const front = '#78879a', stepWall = '#718196', bevel = '#a4b2c0';
  const outer = 'var(--outer-top-edges,none)';
  const exterior = `<g class="outside">
    ${roundSide(-52,-32,8,24,angle-180,-90,'url(#left-radius)')}
    ${face([[-52,-40,0],[52,-40,0],[52,-40,8],[50,-40,8],[50,-40,15],
           [30,-40,15],[30,-40,24],[-52,-40,24]],front)}
    ${roundSide(52,-32,8,8,-90,0,'url(#front-radius)')}
    ${face([[60,-32,0],[60,32,0],[60,32,8],[60,-32,8]],'#6b7b8f')}
    ${roundSide(52,32,8,8,0,angle,'#718195')}
  </g>`;

  const lowShelf = 'M50 -40 H52 A8 8 0 0 1 60 -32 V32 A8 8 0 0 1 52 40 H50 Z';
  const lowRim = 'M50 -40 H52 A8 8 0 0 1 60 -32 V32 A8 8 0 0 1 52 40 H50';
  const shelves = `<g class="shelf stepped-shelf">
    ${plan(lowShelf,8,'var(--shelf-floor,#9baabb)',silhouette)}
    <g class="outer-top-edges">${plan(lowRim,8,'none',outer,2.5)}</g>
    ${bore('shelf-front',[55,-25,8],3,null,0,'small-hole diameter-6')}
    ${bore('shelf-back',[55,25,8],3,null,0,'small-hole diameter-6')}
    ${face([[50,-40,8],[50,40,8],[50,40,15],[50,-40,15]],stepWall,silhouette)}
    ${plan('M30 -40 H50 V40 H30 Z',15,'var(--shelf-floor,#9baabb)',silhouette)}
    <g class="outer-top-edges">${plan('M30 -40 H50 M50 40 H30',15,'none',outer,2.5)}</g>
    ${[-20,0,20].map((y,i) => bore('tap-'+i,[38,y,15],2.1,12,0,'small-hole diameter-4-2')).join('')}
    ${face([[30,-40,15],[30,40,15],[30,40,24],[30,39,25],[30,-39,25],[30,-40,24]],
      'var(--shelf-wall,#748499)',silhouette)}
  </g>`;

  // The one-millimetre exterior chamfer stops at the open mouth on the left.
  function roundedBevel(cy, a, b) {
    return face([...arc(-52,cy,8,24,a,b),...arc(-52,cy,7,25,b,a)],bevel);
  }
  const topBevel = `
    ${face([[-52,-40,24],[30,-40,24],[30,-39,25],[-52,-39,25]],bevel)}
    ${roundedBevel(-32,180,270)}
    ${face([[-60,-32,24],[-60,-6,24],[-59,-6,25],[-59,-32,25]],bevel)}
    ${face([[-60,6,24],[-60,32,24],[-59,32,25],[-59,6,25]],bevel)}
    ${roundedBevel(32,90,180)}
    ${face([[-52,40,24],[30,40,24],[30,39,25],[-52,39,25]],bevel)}
  `;

  // Draw the real floor and visible rear wall first. The material in front
  // covers their hidden portions, including the lower edge of the rear wall.
  const pocket = `<g class="open-pocket">
    ${plan('M-60 -6 H-29 V6 H-60 Z',15,'var(--pocket-floor,#97a7b7)','var(--pocket-edge,#586b7f)')}
    ${face([[-60,6,15],[-29,6,15],[-29,6,25],[-59,6,25],[-60,6,24]],
          'var(--pocket-wall,#6d7e92)','var(--pocket-edge,#5b6d80)',1)}
  </g>`;
  const upper = 'M30 -39 V39 H-52 A7 7 0 0 1 -59 32 V6 H-29 V-6 H-59 V-32 A7 7 0 0 1 -52 -39 Z';
  const highRim = 'M30 39 H-52 A7 7 0 0 1 -59 32 V6 M-59 -6 V-32 A7 7 0 0 1 -52 -39 H30';
  // The circular pocket cuts a small gap in the back corner of the U.
  const pocketRim = 'M-59 6 H-29.3589 M-29 5.83485 V-6 H-59';
  const slot = 'M-17 22 H17 A3 3 0 0 1 17 28 H-17 A3 3 0 0 1 -17 22 Z';
  const slotFeature = `<g class="slot">
    <clipPath id="slot-mouth">${plan(slot,25,'white')}</clipPath>
    ${plan(slot,25,'var(--slot-wall,#718297)','var(--slot-edge,#607185)')}
    <g clip-path="url(#slot-mouth)">${plan(slot,21,'var(--slot-floor,#9eacbb)','#627487')}</g>
  </g>`;
  const upperSurface = `${plan(upper,25,'url(#top-face)',silhouette)}
    <g class="outer-top-edges">${plan(highRim,25,'none',outer,2.5)}</g>
    <g class="open-pocket">${plan(pocketRim,25,'none','var(--pocket-rim,none)',1.9)}</g>
    ${slotFeature}
    ${bore('round-pocket',[-25,15,25],10,6,0,'round-pocket')}
    ${bore('front-counterbore',[-30,-25,25],7.5,8,4.5,'round-pocket counterbore')}
    ${bore('right-counterbore',[10,-25,25],7.5,8,4.5,'round-pocket counterbore')}`;

  const cursor = (x,y) => `<path transform="translate(${x} ${y})"
    d="M0 0 1.1 19.5 6.1 14.6 10.3 22.5 14 20.5 9.7 12.7 16 11.9 Z"
    fill="#1b2829" stroke="white" stroke-width="1.8" stroke-linejoin="round"/>`;
  const hoverLabel = `<g>
    <path d="M514 319 L541 346 V375" fill="none" stroke="#4e6762" stroke-width="1.1"/>
    <rect x="301" y="287" width="248" height="32" rx="5" fill="#202929"/>
    <circle cx="315" cy="303" r="3" fill="#98dfcd"/>
    <text x="327" y="307.2" fill="#f1f7f4" font-size="12.5"
      font-family="-apple-system, BlinkMacSystemFont, 'Segoe UI', sans-serif">Open pocket · 31 × 12 mm · 10 deep</text>
  </g>`;
  const drillPoint = project([55,-25,8]);
  const pointer = state === 'secondary' ? cursor(...drillPoint) :
    state === 'hover' || state === 'selected' ? cursor(541,377) : '';
  const description = {add:'Bracket with two stepped shelves and an open pocket at the left.',
    hover:'The complete open pocket is highlighted under the pointer.',
    selected:'The open pocket is selected.',
    secondary:'Both Ø6 holes on the lower shelf are selected.'};
  return `<svg xmlns="http://www.w3.org/2000/svg" class="bracket-model is-${state}" width="100%" height="100%"
    viewBox="259 99 850 757" role="img" aria-label="${description[state]}">
    <defs>
      <linearGradient id="top-face" x2="1" y2=".35" gradientUnits="objectBoundingBox">
        <stop stop-color="#a0afc1"/><stop offset="1" stop-color="#90a0b4"/>
      </linearGradient>
      <linearGradient id="bore-wall"><stop stop-color="#718297"/><stop offset=".55" stop-color="#637589"/><stop offset="1" stop-color="#596a7d"/></linearGradient>
      <linearGradient id="left-radius"><stop stop-color="#8595a7"/><stop offset="1" stop-color="${front}"/></linearGradient>
      <linearGradient id="front-radius"><stop stop-color="${front}"/><stop offset="1" stop-color="#6b7b8f"/></linearGradient>
    </defs>
    ${exterior}${shelves}${topBevel}${pocket}${upperSurface}
    ${state === 'hover' ? hoverLabel : ''}${pointer}
  </svg>`;
};
