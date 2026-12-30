export type Point3 = [number, number, number];

export type StockCursor = {source: 'planned', index: number, progress: number} |
  {source: 'decodedEnd', program: string};

export interface StockScope {
  job: string;
  rev: number;
  state: string;
  setup: string;
  cursor: StockCursor;
}

export type StockMeasure = {kind: 'point', point: Point3} |
  {kind: 'region', min: Point3, max: Point3} |
  {kind: 'normal', point: Point3, face: number, triangle: number, reach: number} |
  {kind: 'peak', face: number, allowance: number, limit: number};

interface Witness {
  min: Point3;
  max: Point3;
  local: Point3;
}

export interface StockAnswer {
  unsupported?: string;
  verdict?: 'clear' | 'material' | 'unknown' | 'aboveLimit' | 'withinLimit' |
    'openEnded' | 'attached' | 'attachmentBound' | 'unattached';
  presence?: 'material' | 'clear' | 'unknown';
  interval?: {low: number, high: number} | null;
  units?: 'mm' | 'mm²' | 'mm³' | null;
  witness?: Witness | null;
  airWitness?: Witness | null;
  normal?: Point3;
  reason?: string | null;
  achieved?: boolean;
  censored?: boolean;
  meshDeflectionMm?: number | null;
  sourceErrorMm?: number | null;
  unresolvedAreaMm2?: number | null;
}

function sameCursor(a: StockCursor, b: StockCursor) {
  if (a.source === 'planned') return b?.source === 'planned' && a.index === b.index && a.progress === b.progress;
  return b?.source === 'decodedEnd' && a.program === b.program;
}

function sameMeasure(query: StockMeasure, reply: any) {
  return reply && Object.entries(query).every(([key,value]) => {
    const other = reply[key];
    return Array.isArray(value) ? Array.isArray(other) && other.length === value.length &&
      value.every((n,i) => n === other[i]) : value === other;
  });
}

function hasPoint(value: unknown): value is Point3 {
  return Array.isArray(value) && value.length === 3 && value.every(Number.isFinite);
}

function validWitness(witness: Witness, query: StockMeasure) {
  if (!hasPoint(witness.min) || !hasPoint(witness.max) || !hasPoint(witness.local) ||
      witness.min.some((low,i) => low > witness.max[i])) return false;
  // These requests use the setup coordinate axes. Surface witnesses also
  // carry local coordinates in their own outward frame.
  if (query.kind === 'region') return witness.local.every((n,i) => n >= query.min[i] && n <= query.max[i]);
  if (query.kind === 'point') return witness.local.every((n,i) => n === query.point[i]);
  return true;
}

export function stockAnswer(scope: StockScope, query: StockMeasure, generation: number, reply: any): StockAnswer {
  if (reply?.job !== scope.job || reply?.rev !== scope.rev || reply?.state !== scope.state ||
      reply?.setup !== scope.setup || reply?.generation !== generation || !sameCursor(scope.cursor, reply?.cursor) ||
      !sameMeasure(query, reply?.query)) {
    throw new Error('The reply belongs to another stock source or check.');
  }
  const result: StockAnswer = reply.result;
  if (typeof result?.unsupported === 'string') return result;
  const interval = result?.interval;
  if (!result?.verdict || !Object.hasOwn(verdicts, result.verdict) ||
      interval && (!Number.isFinite(interval.low) || !Number.isFinite(interval.high) ||
        interval.low < 0 || interval.high < interval.low || result.units !== 'mm') ||
      (result.verdict === 'material' || result.verdict === 'aboveLimit') && !result.witness ||
      result.witness && !validWitness(result.witness, query) ||
      result.airWitness && !validWitness(result.airWitness, query)) {
    throw new Error('The stock result was incomplete.');
  }
  return result;
}

const verdicts = {
  clear: 'Modeled clear',
  material: 'Modeled material present',
  aboveLimit: 'Peak above limit',
  withinLimit: 'Peak within limit',
  openEnded: 'Open-ended attachment check',
  attached: 'Attached stock',
  attachmentBound: 'Attachment thickness unresolved',
  unattached: 'No attachment at the pick',
  unknown: '',
};

export function stockVerdict(query: StockMeasure, answer: StockAnswer) {
  if (answer.unsupported) return 'Measurement unavailable';
  const wording = verdicts[answer.verdict ?? 'unknown'];
  if (wording) return wording;
  return {point:'Point unresolved', region:'Region unresolved', peak:'Peak unresolved',
    normal:'Attachment unresolved'}[query.kind];
}

// Round displayed bounds outwards. Keep the full value for very small bounds
// and preserve the precision of a threshold decision in the reply.
export function displayBound(n: number, bound: 'lower' | 'upper', decimals = 6): string {
  const digits = 10 ** decimals;
  const scaled = n * digits;
  if (!Number.isSafeInteger(Math.trunc(scaled))) return String(n);
  const value = (bound === 'lower' ? Math.floor(scaled) : Math.ceil(scaled)) / digits;
  if (bound === 'lower' ? value > n : value < n) return String(n);
  return String(value);
}

export function witnessPoint(witness: Witness | null | undefined): Point3 | undefined {
  if (!witness) return undefined;
  const between = (i: number) => witness.min[i] + (witness.max[i] - witness.min[i]) / 2;
  return [between(0), between(1), between(2)];
}
