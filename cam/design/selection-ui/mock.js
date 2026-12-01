/* Shared shell for the static mockups. Mirrors the DOM that cam/web-next renders. */
(function () {
  const OPS = [
    {n:1, name:'Face stock', time:'1:05', meta:'T31 · 25 mm aluminum face mill', g:'✓'},
    {n:2, name:'Rough stock', time:'0:00', meta:'T7 · 12 mm 3-flute flat end mill', g:'–', why:'No roughing strategy yet', quiet:true},
    {n:3, name:'Parallel surface finish', time:'0:00', meta:'T10 · 6 mm corner-radius', g:'!', why:'Stock in the way at entry'},
    {n:4, name:'Waterline finish — steep walls', time:'0:00', meta:'T9 · 6 mm 2-flute ball end mill', g:'!', why:'Stock in the way at entry'},
    {n:5, name:'Dome top and dish', time:'14:12', meta:'T10 · 6 mm 3-flute corner-radius end mill, R1', g:'✓'},
    {n:6, name:'Mill outside profile', time:'3:56', meta:'T7 · 12 mm 3-flute flat end mill', g:'✓'},
  ];
  const op = (o, sel) => `<li><button class="op ${sel ? 'sel' : ''}"><span class="row-status ${o.g === '!' ? 'attention' : ''}">${o.g}</span>
    <span class="name">${o.ph ? '<i class="ph-mark" title="Playhead is here"></i>' : ''}${o.name}</span><span class="time">${o.time}</span>
    <span class="meta ${o.why ? (o.quiet ? 'quiet' : 'why-line') : ''}">${o.why || o.meta}</span></button></li>`;
  window.shell = function ({sel, ops = {}, ready, vp, scene = '', inspector, view = 'Iso', total = '19:14', review, merged, readyState = 'blocked', dock = '', summary, setupSel, caption}) {
    const list = OPS.map((o) => op({...o, ...ops[o.n]}, o.n === sel)).join('');
    document.body.innerHTML = `<div class="app" data-step="paths">
    <header class="topbar"><div class="identity"><span class="brand-mark"><i></i><i></i><i></i></span><strong class="brand">Chipwise</strong><span class="file-name">mold.step</span><a class="btn small link">Lab</a></div>
      <nav class="stepper"><button>Job setup</button><button aria-current="step">Toolpaths</button>${merged ? '' : '<button>Simulate</button>'}<button>Post</button></nav>
      <div class="job-tools"><div role="group"><button class="btn small">Undo</button><button class="btn small" disabled>Redo</button></div><details class="popover job-menu"><summary>Job menu</summary></details></div></header>
    <div class="ready" data-state="${readyState}"><span class="readiness-mark"></span><span>${ready || 'Posting blocked · 3 operations · 4 notes'}</span><button class="btn text-action">Readiness details</button></div>
    <aside class="panel tree"><header class="list-head"><h1>Toolpaths</h1><p>${summary || `6 operations · ${total} total`}</p></header>
      <div class="pbody op-list"><section>${merged ? `<button class="op setup-row ${setupSel ? 'sel' : ''}"><span class="name">Setup 1 <span>· Top (vise)</span></span><span class="time">${total}</span></button>` : '<div class="setup-label"><h3>Setup 1 <span>· Top (vise)</span></h3><button class="btn overflow">Actions</button></div>'}<ul class="ops">${list}</ul></section></div>
      <div class="tree-foot"><button class="btn small">+ Add operation…</button> <button class="btn text-action">${setupSel ? 'Setup actions' : 'Operation actions'}</button></div></aside>
    <main class="view${merged ? ' merged' : ''}"><div id="scene"><img src="assets/${vp}.jpg" alt=""></div><div id="view-controls">
      <div class="scene-toolbar"><div class="scene-tools"><details class="popover"><summary>${merged ? 'Display' : 'Geometry'}</summary></details><details class="popover"><summary>Layers</summary></details></div><div class="scene-tools"><details class="popover"><summary>View · ${view}</summary></details></div></div>
      ${scene}${review ? `<div class="review">${review}</div>` : ''}
      <div class="scene-caption">${caption || '<span>110 × 80 × 35 mm</span><span>G54 · origin</span>'}</div></div>${dock}</main>
    <aside class="panel insp">${inspector}</aside></div>`;
  };
  window.row = (k, v, cls = '') => `<button class="sel-row"><span>${k}</span><b class="${cls}">${v}</b></button>`;
  window.field = (k, v, unit = '', ph = '') => `<div class="f"><label>${k}</label><div class="ctl"><input value="${v}" placeholder="${ph}"><span class="unit">${unit}</span></div></div>`;
  window.need = (t) => `<span class="need">${t}</span>`;
  window.lab = (x, y, t, cls = '') => `<div class="lab ${cls}" style="left:${x}px;top:${y}px">${t}</div>`;
  window.heading = (n, name, status, cls) => `<header class="op-heading"><div class="op-caption"><span>Operation ${n}</span><span class="op-status ${cls}">${status}</span></div><h2>${name}</h2></header>`;
  window.tool = (t) => `<div class="f"><label for="op-tool">Tool</label><div class="ctl"><select id="op-tool"><option>${t}</option></select></div></div>`;
  window.taskHead = (back, name) => `<header class="task-head"><button class="back">${back}</button><h2>${name}</h2></header>`;
  window.taskFoot = (delta, primary, disabled) => `<footer class="task-foot"><p class="delta">${delta}</p><div class="actions"><button class="btn">Cancel</button><button class="btn primary" ${disabled ? 'disabled' : ''}>${primary}</button></div></footer>`;
  const cutter = (cx) => `<circle cx="${cx}" cy="16" r="7" fill="#f2c87933" stroke="#f2c879" stroke-width="1.2"/><circle cx="${cx}" cy="16" r="1.3" fill="#f2c879"/>`;
  const diagram = (cx, dashed) => `<svg viewBox="0 0 46 32"><path d="M0 2H26V30H0Z" fill="#5aa9ff1f"/><path d="M26 1V31" stroke="#5aa9ff" stroke-width="1.6"/>${dashed ? `<path d="M${dashed} 1V31" stroke="#5aa9ff" stroke-dasharray="2 2"/>` : ''}${cutter(cx)}</svg>`;
  window.modeList = (picked, tags = true) => [
    ['Cutter inside', 'Whole cutter stays in. Walls keep a ridge.', 19, 'inside'],
    ['Centre inside', 'Cutter may overhang by its radius.', 26, 'centre'],
    ['Follow line', 'Cut along the boundary at depth.', 26, 'on'],
    ['Cutter outside', 'Whole cutter stays out of the loop.', 33, 'outside'],
  ].map(([t, d, x, id]) => `<button class="mode" role="radio" aria-checked="${id === picked}">${id === 'on' ? `<svg viewBox="0 0 46 32"><path d="M0 2H26V30H0Z" fill="#5aa9ff1f"/><path d="M26 1V31" stroke="#f2c879" stroke-width="2"/>${cutter(26)}</svg>` : diagram(x, id === 'centre' ? null : null)}<span><strong>${t}${tags && id !== 'centre' ? ' ' + need('server') : ''}</strong><small>${d}</small></span></button>`).join('');
  // Timeline, screens 08 and up. Bands are the mold sample's real simulation: 0-58-902-1130 s.
  const OPBANDS = [['Face stock', 0, 58, '#5aa0f2'], ['Dome top and dish', 58, 902, '#45c06f'], ['Mill outside profile', 902, 1130, '#e0a12f']];
  window.DOME = [['Dome top and dish', 0, 844, '#45c06f']];
  window.dockBar = function ({at = 0, total = 1130, bands = OPBANDS, time, state = '25×', markers = [], playing, off, stale}) {
    const p = (x) => `${(100 * x / total).toFixed(2)}%`, dead = off || stale ? 'disabled' : '';
    return `<section class="tl ${stale ? 'stale' : ''} ${off ? 'off' : ''}"><div class="tl-row"><span class="tl-keys"><button class="tl-play" ${dead} aria-label="${playing ? 'Pause' : 'Play'}">${playing ? '<i class="pause"></i>' : '<i class="go"></i>'}</button><button class="tl-step" ${dead} aria-label="Previous move">‹</button><button class="tl-step" ${dead} aria-label="Next move">›</button></span>
      <div class="tl-track">${bands.map(([n, a, b, c]) => `<span class="tl-band" title="${n}" style="left:${p(a)};width:calc(${p(b - a)} - 2px);background:${c}"></span>`).join('')}
      ${markers.map(([t, cls, on]) => `<span class="sim-marker btn ${cls}" ${on ? 'aria-pressed="true"' : ''} style="--position:${p(t)}"></span>`).join('')}
      ${dead ? '' : `<i class="tl-head" style="left:${p(at)}"></i>`}</div><span class="tl-time">${time}</span><span class="tl-state">${state}</span></div></section>`;
  };
  window.problem = (n, name, why, on) => `<button class="prob ${on || ''}"><span>${n}</span><b>${name}</b><small>${why}</small></button>`;
  window.setupInsp = (status, cls, problems, starts = 'Stock box 114 × 84 × 37') => heading('', '', '', '').replace(/<header.*header>/s, `<header class="op-heading"><div class="op-caption"><span>Setup 1</span><span class="op-status ${cls}">${status}</span></div><h2>Top (vise)</h2></header>`) + `<div class="pbody op-inspector">
    <div class="facts"><div><span>Starts from</span><b>${starts}</b></div><div><span>Work offset</span><b>G54, stock top, front left</b></div><div><span>Workholding</span><b>Vise, 6 mm grip</b></div><div><span>Cycle time</span><b>19:14, 24 s tool changes</b></div></div>
    <section class="sect"><h3>Problems</h3>${problems}</section>
    <section class="sect"><button class="btn small">Edit in Job setup</button></section></div>`;
}());
