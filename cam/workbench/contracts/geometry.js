// Roles describe the uses of authored targets. Native eligibility still
// qualifies the faces, features and edges picked for those uses.
export const geometryRole = (targets, id) => targets?.geometry?.roles?.find((role) => role.id === id);
export const primaryRole = (targets) => geometryRole(targets, 'primary');
export const guideRoles = (targets) => ['lowerGuide', 'upperGuide'].map((id) => geometryRole(targets, id)).filter(Boolean);

export function chainRole(targets) {
  return [primaryRole(targets), geometryRole(targets, 'rotaryBoundary'), ...guideRoles(targets)]
    .find((role) => role?.inputs.includes('chain'));
}
