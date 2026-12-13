// Manifest: what exists and how to draw its controls. Everything the
// workbench knows about a kind arrives here; the UI never names a kind id.
import { api } from '../src/api.ts';
import { sentence } from '../src/lib/format.ts';

export class Manifest {
  constructor(data) {
    this.data = data;
    this.kinds = new Map((data.toolpathKinds ?? []).map((k) => [k.id, k]));
    this.features = new Map((data.featureKinds ?? []).map((k) => [k.id, k]));
    this.entities = data.entityKinds ?? {};
    this.libraries = data.libraries ?? {};
    this.layers = data.layerTypes ?? [];
    this.setupRoute = data.setupRoute ?? [];
    this.operationRoute = data.operationRoute ?? [];
    // An inspectable kind can be absent from the ordinary authoring commands.
    this.authoringKinds = new Map();
    for (const command of data.commands ?? []) for (const method of command.methods ?? []) {
      const kind = this.methodKind(method);
      if (kind && this.availability(kind.id).available) this.authoringKinds.set(kind.id, kind);
    }
  }

  static async load() {
    return new Manifest(await api.manifest());
  }

  kind(id) { return this.kinds.get(id); }

  kindLabel(id) { return this.kind(id)?.name ?? sentence(id); }

  methodKind(method) {
    return method.available === false ? undefined : this.kind(method.kind);
  }

  // Availability is the server's answer for this build; a kind with no schema cannot be planned.
  availability(id) {
    const kind = this.kind(id);
    if (!kind) return {available:false, why:'This server does not offer it.'};
    if (kind.available === false) return {available:false, why:kind.reason || 'No strategy available yet.'};
    const cells = kind.schema?.app_supported ?? kind.schema?.appSupported;
    if (Array.isArray(cells) && !cells.length) return {available:false, why:'The app does not plan this toolpath yet.'};
    return {available:true};
  }

  // The fields a toolpath kind shows: all but the hidden ones.
  fields(id) {
    return (this.kind(id)?.schema?.fields ?? []).filter((f) => f.tier !== 'hidden');
  }

  feature(kindId) {
    return this.features.get(kindId) ?? {id:kindId, label:sentence(kindId), dimensions:''};
  }

  entity(type) { return this.entities[type] ?? {label:sentence(type), fields:[]}; }

  library(name) { return this.libraries[name] ?? []; }
}
