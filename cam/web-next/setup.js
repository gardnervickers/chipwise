import { allOps, button, check, choices, control, coolantModes, directions, field, finishAllowances, fmt, h, hint, link, nameFor, note, section, tag, time, toolAllowed, toolName } from './ui.js';

function setting(path, label, value, options) {
  const id = path.startsWith('prefs.finishAllowance.') ? path.slice('prefs.'.length).replace('.', '-') : path.split('.').at(-1);
  return field(id, label, value, { ...options, bind:`settings:${path}` });
}
function number(path, label, value, unit) {
  return setting(path, label, value, { type:'number', unit });
}
const settingCheck = (path, label, value) => check(path.split('.').at(-1), label, value, `settings:${path}`);
const wcs = choices(...Array.from({ length:6 }, (_,i) => `G${54+i}`), 'G59.1','G59.2','G59.3');
const stocks = choices(['offset','Box: offset from part'],['box','Box: fixed size'],['explicit','Box: explicit bounds'],['cylinder','Cylinder'],['body','From STEP body']);

export function stockSize(job) {
  const stock = job.settings.stock || {};
  const size = job.file.size || [0,0,0];
  if (stock.mode === 'box') return stock.size || size;
  if (stock.mode === 'explicit' && stock.min && stock.max) return stock.max.map((max,i) => max-stock.min[i]);
  if (stock.mode === 'cylinder') return [stock.diameter ?? size[0],stock.diameter ?? size[0],stock.height ?? size[2]];
  if (stock.mode === 'body') return size;
  const side = stock.sides ?? 0;
  const per = stock.perSide || {};
  return [size[0]+(per.minX ?? side)+(per.maxX ?? side), size[1]+(per.minY ?? side)+(per.maxY ?? side), size[2]+(stock.top ?? 0)+(stock.bottom ?? 0)];
}

export function stockModelBounds(job) {
  const stock = job.settings.stock || {};
  const size = job.file.size || [0,0,0];
  const part = job.file.modelBounds || { min:size.map((d) => -d/2), max:size.map((d) => d/2) };
  if (stock.mode === 'explicit' && stock.min && stock.max) return {min:stock.min,max:stock.max};
  const side = stock.sides ?? 0;
  const per = stock.perSide || {};
  if (!stock.mode || stock.mode === 'offset') {
    const lower = [per.minX ?? side,per.minY ?? side,stock.bottom ?? 0];
    const upper = [per.maxX ?? side,per.maxY ?? side,stock.top ?? 0];
    return { min:part.min.map((v,i) => v-lower[i]), max:part.max.map((v,i) => v+upper[i]) };
  }
  const dims = stockSize(job);
  const center = part.min.map((min,i) => (min+part.max[i])/2);
  return { min:center.map((v,i) => v-dims[i]/2), max:center.map((v,i) => v+dims[i]/2) };
}

const titleCaseBound = (bound) => bound === 'min' ? 'Minimum model' : 'Maximum model';
const coolantName = (mode) => nameFor(coolantModes.map(([id,name]) => ({id,name})),mode);

function materialGroups(s) {
  const groups = new Map();
  const query = s.materialSearch.toLowerCase().trim();
  for (const entry of s.materials) {
    const category = entry.group || 'Other';
    if (entry.id !== s.job.settings.material && !`${entry.name} ${entry.id} ${category}`.toLowerCase().includes(query)) continue;
    if (!groups.has(category)) groups.set(category, []);
    groups.get(category).push([entry.id,entry.name]);
  }
  return [...groups].map(([label, options]) => ({ label, options }));
}

export function fixtureXY(item, partBounds) {
  if (item.min && item.max) {
    return {
      center:[0,1].map((axis) => (item.min[axis] + item.max[axis]) / 2),
      size:[0,1].map((axis) => item.max[axis] - item.min[axis]),
    };
  }
  if (item.corner) {
    const center = partBounds && [
      item.corner.startsWith('-X') ? partBounds.min[0] + item.size[0] / 2 : partBounds.max[0] - item.size[0] / 2,
      item.corner.endsWith('-Y') ? partBounds.min[1] + item.size[1] / 2 : partBounds.max[1] - item.size[1] / 2,
    ];
    return {center,size:item.size};
  }
  return {center:item.center,size:item.size};
}

