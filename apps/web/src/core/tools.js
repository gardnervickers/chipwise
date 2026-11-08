// FIXTURE. A frozen, fictional tool library and machine profile for the demo, with placeholder
// cutting data in the spirit of step2cam's demo tools.json. Not for a real machine.

export const DEMO_MACHINE = Object.freeze({
  id: "demo-linuxcnc-3axis",
  label: "Demo 3-axis mill",
  target: "LinuxCNC",
  note: "Fictional demo profile. No machine configuration is read or deployed.",
  maxRpm: 24000,
  maxFeed: 5000,
  rapid: 5000,
});

const t = (o) => Object.freeze(o);
export const DEMO_TOOLS = Object.freeze([
  t({ id: "fm40", number: 10, type: "face_mill", label: "⌀40 face mill", diameter: 40, flute: 6, rpm: 3000, feed: 1500, plunge: 300, stepdown: 1, stepover: 28 }),
  t({ id: "em12", number: 1, type: "end_mill", label: "⌀12 end mill", diameter: 12, flute: 75, rpm: 6000, feed: 900, plunge: 250, stepdown: 4, stepover: 6 }),
  t({ id: "em8", number: 2, type: "end_mill", label: "⌀8 end mill", diameter: 8, flute: 50, rpm: 8000, feed: 800, plunge: 200, stepdown: 3, stepover: 4 }),
  t({ id: "em6", number: 3, type: "end_mill", label: "⌀6 end mill", diameter: 6, flute: 40, rpm: 10000, feed: 600, plunge: 150, stepdown: 1.5, stepover: 2.5 }),
  t({ id: "em3", number: 4, type: "end_mill", label: "⌀3 end mill", diameter: 3, flute: 20, rpm: 14000, feed: 400, plunge: 100, stepdown: 0.8, stepover: 1.2 }),
  t({ id: "drill4.2", number: 12, type: "drill", label: "⌀4.2 drill", diameter: 4.2, flute: 42, rpm: 3810, feed: 203, peck: 2.5 }),
  t({ id: "drill5", number: 13, type: "drill", label: "⌀5 drill", diameter: 5, flute: 50, rpm: 3200, feed: 180, peck: 3 }),
  t({ id: "drill6.6", number: 16, type: "drill", label: "⌀6.6 drill", diameter: 6.6, flute: 66, rpm: 2424, feed: 151, peck: 4 }),
  t({ id: "tm3", number: 27, type: "thread_mill", label: "⌀3 thread mill (0.5–1.0 pitch)", diameter: 3, flute: 15, rpm: 8000, feed: 150, plunge: 100, minPitch: 0.5, maxPitch: 1.0 }),
  t({ id: "cm6", number: 29, type: "chamfer_mill", label: "⌀6 90° chamfer mill", diameter: 6, flute: 4, rpm: 8000, feed: 300, plunge: 100 }),
]);

// Which tools an operation kind can use, and which strategies it offers.
export const KINDS = Object.freeze({
  facing: { label: "Facing", tools: ["face_mill", "end_mill"], strategies: { zigzag: "Zigzag", oneway: "One way" } },
  contour: { label: "Contour", tools: ["end_mill"], strategies: { climb: "Climb", conventional: "Conventional" } },
  pocket: { label: "Pocket", tools: ["end_mill"], strategies: { adaptive: "Adaptive clearing", offset: "Offset", zigzag: "Zigzag" } },
  drill: { label: "Drill", tools: ["drill"], strategies: { peck: "Peck", chipbreak: "Chip break", simple: "Simple" } },
  bore: { label: "Helical bore", tools: ["end_mill"], strategies: { helical: "Helical" } },
  thread: { label: "Thread mill", tools: ["thread_mill"], strategies: { climb: "Climb, bottom up" } },
});

// The cutting parameters each kind exposes, with units and input steps.
export const PARAMS = Object.freeze({
  spindleRpm: { label: "Spindle", unit: "rpm", step: 10, min: 1, digits: 0 },
  feed: { label: "Feed", unit: "mm/min", step: 1, min: 1, digits: 0 },
  plunge: { label: "Plunge", unit: "mm/min", step: 1, min: 1, digits: 0 },
  stepdown: { label: "Stepdown", unit: "mm", step: 0.1, min: 0.01, digits: 2 },
  stepover: { label: "Stepover", unit: "mm", step: 0.1, min: 0.01, digits: 2 },
  peck: { label: "Peck", unit: "mm", step: 0.1, min: 0.01, digits: 2 },
  pitch: { label: "Helix pitch", unit: "mm/rev", step: 0.1, min: 0.01, digits: 2 },
  stockToLeave: { label: "Stock to leave", unit: "mm", step: 0.05, min: 0, digits: 2 },
});

export const KIND_PARAMS = Object.freeze({
  facing: ["spindleRpm", "feed", "stepdown", "stepover"],
  contour: ["spindleRpm", "feed", "plunge", "stepdown", "stockToLeave"],
  pocket: ["spindleRpm", "feed", "plunge", "stepdown", "stepover", "stockToLeave"],
  drill: ["spindleRpm", "feed", "peck"],
  bore: ["spindleRpm", "feed", "pitch"],
  thread: ["spindleRpm", "feed"],
});

const r1 = (v) => Math.round(v * 10) / 10;

// The demo's automatic cutting data: the library defaults, adjusted by strategy. A placeholder
// rule so that changing a tool or strategy visibly changes the suggestions; not a feeds model.
export function autoCuttingData(kind, strategy, tool) {
  if (!tool) return {};
  const d = tool.diameter;
  const out = { spindleRpm: tool.rpm, feed: tool.feed };
  if (kind === "facing") Object.assign(out, { stepdown: 1, stepover: r1(0.7 * d) });
  if (kind === "contour") Object.assign(out, { plunge: tool.plunge, stepdown: tool.stepdown, stockToLeave: 0 });
  if (kind === "pocket") {
    Object.assign(out, { plunge: tool.plunge, stepdown: tool.stepdown, stepover: tool.stepover, stockToLeave: 0 });
    if (strategy === "adaptive") Object.assign(out, { feed: Math.round(tool.feed * 1.6), stepover: r1(0.12 * d), stepdown: r1(Math.min(tool.flute * 0.8, 1.5 * d)) });
  }
  if (kind === "drill") {
    out.peck = strategy === "simple" ? null : strategy === "chipbreak" ? r1(tool.peck / 2) : tool.peck;
  }
  if (kind === "bore") out.pitch = r1(Math.min(1, d * 0.1));
  return out;
}

// The suggested tool for a kind and a width to fit: the largest that fits, with room.
export function suggestTool(kind, { maxDiameter = Infinity, diameter = null, pitch = null } = {}, library = DEMO_TOOLS) {
  const types = KINDS[kind]?.tools || [];
  let pool = library.filter((tool) => types.includes(tool.type));
  if (kind === "drill" && diameter != null) return pool.find((tool) => Math.abs(tool.diameter - diameter) < 1e-6) || null;
  if (kind === "thread" && pitch != null) pool = pool.filter((tool) => pitch >= tool.minPitch && pitch <= tool.maxPitch);
  if (kind !== "facing") pool = pool.filter((tool) => tool.type !== "face_mill");
  const fitting = pool.filter((tool) => tool.diameter <= maxDiameter + 1e-9).sort((a, b) => b.diameter - a.diameter);
  return fitting[0] || null;
}
