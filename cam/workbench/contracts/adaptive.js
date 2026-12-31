import { num } from '../src/lib/format.ts';

const zLabel = (z, digits = 4) => `Z ${num(z, digits)} mm`;

// Read the resolved exterior goal and the actual depth independently.
// The whole operation can cut deeper in a pocket than on its exterior.
export function exteriorDepth(op) {
  const exterior = op.readouts?.machiningTarget?.exterior;
  const heights = op.readouts?.heights;
  if (!Number.isFinite(exterior?.floorZ) || !Number.isFinite(exterior?.tipZ)) return null;
  const inherited = !op.params?.heights?.value?.bottom && op.params?.floorZ?.source !== 'override';
  const modelBottom = heights?.levels?.modelBottom;
  const aboveModel = Number.isFinite(modelBottom) && exterior.floorZ - modelBottom >= .001;
  const deepest = heights?.used?.bottom?.z;
  const modelBottomDatum = heights?.bottom?.defaultFrom === 'modelBottom';
  const label = exterior.viseLimited ? 'Vise-limited exterior floor'
    : inherited ? modelBottomDatum ? 'Model bottom' : 'Floor limit' : 'Set floor';
  const title = `${label} ${zLabel(exterior.floorZ, 3)}`;
  const detail = [
    exterior.viseLimited && Number.isFinite(exterior.requestedFloorZ) && `Requested ${zLabel(exterior.requestedFloorZ)}`,
    inherited && heights?.bottom?.defaultLabel,
    aboveModel && `Model bottom ${zLabel(modelBottom)}`,
    `Exterior tip target ${zLabel(exterior.tipZ)}`,
    exterior.bottomAllowance > 0 && `${num(exterior.bottomAllowance, 4)} mm floor stock`,
    Number.isFinite(deepest) && `Deepest cut ${zLabel(deepest)}`,
  ].filter(Boolean).join(' · ');
  return {title, detail, aboveModel, inherited, viseLimited:exterior.viseLimited};
}

export function adaptiveCoverage(op) {
  const warning = op.warning;
  if (warning?.kind !== 'adaptive_coverage' || op.status !== 'generated') return null;
  const regions = Array.isArray(warning.regions) ? warning.regions : [];
  const groups = new Map();
  for (const region of regions) {
    const bore = region.bore;
    const knownBore = Number.isFinite(bore?.diameterMm) &&
      Array.isArray(bore.center) && bore.center.length === 2 && bore.center.every(Number.isFinite);
    const key = knownBore ? JSON.stringify([bore.center, bore.diameterMm]) : Symbol();
    if (!groups.has(key)) groups.set(key, {bore:knownBore ? bore : null, levels:[]});
    groups.get(key).levels.push(region);
  }
  const areas = [...groups.values()];
  const holes = areas.filter(area => area.bore).length;
  const additional = Number.isSafeInteger(warning.additionalRegions) && warning.additionalRegions > 0
    ? warning.additionalRegions : 0;
  let title = 'Stock left in some areas';
  if (!additional) {
    if (holes === 1 && areas.length === 1) title = 'Stock left in 1 hole';
    else if (holes > 1 && holes === areas.length) title = `Stock left in ${holes} holes`;
    else if (areas.length === 1) title = 'Stock left in one area';
    else if (areas.length > 1) title = `Stock left in ${areas.length} areas`;
  }
  // Older plans only carry a representative cause and witness. A cut was
  // generated, so an entry failure here cannot describe the whole operation.
  const detail = areas.length ? '' : warning.reason === 'no_cutting_front'
    ? 'No entry or initial cut was found for an area of remaining stock.'
    : warning.text;
  const causes = new Set(regions.map(region => region.reason ?? warning.reason));
  const ramps = causes.has('no_ramp_room');
  const why = ramps ? causes.size === 1 ? 'Ramps need more room' : 'Some ramps need more room'
    : 'Some cuts were missed';
  return {title, why, detail, areas, holes, additional, xyzPart:warning.xyzPart};
}
