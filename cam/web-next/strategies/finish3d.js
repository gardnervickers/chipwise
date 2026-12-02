// Focused limit controls use short captions and the full slope range when unset.
export const finish3d = {
  panelFields: {
    floorZ:{label:'Depth limit Z', unit:'mm'},
    slopeMin:{label:'Minimum slope', unit:'°', default:0},
    slopeMax:{label:'Maximum slope', unit:'°', default:90},
  },
};

export const rest = {...finish3d, reservedExtras:['finishStrategy']};
