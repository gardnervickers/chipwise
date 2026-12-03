// A setup's own settings, sent with the setupSettings command. The origin is
// sent whole (its axes, and what it is measured from); other values alone.
export function setupSettingsBody(setup, path, value) {
  const [head, key] = path.split('.');
  if (head !== 'origin' || !key) return {[head]:value};
  const o = setup.origin ?? {};
  const origin = o.custom ? {x:'min', y:'min', z:'stockTop'} : {x:o.x, y:o.y, z:o.z};
  if (o.reference) origin.ref = o.reference;
  if (value == null) delete origin[key]; else origin[key] = value;
  return {origin};
}
