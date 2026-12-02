const roughingKinds = new Set(['facing','face','adaptive','pocket','roughing','rough3d','restRough','rest-rough','rest_rough']);
// New operations follow the selected operation of the same setup. Without one, roughing follows the last roughing
// operation so it cuts before finishing, holes and chamfers; anything else goes last.
export function insertAfter(job, setupId, kind, selected) {
  const ops = job?.setups.find(({id}) => id === setupId)?.ops || [];
  if (ops.some(({id}) => id === selected)) return selected;
  if (!roughingKinds.has(kind)) return undefined;
  const last = ops.findLastIndex((op) => roughingKinds.has(op.kind));
  return last < 0 ? undefined : ops[last].id;
}