function fixtureInputs(item, ops, partBounds) {
  const {center,size} = fixtureXY(item,partBounds);
  const fromBounds = Boolean(item.min && item.max);
  const explicitZ = fromBounds && item.min.length === 3;
  const dimensions = [
    ['center.0','centre X',center?.[0]], ['center.1','centre Y',center?.[1]],
    ['size.0','size X',size[0]], ['size.1','size Y',size[1]],
  ];
  const cells = dimensions.map(([path, label, value]) =>
    `<td>${control(`${item.id}-${path}`,`${item.id} ${label}`,value,{ type:'number', unit:'mm', bind:`fixture:${item.id}:${path}`,
      disabled:fromBounds || Boolean(item.corner && path.startsWith('center.')) })}</td>`).join('');
  const hasHeight = item.height != null;
  const range = explicitZ ? [item.min[2],item.max[2]] : item.zMin == null ? null : [item.zMin,item.zMax];
  return `<tr><th scope="row"><strong>${h(item.id)}</strong> ${h(item.name || ({keepout:'Keep-out',clamp:'Clamp',box:'Box'})[item.kind])}</th>${cells}
    <td>${hasHeight ? control(`${item.id}-height`,`${item.id} height`,item.height,{ type:'number', unit:'mm',bind:`fixture:${item.id}:height` })
      : range ? h(range.join('–')) : typeof item.depth === 'number' ? h(fmt(item.depth,' mm')) : 'All'}</td>
    <td>${button('Delete','delete-fixture',{ name:`Delete ${item.id}`, value:item.id, style:'small danger' })}</td></tr>
    <tr><td colspan="7"><details id="fixture-${h(item.id)}"><summary>${h(item.id)} fixture options · ${item.appliesTo === 'all' || !item.appliesTo ? 'All ops' : 'Chosen ops'}</summary>
      ${field(`${item.id}-name`,'Name',item.name ?? item.id,{ bind:`fixture:${item.id}:name` })}
      ${item.corner ? `<p>Part corner ${h(item.corner)}</p>` : ''}
      ${fromBounds ? ['min','max'].flatMap((key) => item[key].map((value,i) => field(`${item.id}-${key}-${i}`,
        `${key === 'min' ? 'Minimum' : 'Maximum'} ${'XYZ'[i]}`,value,{type:'number',unit:'mm',bind:`fixture:${item.id}:${key}.${i}`}))).join('') : ''}
      ${!explicitZ && range ? ['zMin','zMax'].map((key) => field(`${item.id}-${key}`,key === 'zMin' ? 'Minimum Z' : 'Maximum Z',item[key],{
        type:'number',unit:'mm',bind:`fixture:${item.id}:${key}`,
      })).join('') : ''}
      ${field(`${item.id}-applies`,'Applies to',Array.isArray(item.appliesTo) ? 'chosen' : 'all',{
        options:choices(['all','All ops'],['chosen','Chosen ops']), bind:`fixture-applies:${item.id}`,
      })}
      ${Array.isArray(item.appliesTo) ? ops.map((op) => check(`${item.id}-${op.id}`,`Apply ${item.id} to op ${op.n} ${op.name}`,item.appliesTo.includes(op.id),`fixture-op:${item.id}:${op.id}`)).join('') : ''}
      ${item.kind === 'keepout' && !explicitZ && !hasHeight ? [
        field(`${item.id}-depth`,'Depth',range || typeof item.depth === 'number' ? 'range' : 'all',{
          options:choices(['all','All'],['range',item.corner ? 'Depth from part top' : 'Custom Z range']), bind:`fixture-depth:${item.id}`,
        }),
        typeof item.depth === 'number' ? field(`${item.id}-depth-mm`,'Depth from part top',item.depth,{
          type:'number',unit:'mm',min:.01,bind:`fixture:${item.id}:depth`,
        }) : '',
      ].join('') : ''}
    </details></td></tr>`;
}

