import assert from 'node:assert/strict';

export const machineCases = new Map([
  ['coupon/helical-groove/ball4','xyza-table'],
  ['coupon/turbine-blade/ball4','xyzac-table-table'],
  ['coupon/pocket-box/flat6','xyzbc-head-table'],
]);

const distance = (a,b) => Math.hypot(...a.map((value,i) => value-b[i]));
const same = (a,b,tolerance,message) => assert(distance(a,b) <= tolerance,
  `${message}: ${distance(a,b)} > ${tolerance}`);
const midi = (move) => (move.times[0]+move.times[1])/2;
const turns = ({from,to}) => from.slice(3).some((angle,i) => angle !== to[i+3]);

function arcTip(move, f) {
  const {arc,tcp_from:a,tcp_to:b} = move;
  if (!arc) return a.map((value,i) => value+(b[i]-value)*f);
  const n = arc.normal, c = arc.center;
  const dot = (v,w) => v.reduce((sum,value,i) => sum+value*w[i],0);
  const start = a.map((value,i) => value-c[i]);
  const end = b.map((value,i) => value-c[i]);
  const startHeight = dot(start,n), endHeight = dot(end,n);
  const u = start.map((value,i) => value-startHeight*n[i]);
  const r0 = Math.hypot(...u), r1 = Math.hypot(...end.map((value,i) => value-endHeight*n[i]));
  const cross = n.map((_,i) => n[(i+1)%3]*u[(i+2)%3]-n[(i+2)%3]*u[(i+1)%3]);
  const theta = arc.sweep*f;
  return c.map((value,i) => value+n[i]*(startHeight+(endHeight-startHeight)*f) +
    (u[i]*Math.cos(theta)+cross[i]*Math.sin(theta))*(1+(r1/r0-1)*f));
}

