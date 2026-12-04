// A setup's own settings, sent with the setupSettings command. The origin is
// sent whole (its axes, what it is measured from, and its shift); other
// values alone.
export function setupSettingsBody(setup, path, value) {
  const [head, key, index] = path.split('.');
  if (head !== 'origin' || !key) return {[head]:value};
  const o = setup.origin ?? {};
  const shift = Array.isArray(o.offset) ? o.offset.map(Number) : [0, 0, 0];
  if (key === 'offset') {
    // One axis of the shift; a picked point on the part keeps its point.
    shift[Number(index)] = value == null || value === '' ? 0 : Number(value);
    const origin = o.custom ? {custom:o.custom} : axes(o);
    if (shift.some(Boolean)) origin.offset = shift;
    return {origin};
  }
  const origin = o.custom ? {x:'min', y:'min', z:'stockTop'} : axes(o);
  if (value == null) delete origin[key]; else origin[key] = value;
  if (!o.custom && shift.some(Boolean)) origin.offset = shift;
  return {origin};
}

function axes(o) {
  const origin = {x:o.x, y:o.y, z:o.z};
  if (o.reference) origin.ref = o.reference;
  return origin;
}
