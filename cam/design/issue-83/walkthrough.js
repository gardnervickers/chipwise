// Design example with one recognized pocket and one prepared sketch in setup XY.
(() => {
  const controls = document.getElementById('picker-controls');
  const viewport = document.getElementById('pocket-viewport');
  const hint = document.getElementById('step-hint');
  const status = document.getElementById('draft-status');
  let pocket = false;
  let boundary = false;
  let choosingBoundary = false;

  // IDs 0–5 bound the floor. ID 6 is the inner circular edge.
  const perimeter = [0, 1, 2, 3, 4, 5];
  const pocketLoops = [...perimeter, 6];
  let region = [];
  let edit = null;
  let chain = true;

  function draw(moveFocus = false) {
    const active = edit ? 'edges' : !pocket ? 'floor' : choosingBoundary ? 'outline' : null;
    hint.textContent = edit ? 'Select edges to define the pocket region' : !pocket ? 'Pick a pocket' : choosingBoundary ? 'Pick a closed outline' :
      boundary ? 'Pocket limited by Sketch 1' : 'Whole pocket selected';
    status.textContent = 'Design preview';
    controls.innerHTML = '<p class="pick-guide"></p><div class="pick-actions"></div>';
    const closed = edit && perimeter.every(edge => edit.includes(edge));
    const edgeCount = edit?.filter(edge => edge !== 6).length ?? 0;
    controls.querySelector('p').textContent = edit ?
      (closed ? 'Closed outer loop' : edgeCount ? 'Open outline · '+edgeCount+' of 6 perimeter edges' : 'Pick the outside rim') +
      (edit.includes(6) ? ' · inner island loop selected.' : '. The round boss remains part of the model.') :
      !pocket ? 'Click the L-shaped floor.' :
      choosingBoundary ? 'Sketch 1 is a prepared rectangle on the setup plane. Select its outline to limit the cut.' :
      boundary ? 'Sketch 1 limits cutting to the left portion. The island remains protected.' :
      'L-shaped pocket · 1 island protected';
    const actions = controls.querySelector('.pick-actions');
    function action(label, id, change) {
      const button = document.createElement('button');
      button.type = 'button';
      button.className = 'btn';
      button.id = id;
      button.textContent = label;
      button.onclick = () => { change(); draw(true); };
      actions.append(button);
      return button;
    }
    if (edit) {
      action('Chain loop', 'pick-chain', () => { chain = true; }).setAttribute('aria-pressed', String(chain));
      action('Single edge', 'pick-single', () => { chain = false; }).setAttribute('aria-pressed', String(!chain));
      action('Use region', 'accept-region', () => {
        region = [...edit]; edit = null; pocket = true;
      }).disabled = !closed;
      action('Cancel', 'cancel-region', () => { edit = null; });
    } else if (choosingBoundary) {
      action('Cancel', 'cancel-boundary', () => { choosingBoundary = false; });
    } else if (!pocket) {
      action('Select edges…', 'edit-region', () => { edit = []; });
    } else {
      action('Edit region edges…', 'edit-region', () => { edit = [...region]; });
      if (boundary) action('Remove boundary', 'remove-boundary', () => { boundary = false; });
      else action('Add boundary', 'add-boundary', () => { choosingBoundary = true; });
      action('Clear pocket', 'clear-pocket', () => { pocket = false; boundary = false; });
    }
    window.renderPocketView(viewport, {floor:pocket, island:pocket, limit:boundary, edges:edit ?? [], chain, active}, pick => {
      if (active === 'edges' && /^edge-[0-6]$/.test(pick)) {
        const id = Number(pick.slice(5));
        const group = chain && id !== 6 ? perimeter : [id];
        edit = group.every(edge => edit.includes(edge)) ?
          edit.filter(edge => !group.includes(edge)) : [...new Set([...edit, ...group])];
      } else if (active === 'floor' && pick === 'floor') {
        pocket = true; region = [...pocketLoops];
      }
      else if (active === 'outline' && pick === 'outline') {
        boundary = true;
        choosingBoundary = false;
      } else return;
      draw(true);
    });
    if (moveFocus) {
      const target = viewport.querySelector('[data-pick]') ?? controls.querySelector('button');
      target?.focus({preventScroll:true});
    }
  }
  draw();
})();