export async function captureMachineCase(page, url, entry, detailUrl, output, write) {
  const response = await page.request.get(detailUrl.href);
  assert(response.ok(), `Machine case request returned HTTP ${response.status()}`);
  const bundle = await response.json();
  assert.equal(bundle.schema_version,2);
  const {machine} = bundle;
  assert(machine, bundle.machine_error || 'Missing lowered replay');
  assert.equal(machine.profile,machineCases.get(entry.id));
  assert(machine.bodies.length && machine.spindle_nose, 'Missing machine bodies');
  assert(machine.events.some(({kind}) => kind === 'tool_change'), 'Missing tool change');
  const {moves} = machine;
  assert(moves.length > 0 && machine.total_s > 0);
  assert(moves.every(({times,part_times},i) => times[0] <= times[1] && part_times[0] <= part_times[1] &&
    (!i || times[0] >= moves[i-1].times[1] && part_times[0] >= moves[i-1].part_times[1])),
  'Replay clocks must be monotone');

  const caseUrl = new URL(url);
  caseUrl.hash = entry.id;
  const errors = [];
  const onError = (error) => errors.push(error.message);
  page.on('pageerror',onError);
  try {
    await page.goto('about:blank');
    await page.goto(caseUrl.href);
    await page.waitForFunction(() => document.querySelector('#lab-scene').dataset.state === 'ready');
    const partView = page.getByRole('button',{name:'Part view'});
    const machineView = page.getByRole('button',{name:'Machine view'});
    assert.equal(await partView.getAttribute('aria-pressed'),'true');
    await machineView.click();
    assert.equal(await machineView.getAttribute('aria-pressed'),'true');
    assert.equal(await page.locator('#lab-joints span').count(),6);
    assert.match(await page.locator('#lab-motion-event').innerText(),/Tool change/);
    const seek = (time) => page.evaluate((time) => {
      window.labCapture.seek(time);
      return window.labCapture.state().machine;
    },time);
    const cutting = moves.filter((move) => move.kind === 'cut');
    assert(cutting.length > 3,'Missing cutting samples');
    const samples = [0,.13,.29,.53,.79,1].map((f) => cutting[Math.floor((cutting.length-1)*f)]);
    const arc = cutting.find((move) => move.arc);
    if (machine.profile === 'xyzbc-head-table') assert(arc,'Expected a retained pocket arc');
    if (arc) samples.push(arc);

    let tipError = 0, canonicalTipError = 0, canonicalAxisError = 0;
    const canonicalPoses = await page.evaluate((seconds) => seconds.map(window.labCapture.partPose),
      samples.map(({part_times}) => (part_times[0]+part_times[1])/2));
    for (const [i,move] of samples.entries()) {
      const pose = await seek(midi(move));
      assert(pose, 'Machine viewport did not display a pose');
      same(pose.partTip,arcTip(move,.5),1e-7,'Lowered TCP tip');
      tipError = Math.max(tipError,distance(pose.partTip,arcTip(move,.5)));
      const canonical = canonicalPoses[i];
      canonicalTipError = Math.max(canonicalTipError,distance(pose.partTip,canonical.tip));
      canonicalAxisError = Math.max(canonicalAxisError,distance(pose.partAxis,canonical.axis));
      assert(Math.abs(pose.stockTime-(move.part_times[0]+move.part_times[1])/2) < 1e-8);
      if (machine.profile !== 'xyzbc-head-table') same(pose.worldAxis,[0,0,1],1e-10,'Spindle axis');
      const endpoint = await seek(move.times[0]);
      same(endpoint.joints,move.from,1e-8,'Exported physical joints');
      same(endpoint.partTip,move.tcp_from,1e-7,'Forward kinematics at exported joints');
    }
    assert(canonicalTipError < .025,`Canonical tip error: ${canonicalTipError} mm`);
    assert(canonicalAxisError < .003,`Canonical axis vector error: ${canonicalAxisError}`);

    if (machine.profile === 'xyza-table') {
      assert(Math.max(...moves.map(({to}) => to[3]))-Math.min(...moves.map(({to}) => to[3])) > 400,
        'A winding was wrapped');
    }

    const index = moves.findIndex((move) => move.reposition && turns(move));
    if (machine.profile === 'xyzbc-head-table') assert(index > 0,'Expected a turning reposition');
    if (index > 0) {
      const turn = moves[index], retract = moves[index-1];
      assert.equal(retract.kind,'retract');
      same(turn.tcp_from,turn.tcp_to,1e-9,'Turn must park the part-frame tip');
      assert(distance(retract.tcp_from,turn.tcp_from) > 5,'Turn must occur after a retract');
      await page.getByLabel('Jump to machine event').selectOption(String(retract.times[0]));
      assert.equal(Number(await page.locator('#lab-time').inputValue()),retract.times[0]);
      const a = await seek(turn.times[0]), b = await seek(midi(turn));
      same(b.partTip,turn.tcp_from,1e-7,'Retracted pose during table turn');
      assert(distance(a.partMatrix,b.partMatrix) > .01,'Table did not turn during the reposition');
      if (machine.profile === 'xyzbc-head-table') {
        assert(distance(a.worldAxis,b.worldAxis) > .01,'Head did not tilt during the reposition');
      }
      assert.match(await page.locator('#lab-motion-event').innerText(),/turn at clearance/);
      await partView.click();
      assert(Math.abs(Number(await page.locator('#lab-time').inputValue())-b.stockTime) < 1e-9);
      await machineView.click();
      assert(Math.abs(Number(await page.locator('#lab-time').inputValue())-b.time) < 1e-9);
    }

    await page.waitForFunction(() => document.querySelector('#lab-report').dataset.state === 'ready');
    await page.evaluate(() => document.fonts.ready);
    const record = {tipError,canonicalTipError,canonicalAxisError,turningReposition:index >= 0};
    if (machine.profile !== 'xyzbc-head-table') {
      const name = machine.profile === 'xyza-table' ? 'helical-coupon' : 'turbine-blade';
      const time = machine.total_s*(machine.profile === 'xyza-table' ? .8 : .47);
      const axes = page.getByRole('checkbox',{name:'Tool axes'});
      await axes.uncheck();
      await seek(time);
      await page.locator('#lab-fit').click();
      if (machine.profile === 'xyza-table') {
        // A lower angle keeps the coupon visible beneath the spindle nose.
        const {x,y,width,height} = await page.locator('#lab-scene').boundingBox();
        const center = [x+width/2,y+height/2];
        await page.mouse.move(...center);
        await page.mouse.down();
        await page.mouse.move(center[0]+62,center[1]-48);
        await page.mouse.up();
      }
      await write(output + '/' + name + '.png',await page.locator('section').first().screenshot({animations:'disabled',scale:'css'}));
      await axes.check();
    }
    if (machine.profile === 'xyzac-table-table') {
      const canvas = page.locator('#lab-scene canvas');
      const width = Number(await canvas.getAttribute('width'));
      record.performance = await measureScrub(page,machine.total_s);
      assert.equal(record.performance.scrubWidth,Math.floor(width/2));
      await page.waitForFunction((width) => document.querySelector('#lab-scene canvas').width === width,width);
    }
    if (machine.profile === 'xyza-table') {
      caseUrl.searchParams.delete('capture');
      await page.goto(caseUrl.href);
      await machineView.click();
      const play = page.getByRole('button',{name:'Play',exact:true});
      await play.click();
      await page.waitForFunction(() => Number(document.querySelector('#lab-time').value) > .1);
      await page.getByRole('button',{name:'Pause',exact:true}).click();
      record.playback = true;
    }
    assert.deepEqual(errors,[],'Lab machine browser errors');
    return record;
  } finally {
    page.off('pageerror',onError);
  }
}

async function measureScrub(page, duration) {
  return page.evaluate(async (duration) => {
    const slider = document.querySelector('#lab-time');
    const canvas = document.querySelector('#lab-scene canvas');
    const frames = 120;
    const warmup = 12;
    const sample = async (finish) => {
      const work = [], spacing = [];
      let previous;
      for (let frame = 0; frame < frames+warmup; frame++) {
        const timestamp = await new Promise((resolve) => requestAnimationFrame(resolve));
        const start = performance.now();
        // Seek across the entire blade program using the normal scrub handler.
        slider.value = duration*((frame*43)%131)/130;
        slider.dispatchEvent(new Event('input'));
        if (finish) window.labCapture.finishFrame();
        const end = performance.now();
        if (frame >= warmup) {
          work.push(end-start);
          spacing.push(timestamp-previous);
        }
        previous = timestamp;
      }
      return {work:metrics(work),spacing:metrics(spacing)};
    };
    const metrics = (samples) => {
      samples.sort((a,b) => a-b);
      return {median:samples[frames/2-1],p95:samples[Math.ceil(frames*.95)-1],max:samples[frames-1]};
    };
    const normal = await sample(false);
    const synchronous = await sample(true);
    return {
      budgetMs:1000/60,frames,scrubWidth:canvas.width,stock:window.labCapture.state().volume,
      submitMs:normal.work,completeMs:synchronous.work,intervalMs:normal.spacing,
    };
  },duration);
}
