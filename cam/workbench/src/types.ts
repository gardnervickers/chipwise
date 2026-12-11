// The shapes the server sends. Loose on purpose: the manifest describes
// kinds and fields, and the workbench never names a kind id.
export type Job = Record<string, any> & {jobId: string, rev: number, setups: Setup[]};
export type Setup = Record<string, any> & {id: string, ops: Op[]};
export type Op = Record<string, any> & {id: string, kind: string, name: string};
export type Feature = Record<string, any> & {id: string, kind: string};
