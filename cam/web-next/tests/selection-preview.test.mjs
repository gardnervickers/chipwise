import assert from 'node:assert/strict';
import test from 'node:test';
import * as THREE from '../vendor/three.module.min.js';
import { chartToDisplay, drawPanelPreview, tangentFaces } from '../selection-preview.js';

const identity = {originModel:[0,0,0],rotation:[[1,0,0],[0,1,0],[0,0,1]]};
const index = {originModel:[1,2,3],rotation:[[0,1,0],[0,0,1],[1,0,0]]};
function mesh(positions,faces) {
  const geometry = new THREE.BufferGeometry().setAttribute('position',new THREE.Float32BufferAttribute(positions,3));
  geometry.userData.faceIds = faces;
  return new THREE.Mesh(geometry);
}

function preview(key,draft,{op = {}, features = [], fixtures = new THREE.Group()} = {}) {
  const part = new THREE.Group();
  part.add(mesh([0,0,0,4,0,0,4,4,0, 0,0,0,0,4,0,0,4,4],['face-0','face-1']));
  const layer = new THREE.Group();
  drawPanelPreview(layer,part,fixtures,{key,draft},op,{frame:identity},features);
  return layer.children[0];
}

test('tangent chains cross every eligible shared edge including the exact angle threshold', () => {
  const features = [
    {kind:'face',id:'face-1',adjacent:[{face:'face-2',angleDeg:1}]},
    {kind:'face',id:'face-2',adjacent:[{face:'face-1',angleDeg:1},{face:'face-3',angleDeg:5}]},
    {kind:'face',id:'face-3',adjacent:[{face:'face-2',angleDeg:5},{face:'face-4',angleDeg:5.01}]},
    {kind:'face',id:'face-4'},
  ];
  assert.deepEqual(tangentFaces(features,'face-1',5),['face-1','face-2','face-3']);
  assert.deepEqual(tangentFaces(features,'face-1',.99),['face-1']);
  assert.deepEqual(tangentFaces(features,'face-2',5.01),['face-2','face-1','face-3','face-4']);
});

test('indexed preview transforms operation chart points through the physical part into the displayed setup', () => {
  const op = {orientation:{kind:'rotary'},readouts:{selectionFrame:index}};
  const setup = {frame:{originModel:[10,20,30],rotation:[[0,-1,0],[1,0,0],[0,0,1]]}};
  // Chart [7,8,9] is part [10,9,11] and setup [11,0,-19].
  assert.deepEqual(new THREE.Vector3(7,8,9).applyMatrix4(chartToDisplay(op,setup)).toArray(),[11,0,-19]);
  assert.equal(chartToDisplay({orientation:op.orientation},setup),undefined);
});

test('rectangle and reversed edge-loop arrows point outward for a positive offset, inward for a negative offset', () => {
  const rect = {mode:'rectangle',minX:0,maxX:6,minY:0,maxY:2,offset:2};
  const rectangle = preview('boundary',rect);
  assert.equal(rectangle.children[0].geometry.attributes.position.count,5);
  const arrow = rectangle.children[1].geometry.attributes.position;
  assert.equal(arrow.getY(1)-arrow.getY(0),-2);
  const features = [{kind:'edge',id:'edge-0',vertices:[7,7],points:[[0,0,0],[0,2,0],[6,2,0],[6,0,0],[0,0,0]]}];
  for (const offset of [2,-2]) {
    const edgeLoop = preview('boundary',{mode:'edgeLoop',edges:['edge-0'],offset},{features});
    const line = edgeLoop.children[1].geometry.attributes.position;
    assert.equal(line.getY(1)-line.getY(0),offset);
  }
});

test('slope preview follows the resolved tool axis; avoid faces can lie outside the target or slope band', () => {
  const avoids = [{name:'Face',faces:['face-0'],clearance:2}];
  const op = {id:'finish',orientation:{kind:'rotary'},readouts:{selectionFrame:index},planFaces:['face-1']};
  const fixtures = new THREE.Group();
  for (const scope of [['finish'],['other']]) {
    const fixture = mesh([0,0,0,4,0,0,4,4,0]);
    fixture.geometry.userData.appliesTo = scope;
    fixtures.add(fixture);
  }
  const group = preview('limits',{slopeMin:0,slopeMax:1,avoid:avoids},{op,fixtures});
  assert.equal(group.children.length,3);
  assert.deepEqual(group.children.map((object) => object.type),['Mesh','Mesh','LineSegments']);
  // Chart normal is part +X, so the vertical face is blue and XY is the red avoid.
  for (const [i,axis] of [[0,'x'],[1,'z']]) {
    const positions = group.children[i].geometry.attributes.position;
    for (let j = 0; j < positions.count; j++) {
      assert.equal(new THREE.Vector3().fromBufferAttribute(positions,j).applyMatrix4(group.matrix)[axis],0);
    }
  }
});