export function setupPanel(s) {
  const { job } = s;
  const { settings, fixtures } = job;
  const { machine = {}, origin = {}, stock = {}, prefs = {}, tools = {} } = settings;
  const allowance = finishAllowances(prefs.finishAllowance);
  const profile = s.machines.find((item) => item.id === machine.profileId) || {};
  const vise = job.setups?.[0]?.fixtures?.vise || fixtures?.vise || {};
  const viseLimit = job.setups?.[0]?.viseLowestSideZ?.value;
  const items = fixtures?.items || [];
  const size = stockSize(job);
  const stockBounds = stockModelBounds(job);
  const coolantStatus = settings.coolantStatus;
  const overrides = allOps(job).reduce((count, op) => count + Object.values(op.params || {}).filter((p) => p?.source === 'override').length, 0);
  const changed = s.materialChange;
  const noTools = allOps(job).filter((op) => op.status === 'noTool');
  const material = section('Material',
    field('material-search','Find material',s.materialSearch,{ bind:'ui:materialSearch' }) +
    setting('material','Material',settings.material,{ options:materialGroups(s) }) +
    (changed ? `<div class="note warn">Changed from ${h(changed.before)}. ${h(changed.opsRecalculated ?? 0)} operations recalculated.
      ${changed.coolant ? `Recommended coolant: ${h(changed.coolant)}. ` : ''}
      ${changed.cycleTime ? `Cycle time ${time(changed.cycleTime.before)} → ${time(changed.cycleTime.after)}. ` : ''}
      ${link('Undo','undo')}</div>` : '') +
    (overrides ? `<p>${overrides} overrides kept. ${link('Reset them','reset-job')}</p>` : '') +
    settingCheck('tools.shortestStickout','Use the shortest tool stickout that reaches',tools.shortestStickout !== false),{id:'setup-material'});
  const machines = section('Machine & post',
    field('machine','Machine',machine.profileId,{ options:s.machines.map((m) => [m.id,m.name]), bind:'machine-profile' }) +
    [['powerKw','Spindle power','kW'],['rpmMin','RPM range minimum','rpm'],['rpmMax','RPM range maximum','rpm'],['maxFeed','Max feed','mm/min'],
      ['rapid','Rapid','mm/min'],['travelX','Travel X','mm'],['travelY','Travel Y','mm'],['travelZ','Travel Z','mm'],['toolSlots','Tool changer slots','slots']]
      .map(([key, label, unit]) => number(`machine.${key}`,label,machine[key] ?? profile[key],unit)).join('') +
    settingCheck('machine.rigidTap','Rigid tapping',machine.rigidTap ?? profile.rigidTap) +
    field('post-processor','Postprocessor',settings.post,{ options:s.posts.map((post) => [post.id,post.name]), bind:'settings:post' }) +
    `<p class="actions">${link('Manage machines…','machines')} ${link('Save as machine','save-machine')}</p>` +
    hint('Profile changes apply to this job.'),{id:'setup-machine'});
  const stockPanel = section('Stock',
    setting('stock.mode','Stock shape',stock.mode ?? 'offset',{ options:stocks }) +
    ((stock.mode ?? 'offset') === 'offset' ? [
      number('stock.sides','Sides (X, Y)',stock.sides ?? 0,'mm'),
      number('stock.top','Top +Z',stock.top ?? 0,'mm'),
      number('stock.bottom','Bottom −Z',stock.bottom ?? 0,'mm'),
      `<details id="stock-per-side"><summary>Per side…</summary>${[['minX','−X'],['maxX','+X'],['minY','−Y'],['maxY','+Y']].map(([key,label]) =>
        number(`stock.perSide.${key}`,label,stock.perSide?.[key] ?? stock.sides ?? 0,'mm')).join('')}</details>`,
    ].join('') : stock.mode === 'box' ? ['X','Y','Z'].map((axis,i) => field(`stock-size-${i}`,`Stock size ${axis}`,size[i],{
      type:'number',unit:'mm',bind:`stock-size:${i}`,
    })).join('') : stock.mode === 'explicit' ? ['min','max'].flatMap((bound) => ['X','Y','Z'].map((axis,i) =>
      field(`stock-${bound}-${i}`,`${titleCaseBound(bound)} ${axis}`,stockBounds[bound][i],{
        type:'number',unit:'mm',bind:`stock-bound:${bound}:${i}`,
      }))).join('') : stock.mode === 'cylinder' ? number('stock.diameter','Diameter',size[0],'mm') + number('stock.height','Height',size[2],'mm') : '') +
    hint(`${size.map((n) => Number(n.toFixed(2))).join(' × ')} mm`) +
    (settings.stockResult ? hint(settings.stockResult) : ''),{id:'setup-stock'});
  const workOffset = section('Work offset & origin',
    setting('wcs','Work offset',settings.wcs || 'G54',{ options:wcs }) +
    ['x','y','z'].map((axis) => {
      const values = axis === 'z' ? choices(['stockTop','Stock top'],['partTop','Part top'],['bottom','Bottom']) :
        choices(['min',`Min ${axis.toUpperCase()}`],['center','Center'],['max',`Max ${axis.toUpperCase()}`]);
      return field(`origin-${axis}`,`Origin ${axis.toUpperCase()}`,origin[axis] || (axis === 'z' ? 'stockTop' : 'center'),{
        options:values, bind:`origin:${axis}`, disabled:Boolean(origin.custom),
      });
    }).join('') +
    check('custom-origin','Custom origin', Boolean(origin.custom),'custom-origin') +
    (origin.custom ? ['X','Y','Z'].map((axis, i) => field(`custom-origin-${i}`,`Custom origin ${axis}`,origin.custom[i],{type:'number',unit:'mm',bind:`custom-origin:${i}`})).join('') : '') +
    hint('Origin referenced to stock unless Part top is selected.'),{id:'setup-origin'});
  const coolant = section('Coolant',
    setting('coolant','Coolant',settings.coolant ?? 'auto',{options:coolantModes}) +
    (coolantStatus?.source === 'auto'
      ? `<p>${tag('Auto','info')} ${h(coolantName(coolantStatus.value))}</p>${hint(coolantStatus.reason)}`
      : hint('Coolant applies to all operations using the job setting.')),{id:'setup-coolant'});
  const preferences = section('Machining preferences',
    setting('prefs.pocketRoughing','Pocket roughing',prefs.pocketRoughing ?? '',{options:choices(['','Automatic (Zig-zag)'],['adaptive','Adaptive'],['offset','Offset'],['zigzag','Zig-zag'])}) +
    number('prefs.maxEngagementPct','Max engagement',prefs.maxEngagementPct ?? 50,'%') +
    number('prefs.finishAllowance.walls','Finish allowance on walls',allowance.walls,'mm') +
    number('prefs.finishAllowance.floors','Finish allowance on floors',allowance.floors,'mm') +
    setting('prefs.cutDirection','Cut direction',prefs.cutDirection ?? 'climb',{options:directions}) +
    settingCheck('prefs.autoChamfer','Suggest deburr chamfers on all edges',prefs.autoChamfer) +
    settingCheck('prefs.plasticFinish','Finish passes for plastics: single full-depth, no spring pass',prefs.plasticFinish),{id:'setup-prefs'});
  const fixturesPanel = section('Fixtures & keep-out',
    field('vise-grip','Vise grip depth',vise.gripDepth,{type:'number',unit:'mm',bind:'vise:gripDepth'}) +
    field('vise-width','Vise jaws',vise.jawWidth,{type:'number',unit:'mm',bind:'vise:jawWidth'}) +
    field('vise-axis','Vise jaw axis',vise.axis || 'X',{options:choices('X','Y'),bind:'vise:axis'}) +
    field('vise-thickness','Jaw thickness',vise.jawThickness ?? 15,{type:'number',unit:'mm',bind:'vise:jawThickness'}) +
    (viseLimit != null ? note(`Lowest allowed cut on sides: Z ${fmt(viseLimit, ' mm')}.`)
      : vise.gripDepth == null ? '' : note(`Lowest allowed cut on sides: Z ${fmt(vise.gripDepth-size[2], ' mm')} relative to stock top.`)) +
    `<div class="table-scroll"><table class="t"><thead><tr>${['Name','Ctr X','Ctr Y','Size X','Size Y','Height','Delete'].map((cell) => `<th scope="col">${cell}</th>`).join('')}</tr></thead>
    <tbody>${items.map((item) => fixtureInputs(item,allOps(job),job.file.bounds)).join('')}</tbody></table></div>
    <p class="actions">${button('+ Clamp','clamp')} ${button('+ Keep-out box','keepout')} ${button('+ Keep-out at part corner…','corner')} ${button(s.drawing ? 'Cancel drawing' : 'Draw in view','draw')}</p>` +
    hint('Coordinates use the job origin and part axes. Type dimensions in the table or draw in Top view.'),{id:'setup-fixtures',extra:`<span class="r">${items.length + Number(Boolean(job.setups?.[0]?.fixtures?.vise || fixtures?.vise))} items</span>`});
  const toolsPanel = section('Tools available',
    settingCheck('tools.restrict','Use only checked tools (machine carousel)',tools.restrict) +
    field('tool-search','Search tools',s.toolSearch,{bind:'ui:toolSearch'}) +
    `<div class="tool-list">${s.tools.filter((tool) => `${toolName(tool)} ${tool.id}`.toLowerCase().includes(s.toolSearch.toLowerCase())).map((tool) =>
      check(`allowed-${tool.id}`,toolName(tool),toolAllowed(tool,tools.allowed),`allow-tool:${tool.id}`)).join('') || hint('No matching tools.')}</div>` +
    number('tools.maxStickout','Max stickout',tools.maxStickout,'mm') +
    (noTools.length ? `<div class="note warn">${tag('No tool','warn')} ${h(noTools.map((op) => `Op ${op.n}`).join(', '))} ${link('Show ops','op',{value:noTools[0].id})}</div>` : '') +
    link('Tool library…','tools'),{id:'setup-tools'});
  return `<header class="phead"><h2>Job setup</h2><span class="sub">Changes re-plan and verify automatically</span><span class="spacer"></span>${button('Close (Esc)','close-setup')}</header>
    <div class="pbody"><div class="grid2"><div class="col">${material}${machines}${stockPanel}${workOffset}</div><div class="col">${coolant}${preferences}${fixturesPanel}${toolsPanel}</div></div></div>`;
}

