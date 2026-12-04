// Manifest: what exists and how to draw its controls. Everything the
// workbench knows about a kind arrives here; the UI never names a kind id.
import { api } from '../api.js';
import { sentence } from '../format.js';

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
  }

  static async load() {
    return new Manifest(await api.manifest());
  }

  kind(id) { return this.kinds.get(id); }

  kindLabel(id) { return this.kind(id)?.name ?? sentence(id); }

  // Availability is the server's answer for this build; a kind with no schema cannot be planned.
  availability(id) {
    const kind = this.kind(id);
    if (!kind) return {available:false, why:'This server does not offer it.'};
    if (kind.available === false) return {available:false, why:kind.reason || 'No strategy available yet.'};
    const cells = kind.schema?.app_supported ?? kind.schema?.appSupported;
    if (Array.isArray(cells) && !cells.length) return {available:false, why:'The app does not plan this toolpath yet.'};
    return {available:true};
  }

  // Fields of a toolpath kind, grouped by tier: essential first, the rest behind "More settings".
  fields(id) {
    return (this.kind(id)?.schema?.fields ?? []).filter((f) => f.tier !== 'hidden');
  }

  feature(kindId) {
    return this.features.get(kindId) ?? {id:kindId, label:sentence(kindId), dimensions:''};
  }

  entity(type) { return this.entities[type] ?? {label:sentence(type), fields:[]}; }

  library(name) { return this.libraries[name] ?? []; }
}
