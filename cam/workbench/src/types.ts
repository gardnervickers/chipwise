// The shapes the server sends. Loose on purpose: the manifest describes
// kinds and fields, and the workbench never names a kind id.
export type Job = Record<string, any> & {jobId: string, rev: number, setups: Setup[]};
export type Setup = Record<string, any> & {id: string, ops: Op[]};
export type Op = Record<string, any> & {id: string, kind: string, name: string};
export type Feature = Record<string, any> & {id: string, kind: string};

export interface TargetFact {
  label: string;
  value: string | number;
  unit?: string;
}

export interface TargetGroup {
  label?: string;
  facts: TargetFact[];
}

export interface SurfacePatchMesh {
  vertices: [number, number, number][];
  triangles: [number, number, number][];
}

export interface MachiningTarget {
  operation: string;
  setup: string;
  kind: string;
  tool: string;
  summary: string;
  groups: TargetGroup[];
  exterior?: {
    requestedFloorZ: number;
    floorZ: number;
    bottomAllowance: number;
    tipZ: number;
    viseLimited: boolean;
    text: string;
  };
  surfacePatchCount?: number;
  surfacePatchMesh?: SurfacePatchMesh;
}
