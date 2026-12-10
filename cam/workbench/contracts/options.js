// The selection pane's suggestions: the options listed first, and timed,
// are plans and the planner's suggestions.
export const suggestedOption = (o) => o.available && (o.provider === 'plan' || o.score > 0);
