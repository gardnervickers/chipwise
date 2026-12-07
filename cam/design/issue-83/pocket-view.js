// Design preview in setup XY, with one SVG unit per millimetre.
// The screen's positive Y direction is downward. The origin for the width is the left pocket wall.
(() => {
  const width = 80, height = 60, cornerX = 46, cornerY = 34;
  const toolRadius = 3;
  const boss = {x: 21, y: 27, r: 8};
  const sketch = {x0: -4, y0: -4, x1: 40, y1: 64};
  const sketchPath = `M${sketch.x0} ${sketch.y0}H${sketch.x1}V${sketch.y1}H${sketch.x0}Z`;
  const floorPath = 'M0 0H46V34H80V60H0Z';

  function horizontalPasses(state) {
    const segments = [];
    for (let y = toolRadius; y <= height - toolRadius; y += 3) {
      let lo = toolRadius, hi = width - toolRadius;
      // Offset the reentrant corner by the actual disc radius.
      if (y <= cornerY) hi = cornerX - toolRadius;
      else if (y < cornerY + toolRadius) {
        hi = cornerX - Math.sqrt(toolRadius ** 2 - (y - cornerY) ** 2);
      }
      if (state.limit) {
        if (y < sketch.y0 + toolRadius || y > sketch.y1 - toolRadius) continue;
        lo = Math.max(lo, sketch.x0 + toolRadius);
        hi = Math.min(hi, sketch.x1 - toolRadius);
      }
      if (hi <= lo) continue;
      const dy = y - boss.y;
      const keep = boss.r + toolRadius;
      const dx = Math.abs(dy) < keep ? Math.sqrt(keep ** 2 - dy ** 2) : 0;
      const intervals = dx ? [[lo, Math.min(hi,boss.x-dx)],[Math.max(lo,boss.x+dx),hi]] : [[lo,hi]];
      for (const [a,b] of intervals) if (b > a) segments.push({a,b,y});
    }
    return segments;
  }

  window.renderPocketView = function(element, state, onPick) {
    const active = state.active;
    const editingEdges = active === 'edges';
    const showCut = state.floor && !editingEdges;
    const passes = showCut ? horizontalPasses(state) : [];
    const passesPath = passes.map(({a,b,y}) => 'M'+a.toFixed(4)+' '+y+'H'+b.toFixed(4)).join('');
    const showSketch = !editingEdges && state.limit || active === 'outline';
    // The center of the illustrated pass end is three millimetres from the effective wall.
    const sample = passes.find(p => p.y === 48);
    const markerX = sample && sample.b;
    const role = (key, label) => active === key
      ? 'data-pick="'+key+'" class="pocket-pick" tabindex="0" role="button" aria-label="'+label+'"'
      : 'aria-hidden="true"';
    const callout = (x,y,w,label) => `<g transform="translate(${x} ${y})">
      <rect x="${-w/2}" y="-2.3" width="${w}" height="4.6" rx=".8" fill="#10293c" stroke="#d7efff" stroke-width=".24"/>
      <text class="pick-label" text-anchor="middle" y=".83">${label}</text></g>`;
    const previousPick = element.contains(document.activeElement) ? document.activeElement.dataset.pick : null;
    const outerEdges = [
      ['M0 0H46', 'Top wall'], ['M46 0V34', 'Notch vertical wall'],
      ['M46 34H80', 'Notch horizontal wall'], ['M80 34V60', 'Right wall'],
      ['M80 60H0', 'Bottom wall'], ['M0 60V0', 'Left wall']
    ];
    const edgeButton = (id, shape, name, outer) => {
      const selected = state.edges?.includes(id) ?? false;
      return `<g class="pocket-pick ${outer ? 'outer-edge' : 'island-edge'}" tabindex="0" role="button"
        aria-label="${name}" aria-pressed="${selected}" data-pick="edge-${id}">
        <${shape} fill="none" stroke="transparent" stroke-width="3.5"/>
        <${shape} class="rim-ink" pointer-events="none" fill="none"
          stroke="${selected ? '#90f6ff' : '#25485e'}" stroke-width="${selected ? .92 : .48}"/>
      </g>`;
    };
    const edges = editingEdges ? outerEdges.map(([path,name], id) =>
      edgeButton(id, `path d="${path}"`, name, true)).join('') +
      edgeButton(6, 'circle cx="21" cy="27" r="8"', 'Circular island rim', false) : '';
    element.innerHTML = `<svg viewBox="-14 -14 109 88" preserveAspectRatio="xMidYMid meet" width="100%" height="100%" xmlns="http://www.w3.org/2000/svg" role="group" aria-label="Top view of the 80 by 60 millimetre L-shaped pocket with a circular island">
      <style>
        .pocket-pick { cursor:crosshair; outline:none }
        .pocket-pick:is(:hover,:focus-visible) .rim-ink,
        .chain-edges:has(.outer-edge:is(:hover,:focus-visible)) .outer-edge .rim-ink {stroke:#fff1a4;stroke-width:1}
        .pick-label {font:600 2.65px 'Barlow',system-ui,sans-serif;fill:#f5fbff}
        .pocket-pick:hover .pick-outline,.pocket-pick:focus-visible .pick-outline {stroke:#fff8bb;stroke-width:.9;opacity:1}
        .pocket-note {font:2.1px 'JetBrains Mono',monospace;fill:#dfecfa;paint-order:stroke;stroke:#173454;stroke-width:.5;stroke-linejoin:round;pointer-events:none}
      </style>
      <defs>
        <linearGradient id="p-metal" x2=".85" y2="1" gradientUnits="objectBoundingBox"><stop stop-color="#dae2e6"/><stop offset=".43" stop-color="#aebcc5"/><stop offset="1" stop-color="#778e9f"/></linearGradient>
        <linearGradient id="p-bed" x2=".35" y2="1"><stop stop-color="#536e80"/><stop offset="1" stop-color="#8396a2"/></linearGradient>
        <linearGradient id="p-boss" x2=".8" y2="1"><stop stop-color="${showCut?'#f4cf91':'#edf1ed'}"/><stop offset="1" stop-color="${showCut?'#bf8c47':'#93a7b4'}"/></linearGradient>
        <pattern id="p-grain" width="1.1" height="1.1" patternUnits="userSpaceOnUse" patternTransform="rotate(16)"><path d="M0 0H1.1" stroke="#fff" stroke-width=".11" opacity=".22"/></pattern>
        <clipPath id="p-floor-shape"><path d="${floorPath}"/></clipPath>
      </defs>
      <rect x="-5" y="-3.9" width="90" height="70" rx="1" fill="#07182a" opacity=".65"/>
      <rect x="-5" y="-5" width="90" height="70" rx=".8" fill="url(#p-metal)" stroke="#c6d5de" stroke-width=".4"/>
      <rect x="-4.6" y="-4.6" width="89.2" height="69.2" rx=".6" fill="url(#p-grain)" stroke="#596e7c" stroke-width=".23"/>
      <g ${role('floor','Pick L-shaped pocket floor')}>
        <path d="${floorPath}" fill="url(#p-bed)" stroke="#213847" stroke-width=".6"/>
        <g clip-path="url(#p-floor-shape)" pointer-events="none">
          <path d="${floorPath}" fill="none" stroke="#273b4a" stroke-width="2.4" opacity=".42"/>
          ${showCut ? `<rect x="0" y="0" width="${state.limit?sketch.x1:width}" height="60" fill="#1599cd" opacity=".43"/>` : ''}
          <path d="M0 60V0H46 M46 34H80" fill="none" stroke="#324757" stroke-width="1.2"/>
          <path d="M0 60H80V34 M46 34V0" fill="none" stroke="#d2dee2" stroke-width=".85"/>
        </g>
        <path class="pick-outline" d="${floorPath}" fill="none" stroke="#8ce1ff" stroke-width=".5" opacity="${showCut || active === 'floor' ? .96 : .12}"/>
        ${active === 'floor' ? callout(49,47,18,'Pick pocket') : ''}
      </g>
      ${passes.length ? `<path pointer-events="none" d="${passesPath}" stroke="#b4f3ff" stroke-width=".34" stroke-linecap="round" fill="none"/>` : ''}
      ${showCut ? `<circle cx="${boss.x}" cy="${boss.y}" r="${boss.r+toolRadius}" fill="none" stroke="#f9cd88" stroke-dasharray=".8 .65" stroke-width=".36" pointer-events="none"/>` : ''}
      <g aria-hidden="true">
        <circle cx="21" cy="27.4" r="8" fill="#435663"/>
        <circle cx="21" cy="27" r="8" fill="url(#p-boss)" stroke="#455c69" stroke-width=".32"/>
        <circle cx="21" cy="27" r="7.8" fill="url(#p-grain)" stroke="#f4f2df" stroke-width=".18"/>
        <circle class="pick-outline" cx="21" cy="27" r="8" fill="transparent" stroke="#ffcb72" stroke-width=".58" opacity="${showCut ? 1 : .05}"/>
      </g>
      ${editingEdges ? `<g class="${state.chain ? 'chain-edges' : 'single-edges'}">${edges}</g>` : ''}
      ${showSketch ? `<g ${role('outline','Select prepared half-pocket sketch outline')}>
        <path d="${sketchPath}" fill="none" stroke="transparent" stroke-width="4"/>
        <path class="pick-outline" d="${sketchPath}" fill="none" stroke="#502d21" stroke-width="1.15"/>
        <path d="${sketchPath}" fill="none" stroke="#ffcf87" stroke-width=".56" stroke-dasharray="${state.limit ? 'none' : '1.65 .65'}"/>
        ${active === 'outline' ? callout(40,13,25,'Pick outline') : ''}
      </g>` : ''}
      ${sample ? `<g pointer-events="none"><circle cx="${markerX}" cy="${sample.y}" r="3" fill="#fff" fill-opacity=".18" stroke="#fff" stroke-width=".4"/><path d="M${markerX-1} ${sample.y}h2m-1 -1v2" fill="none" stroke="#fff" stroke-width=".3"/></g>` : ''}
      <g pointer-events="none" stroke="#a5bfda" stroke-width=".23" fill="none"><path d="M0 65v4m80-4v4M0 68H80"/><path d="m0 68 1.4-.55v1.1z M80 68l-1.4-.55v1.1z" fill="#a5bfda"/></g>
      <text class="pocket-note" x="40" y="71.3" text-anchor="middle">80 mm</text>
    </svg>`;
    for (const target of element.querySelectorAll('[data-pick]')) {
      if (target.dataset.pick === previousPick) target.focus({preventScroll:true});
      const select = () => onPick(target.dataset.pick);
      target.addEventListener('click', select);
      target.addEventListener('keydown', event => {
        if (event.key === 'Enter' || event.key === ' ') {
          event.preventDefault();
          select();
        }
      });
    }
  };
})();
