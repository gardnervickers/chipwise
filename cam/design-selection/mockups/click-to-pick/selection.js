// Each HTML file opens on a repeatable frame. Pointer input takes over from
// the illustrated cursor, using the visible STEP face under the real pointer.
(() => {
  const frames = {
    '1-empty':     { op:'adaptive' },
    '2-hover':     { op:'adaptive', preview:'pocket', cursor:'pocket', tag:true },
    '3-picked':    { op:'adaptive', picks:['pocket'], cursor:'pocket' },
    '4-two-picks': { op:'adaptive', picks:['pocket','slot'], preview:'pocket', chip:'pocket' },
    '5-drill':     { op:'drill', picks:['hole1'], cursor:'hole1' },
    '6-chamfer':   { op:'chamfer', preview:'chain', cursor:'chain', tag:true },
    '7-no-op':     { picks:['pocket'], cursor:'pocket' },
  };
  const icons = {
    pocket:'M2 3h12v10H2v-3h7V6H2Z', slot:'M4 5h8a3 3 0 0 1 0 6H4a3 3 0 0 1 0-6Z',
    hole:'M14 7.5a6 6 0 1 1-12 0a6 6 0 0 1 12 0ZM10.2 7.5a2.2 2.2 0 1 1-4.4 0a2.2 2.2 0 0 1 4.4 0Z',
    chain:'M2 3v7a3 3 0 0 0 3 3h9', face:'M1.5 8 8 3.5 14.5 8 8 12.5Z',
  };
  const icon = kind => `<svg class="feature-icon" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round" aria-hidden="true"><path d="${icons[kind]}"/></svg>`;
  const items = {
    pocket:{name:'Open pocket 31×12', tag:'Open pocket 31×12×10 mm', icon:'pocket'},
    slot:{name:'Slot 40×6', tag:'Slot 40×6×4 mm', icon:'slot'},
    round:{name:'Round pocket Ø20', tag:'Round pocket Ø20 · 6 mm deep', icon:'hole'},
    chain:{name:'Outer top edge chain', icon:'chain'},
  };
  for (const [ids, dia, tag] of [
    [['hole1','hole2'],'6','8 mm through'], [['small1','small2','small3'],'4.2','12 mm deep'],
    [['counter1','counter2'],'9','Ø15 counterbore'],
  ]) {
    for (const id of ids) items[id] = {name:`Ø${dia} hole`, tag:`Ø${dia} hole · ${tag}`, icon:'hole', dia};
  }
  for (const [id, label] of [['pocket','Pocket floor'],['slot','Slot floor'],['round','Round pocket floor']]) {
    items[id + '-floor'] = {name:label, icon:'face'};
  }
  const operations = {
    adaptive:{title:'Adaptive pocket', field:'Pockets', noun:'pocket', empty:'Whole part', help:'Click a pocket floor or wall.', invalid:'Not a pocket — click a pocket floor or wall.'},
    drill:{title:'Drill', field:'Holes', noun:'hole', empty:'No holes selected', help:'Click a hole wall or rim.', invalid:'Not a hole — click a hole wall or rim.'},
    chamfer:{title:'Chamfer', field:'Edges', noun:'chain', empty:'No edges selected', help:'Click an edge to follow its chain.', invalid:'Not an edge — click an outer top edge.'},
    floor:{title:'Finish floor', field:'Faces', noun:'face', empty:'No faces selected', help:'Click a pocket floor.', invalid:'Not a floor — click a pocket floor.'},
    face:{title:'Face stock', field:'Top face', noun:'face', empty:'Automatic', help:'Click the top face.', invalid:'Click the top face of the part.'},
    finish:{title:'3D finishing', field:'Faces', noun:'face', empty:'Whole part', help:'Click a face to finish.', invalid:'Click a face on the part.'},
  };
  const frame = frames[document.body.dataset.frame];
  let op = frame.op;
  const picks = new Set(frame.picks || []);
  const axis = new Set();
  let activeField = 'geometry';
  const activePicks = () => activeField === 'axis' ? axis : picks;
  const axisSpec = {field:'Tool axis', noun:'face', empty:'Automatic', help:'Click a flat face to set the tool axis.', invalid:'Click a flat face to set the tool axis.'};
  let preview = frame.preview || null;
  let posed = true;
  const el = id => document.getElementById(id);
  const scene = el('scene'), inspector = el('inspector'), tag = el('cursor-tag');
  const pocketIds = ['pocket','slot','round'];
  const selectedLabel = () => `${picks.size} ${operations[op].noun}${picks.size === 1 ? '' : 's'}`;
  function item(id) {
    if (items[id]) return items[id];
    const name = {'face-11':'Top face','face-26':'Upper shoulder','face-28':'Lower shoulder'}[id] || 'Face';
    return {name, icon:'face'};
  }

  function renderScene() {
    scene.innerHTML = Bracket.svg({picked:[...picks, ...axis], hover:preview});
  }
  function setPreview(id) {
    if (id === preview) return;
    preview = id;
    renderScene();
  }
  function hidePose() {
    if (!posed) return;
    posed = false;
    el('preview-pointer').setAttribute('hidden', '');
    tag.hidden = true;
    inspector.querySelector('.located')?.classList.remove('located');
    setPreview(null);
  }

  function remainingHoles(id) {
    const dia = item(id).dia;
    return dia ? Object.keys(items).filter(other => item(other).dia === dia && !picks.has(other)) : [];
  }
  function chip(id) {
    const info = item(id), others = remainingHoles(id);
    const sameSize = others.length ? `<button class="same-size" data-more="${id}">+ ${others.length} more Ø${info.dia}</button>` : '';
    return `<span class="selection-chip${posed && frame.chip === id ? ' located' : ''}" data-chip="${id}">
      ${icon(info.icon)}<span>${info.name}</span>${sameSize}
      <button class="remove" data-remove="${id}" aria-label="Remove ${info.name}">×</button></span>`;
  }

  function suggestions() {
    const footer = el('suggestions');
    footer.hidden = Boolean(op);
    document.querySelector('.transport').hidden = !op;
    if (op) return;
    const names = [...picks];
    if (!names.length) {
      footer.textContent = 'Click geometry on the part.';
      return;
    }
    const first = item(names[0]);
    const label = names.length === 1 ? first.name : names.length + ' items';
    let actions = [];
    if (names.every(id => pocketIds.includes(id))) actions = [['adaptive','Adaptive clear'],['floor','Finish floor']];
    else if (names.every(id => item(id).dia)) actions = [['drill','Drill']];
    else if (names.every(id => id === 'chain')) actions = [['chamfer','Chamfer']];
    else if (names.every(id => id.startsWith('face-'))) {
      actions = names[0] === 'face-11' && names.length === 1 ? [['face','Face stock'],['finish','3D finish']] : [['finish','3D finish']];
    }
    footer.innerHTML = `<span class="picked-name">${icon(first.icon)}${label}</span>` +
      actions.map(([key,name]) => `<button data-start="${key}">${name}</button>`).join('');
  }

  function selectionField(key, spec, values) {
    const active = key === activeField;
    return `<div class="selection-field ${active ? 'active' : ''}" data-field="${key}" tabindex="0" role="group" aria-labelledby="name-${key}">
        <div class="field-head"><strong id="name-${key}">${spec.field}</strong><span class="field-count">· ${values.size}</span>
        ${values.size ? '<button class="clear" aria-label="Clear all picks">× Clear</button>' : ''}</div>
        <div class="chip-list">${values.size ? [...values].map(chip).join('') : `<span class="empty-value">${spec.empty}</span>`}</div>
      </div><p class="field-help" ${active ? '' : 'hidden'}>${values.size ? 'Click a selected ' + (op === 'chamfer' ? 'edge' : spec.noun) + ' again to remove it.' : spec.help}</p>`;
  }
  function renderField() {
    const draft = el('draft-row');
    draft.hidden = !op;
    suggestions();
    if (!op) {
      inspector.setAttribute('aria-label','Setup inspector');
      inspector.innerHTML = `<header class="op-heading"><div class="op-caption">Setup 1</div><h2>Top (vise)</h2></header>
        <section class="setup-inspector"><dl><div><dt>Part</dt><dd>bracket.step</dd></div>
        <div><dt>Size</dt><dd>120 × 80 × 25 mm</dd></div></dl></section>`;
      return;
    }
    const spec = operations[op];
    el('draft-name').textContent = spec.title;
    el('draft-summary').textContent = picks.size ? selectedLabel() : spec.empty;
    inspector.setAttribute('aria-label', spec.title + ' inspector');
    inspector.innerHTML = `<header class="op-heading"><div class="op-caption"><span>New operation</span><span class="op-status">Draft</span></div><h2>${spec.title}</h2></header>
      <div class="pbody"><section class="geometry"><h3>Geometry</h3>
      ${selectionField('geometry', spec, picks)}
      ${op === 'finish' ? selectionField('axis', axisSpec, axis) : ''}
      <div class="commit-row"><button class="btn primary" ${!picks.size && !['adaptive','face','finish'].includes(op) ? 'disabled' : ''}>Add operation</button><button class="btn text-action" data-cancel>Cancel</button></div>
      </section></div>`;
  }

  // Both hover and click resolve the same surface against the current field.
  function resolve(hit) {
    if (!hit) return null;
    const {hit:id, face, surface} = hit.dataset;
    const faceId = face === undefined ? null : 'face-' + face;
    if (!op) return id === 'face' ? faceId : id;
    if (activeField === 'axis') {
      // Planar faces of this Bracket. A cylinder has no single tool-axis normal.
      const planar = [0,2,4,6,7,11,12,21,22,24,26,28,29,32,37,38,39];
      return planar.includes(Number(face)) ? faceId : null;
    }
    switch (op) {
      case 'adaptive': return pocketIds.includes(id) ? id : null;
      case 'drill': return item(id).dia ? id : null;
      case 'chamfer': return id === 'chain' ? id : null;
      case 'floor': return surface === 'floor' && pocketIds.includes(id) ? id + '-floor' : null;
      case 'face': return faceId === 'face-11' ? faceId : null;
      case 'finish': return faceId;
    }
  }
  function showTag(label, x, y, above = false) {
    tag.textContent = label;
    tag.hidden = false;
    const box = scene.getBoundingClientRect();
    const left = above ? x - tag.offsetWidth - 24 : Math.min(x + 17, box.right - tag.offsetWidth - 8);
    const top = above ? y - tag.offsetHeight - 40 : y + 22;
    tag.style.left = Math.max(box.left + 8, left) + 'px';
    tag.style.top = Math.max(box.top + 8, Math.min(top, box.bottom - tag.offsetHeight - 8)) + 'px';
  }
  function inspectHit(event) {
    const hit = event.target.closest('[data-hit]');
    const id = resolve(hit);
    setPreview(id);
    if (id) showTag(item(id).tag || item(id).name, event.clientX, event.clientY);
    else if (hit && op) showTag((activeField === 'axis' ? axisSpec : operations[op]).invalid, event.clientX, event.clientY);
    else tag.hidden = true;
  }
  document.addEventListener('pointermove', hidePose, {capture:true, once:true});
  scene.addEventListener('pointermove', inspectHit);
  scene.addEventListener('pointerleave', () => {tag.hidden = true; setPreview(null);});
  scene.addEventListener('click', event => {
    const id = resolve(event.target.closest('[data-hit]'));
    if (!id) return;
    hidePose();
    const values = activePicks();
    if (values.has(id)) values.delete(id);
    else {
      if (activeField === 'axis') values.clear();
      values.add(id);
    }
    preview = null;
    tag.hidden = true;
    renderField();
    renderScene();
  });
  function locateChip(target) {
    const current = target.closest('[data-chip]');
    inspector.querySelectorAll('[data-chip]').forEach(chip => chip.classList.toggle('located', chip === current));
    setPreview(current?.dataset.chip || null);
  }
  inspector.addEventListener('pointermove', event => locateChip(event.target));
  inspector.addEventListener('pointerleave', () => locateChip(inspector));
  inspector.addEventListener('focusin', event => {hidePose(); locateChip(event.target);});
  inspector.addEventListener('focusout', () => locateChip(inspector));
  inspector.addEventListener('click', event => {
    const button = event.target.closest('button');
    const field = event.target.closest('[data-field]');
    if (field) activeField = field.dataset.field;
    if (!button && !field) return;
    if (!button) {
      renderField();
      inspector.querySelector('.selection-field.active').focus({preventScroll:true});
      return;
    }
    if (button.hasAttribute('data-remove')) activePicks().delete(button.dataset.remove);
    else if (button.hasAttribute('data-more')) remainingHoles(button.dataset.more).forEach(id => picks.add(id));
    else if (button.matches('.clear')) activePicks().clear();
    else if (button.hasAttribute('data-cancel')) {op = null; picks.clear(); axis.clear(); activeField = 'geometry';}
    else return;
    hidePose();
    preview = null;
    renderField();
    renderScene();
  });
  el('suggestions').addEventListener('click', event => {
    const next = event.target.closest('[data-start]')?.dataset.start;
    if (!next) return;
    if (next === 'floor') {
      const floors = [...picks].map(id => id + '-floor');
      picks.clear();
      floors.forEach(id => picks.add(id));
    }
    hidePose();
    op = next;
    activeField = 'geometry';
    preview = null;
    renderField();
    renderScene();
  });

  function pose() {
    if (!posed || (!frame.cursor && !frame.chip)) return;
    let x, y;
    if (frame.chip) {
      const chipRect = inspector.querySelector(`[data-chip="${frame.chip}"]`).getBoundingClientRect();
      x = chipRect.left + chipRect.width * .61;
      y = chipRect.bottom - 6;
    } else {
      const point = new DOMPoint(...Bracket.anchors[frame.cursor]).matrixTransform(scene.querySelector('svg').getScreenCTM());
      x = point.x;
      y = point.y;
    }
    const arrow = el('preview-pointer');
    arrow.style.left = (x - 2) + 'px';
    arrow.style.top = (y - 2) + 'px';
    arrow.removeAttribute('hidden');
    if (frame.tag) showTag(item(frame.cursor).tag || item(frame.cursor).name, x, y, frame.cursor === 'pocket');
  }
  renderField();
  renderScene();
  pose();
  window.addEventListener('resize', pose);
})();
