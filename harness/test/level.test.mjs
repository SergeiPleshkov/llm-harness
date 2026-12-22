import { test } from 'node:test';
import assert from 'node:assert/strict';
import { findUp, level } from '../../server/media/level.mjs';

const lean = ([x, y, z], degrees) => { const a = degrees * Math.PI / 180, c = Math.cos(a), s = Math.sin(a); return [x, y * c - z * s, y * s + z * c]; };
const BOX = [[0, 1, 3], [0, 3, 2], [4, 6, 7], [4, 7, 5], [0, 4, 5], [0, 5, 1], [2, 3, 7], [2, 7, 6], [0, 2, 6], [0, 6, 4], [1, 5, 7], [1, 7, 3]];
const box = (w, h, d) => [0, 1, 2, 3, 4, 5, 6, 7].map((i) => [i & 1 ? w : -w, i & 2 ? h : -h, i & 4 ? d : -d]);
// a cone has no flat surface but its base: a small base and a wide shallow slope leave the decision to the resting plane
function cone(n = 48) {
  const points = [[0, 0.6, 0]], corners = [];
  for (let i = 0; i < n; i++) points.push([Math.cos(2 * Math.PI * i / n), 0, Math.sin(2 * Math.PI * i / n)]);
  for (let i = 0; i < n; i++) corners.push([0, 1 + (i + 1) % n, 1 + i]);
  return { points, corners };
}

function glb({ points, corners }) {
  const positions = Buffer.from(new Float32Array(points.flat()).buffer), indices = Buffer.from(new Uint32Array(corners.flat()).buffer);
  const bin = Buffer.concat([positions, indices]);
  let head = Buffer.from(JSON.stringify({ asset: { version: '2.0' }, scene: 0, scenes: [{ nodes: [0] }], nodes: [{ mesh: 0 }],
    meshes: [{ primitives: [{ attributes: { POSITION: 0 }, indices: 1 }] }], buffers: [{ byteLength: bin.length }],
    bufferViews: [{ buffer: 0, byteLength: positions.length }, { buffer: 0, byteOffset: positions.length, byteLength: indices.length }],
    accessors: [{ bufferView: 0, componentType: 5126, count: points.length, type: 'VEC3' }, { bufferView: 1, componentType: 5125, count: corners.length * 3, type: 'SCALAR' }] }));
  head = Buffer.concat([head, Buffer.alloc((4 - head.length % 4) % 4, ' ')]);
  const u32 = (v) => { const b = Buffer.alloc(4); b.writeUInt32LE(v); return b; };
  return Buffer.concat([Buffer.from('glTF'), u32(2), u32(28 + head.length + bin.length), u32(head.length), Buffer.from('JSON'), head, u32(bin.length), Buffer.from('BIN\0'), bin]);
}
const rotate = ([x, y, z, w], v) => { // by a quaternion
  const t = [2 * (y * v[2] - z * v[1]), 2 * (z * v[0] - x * v[2]), 2 * (x * v[1] - y * v[0])];
  return [v[0] + w * t[0] + y * t[2] - z * t[1], v[1] + w * t[1] + z * t[0] - x * t[2], v[2] + w * t[2] + x * t[1] - y * t[0]];
};

test('a leaning box is turned upright by its flat surfaces', () => {
  const { glb: out, turned, found } = level(glb({ points: box(1, 0.6, 0.8).map((p) => lean(p, 9)), corners: BOX }));
  assert.equal(found.way, 'flat');
  assert.ok(Math.abs(turned - 9) < 0.05, `turned by ${turned}`);
  assert.equal(out.readUInt32LE(8), out.length);
  const json = JSON.parse(out.toString('utf8', 20, 20 + out.readUInt32LE(12)));
  const root = json.nodes[json.scenes[0].nodes[0]];
  assert.deepEqual(root.children, [0]);
  const up = rotate(root.rotation, lean([0, 1, 0], 9));
  assert.ok(up[1] > 0.99999, `up is ${up}`);
});

test('without flat surface the plane it stands on decides', () => {
  const { points, corners } = cone();
  const found = findUp({ points: points.map((p) => lean(p, -7)), corners });
  assert.equal(found.way, 'rest');
  assert.ok(Math.abs(found.degrees - 7) < 0.5, `leans by ${found.degrees}`);
});

test('an upright model and one that would need a large turn stay as they are', () => {
  for (const degrees of [0, 38]) {
    const file = glb({ points: box(1, 1, 1).map((p) => lean(p, degrees)), corners: BOX });
    assert.equal(level(file).glb, file);
  }
});