export function jobSettings(s) {
  const {settings, fixtures} = s.job;
  const origin = settings.origin || {};
  return [
    ['Material',nameFor(s.materials,settings.material),'Change','material'],
    ['Machine',nameFor(s.machines,settings.machine?.profileId),'Change','machine'],
    ['Post',nameFor(s.posts,settings.post),'Change','machine'],
    ['Stock',stockSize(s.job).map((n) => Number(n.toFixed(2))).join(' × '),'Edit','stock'],
    ['Offset',`${settings.wcs || 'G54'} · ${origin.custom ? 'custom' : `${origin.x || 'center'}/${origin.y || 'center'} · ${origin.z === 'bottom' ? 'bottom' : origin.z === 'partTop' ? 'part top' : 'stock top'}`}`,'Edit','origin'],
    ['Coolant',settings.coolantStatus?.source === 'auto' ? `${coolantName(settings.coolantStatus.value)} · Auto` : coolantName(settings.coolant ?? 'auto'),'Change','coolant'],
    ['Fixtures',[(s.job.setups?.[0]?.fixtures?.vise || fixtures?.vise) && 'Vise',...fixtures?.items?.length ? [`${fixtures.items.length} item${fixtures.items.length === 1 ? '' : 's'}`] : []].filter(Boolean).join(', ') || 'None','Edit','fixtures'],
    ['Tools',settings.tools?.restrict ? `Carousel only (${settings.tools.allowed?.length ?? 0})` : `Full library (${s.tools.length})`,'Limit','tools'],
  ];
}

export function keepoutDialog() {
  return field('corner','Part corner','min-min',{ options:choices(['min-min','−X−Y'],['max-min','+X−Y'],['min-max','−X+Y'],['max-max','+X+Y']) }) +
    field('corner-x','Size X',20,{type:'number',unit:'mm',min:.01,extra:'required'}) +
    field('corner-y','Size Y',20,{type:'number',unit:'mm',min:.01,extra:'required'}) +
    field('corner-depth-mode','Depth','all',{options:choices(['all','All'],['value','Value']),bind:'corner-depth'}) +
    `<div id="corner-depth-fields" hidden>${field('corner-depth','Depth from part top',5,{type:'number',unit:'mm',min:.01})}</div>`;
}
