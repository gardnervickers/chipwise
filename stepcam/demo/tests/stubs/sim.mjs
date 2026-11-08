// Stands in for sim.js under Node: the problem scan finds nothing and the stock is not drawn.
// These tests are about what the page lets you save, not about the simulation.
export const ON_SIZE_MM = 0.05;
export const GOUGE_MM = 0.1;

export class StockSim {
  constructor() { this.mesh = {}; this.gouge = 0; this.skippedSide = false; }
  setTarget() {}
  update() {}
  dispose() {}
  reset() {}
  seek() {}
  intrudes() { return 0; }
  cutSegment() {}
  tally() {
    const side = { size: 1, left: 0, most: 0, gouged: 0 };
    return { top: side, bottom: side };
  }
}
