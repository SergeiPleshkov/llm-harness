// Turns a finished 3D model upright. Pixal3D takes every picture for a level view, so a photo from slightly above gives a
// model that leans by that angle. The shape itself shows what upright is:
//   flat: the direction that most nearly horizontal surface shares (a seat, a lid, the top and bottom of a box);
//   rest: the plane the object would stand on, for objects with little flat surface.
// The turn is written into the GLB as one node around the scene; the mesh stays as it is.
const cos = (degrees) => Math.cos(degrees * Math.PI / 180);
const CONE = cos(40); // only surface this close to horizontal counts, seen from above or below
const NEAR = cos(4); // normals this close belong to one flat direction
const MIN_FLAT = 0.15; // share of that surface that must agree, otherwise the resting plane decides
const MAX_TURN = 30; // degrees; a larger turn is a mistake
const MIN_TURN = 0.2;

const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const sub = (a, b) => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
const cross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
const unit = (a) => { const l = Math.hypot(...a); return a.map((v) => v / l); };

function parse(glb) {
  if (glb.toString('latin1', 0, 4) !== 'glTF' || glb.toString('latin1', 16, 20) !== 'JSON') throw new Error('not a GLB');
  const length = glb.readUInt32LE(12);
  return { json: JSON.parse(glb.toString('utf8', 20, 20 + length)), rest: glb.subarray(20 + length) };
}

// All triangles as corner positions, or null when the file is laid out in a way this does not read.
function triangles({ json, rest }) {
  if (json.nodes?.some((n) => n.matrix || n.rotation || n.scale || n.translation)) return null;
  const bin = rest.subarray(8);
  const read = (index, size, types) => {
    const a = json.accessors[index], view = json.bufferViews[a.bufferView], type = types[a.componentType];
    if (!type || a.sparse || (view.byteStride ?? type.BYTES_PER_ELEMENT * size) !== type.BYTES_PER_ELEMENT * size) return null;
    const from = (view.byteOffset ?? 0) + (a.byteOffset ?? 0);
    return new type(Uint8Array.from(bin.subarray(from, from + a.count * size * type.BYTES_PER_ELEMENT)).buffer);
  };
  const points = [], corners = [];
  for (const p of json.meshes.flatMap((m) => m.primitives)) {
    const v = read(p.attributes.POSITION, 3, { 5126: Float32Array });
    const f = p.indices === undefined ? null : read(p.indices, 1, { 5125: Uint32Array, 5123: Uint16Array });
    if (!v || !f || (p.mode ?? 4) !== 4) return null;
    const first = points.length;
    for (let i = 0; i < v.length; i += 3) points.push([v[i], v[i + 1], v[i + 2]]);
    for (let i = 0; i < f.length; i += 3) corners.push([first + f[i], first + f[i + 1], first + f[i + 2]]);
  }
  return { points, corners };
}

function flatDirection(normals, areas) {
  const near = [];
  let total = 0;
  normals.forEach((n, i) => { if (Math.abs(n[1]) > CONE) { near.push([n[1] < 0 ? n.map((v) => -v) : n, areas[i]]); total += areas[i]; } });
  if (!total) return { share: 0 };
  // 20000 samples, spread evenly over the surface
  const samples = [], step = total / 20000;
  let sum = 0, next = step / 2;
  for (const [n, a] of near) { sum += a; for (; next < sum; next += step) samples.push(n); }
  const count = (d) => { let c = 0; for (const s of samples) if (dot(s, d) > cos3) c++; return c; };
  const cos3 = cos(3);
  let best = samples[0], score = 0;
  for (let i = 0; i < samples.length; i += 10) { const c = count(samples[i]); if (c > score) { score = c; best = samples[i]; } }
  for (let i = 0; i < 10; i++) {
    const mean = [0, 0, 0];
    for (const s of samples) if (dot(s, best) > NEAR) for (let k = 0; k < 3; k++) mean[k] += s[k];
    best = unit(mean);
  }
  return { up: best, share: score / samples.length };
}

// The plane under the centre of the surface that has every point above it. Starts with a triangle far below and wide
// around, and moves one corner at a time to the point furthest below the plane.
function restingPlane(points, centre) {
  const inside = (t) => {
    const side = (a, b) => (b[0] - a[0]) * (centre[2] - a[2]) - (b[2] - a[2]) * (centre[0] - a[0]);
    const s = [side(t[0], t[1]), side(t[1], t[2]), side(t[2], t[0])];
    return s.every((v) => v >= 0) || s.every((v) => v <= 0);
  };
  const upwards = (t) => { const n = unit(cross(sub(t[1], t[0]), sub(t[2], t[0]))); return n[1] < 0 ? n.map((v) => -v) : n; };
  const far = 1e3 * Math.max(...points.reduce((m, p) => p.map((v, k) => Math.max(m[k], Math.abs(v))), [1e-6, 1e-6, 1e-6]));
  const high = [[-far, far, -far], [far, far, -far], [0, far, 2 * far]]; // above everything, so that every point is below
  let t = high;
  for (let round = 0; round < 500; round++) {
    const n = upwards(t);
    let lowest = null, depth = -far * 1e-9;
    for (const p of points) { const d = dot(n, sub(p, t[0])) / n[1]; if (d < depth) { depth = d; lowest = p; } }
    if (!lowest) return t.some((p) => high.includes(p)) ? null : n;
    const moved = [0, 1, 2].map((i) => t.map((p, k) => (k === i ? lowest : p))).filter((c) => Math.abs(cross(sub(c[1], c[0]), sub(c[2], c[0]))[1]) > 1e-12 && inside(c));
    if (!moved.length) return null;
    t = moved[0];
  }
  return null;
}

// Which way is up in the model, how it was found, and by how many degrees it leans.
export function findUp({ points, corners }) {
  const normals = [], areas = [], centre = [0, 0, 0];
  let total = 0;
  for (const c of corners) {
    const [p, q, r] = c.map((i) => points[i]);
    const n = cross(sub(q, p), sub(r, p)), a = Math.hypot(...n);
    if (!(a > 1e-14)) continue;
    normals.push(n.map((v) => v / a)); areas.push(a); total += a;
    for (let k = 0; k < 3; k++) centre[k] += a * (p[k] + q[k] + r[k]) / 3;
  }
  if (!total) return null;
  const flat = flatDirection(normals, areas);
  let way = 'flat', up = flat.up;
  if (!(flat.share >= MIN_FLAT)) {
    const plane = restingPlane(points, centre.map((v) => v / total));
    if (plane) { way = 'rest'; up = plane; }
  }
  return up ? { up, way, share: flat.share, degrees: Math.acos(Math.min(1, up[1])) * 180 / Math.PI } : null;
}

// Returns the turned GLB and the turn in degrees; the same file and 0 when there is nothing to turn.
export function level(glb) {
  const file = parse(glb), mesh = triangles(file), found = mesh && findUp(mesh);
  if (!found || found.degrees > MAX_TURN || found.degrees < MIN_TURN) return { glb, turned: 0, found };
  // the shortest turn that brings up to +y, around the axis up x y
  const half = found.degrees * Math.PI / 360, axis = unit(cross(found.up, [0, 1, 0]));
  const { json, rest } = file, scene = json.scenes[json.scene ?? 0];
  json.nodes.push({ name: 'upright', rotation: [...axis.map((v) => v * Math.sin(half)), Math.cos(half)], children: scene.nodes });
  scene.nodes = [json.nodes.length - 1];
  let head = Buffer.from(JSON.stringify(json));
  head = Buffer.concat([head, Buffer.alloc((4 - head.length % 4) % 4, ' ')]);
  const start = Buffer.alloc(20);
  start.write('glTF', 0, 'latin1'); start.writeUInt32LE(2, 4); start.writeUInt32LE(20 + head.length + rest.length, 8);
  start.writeUInt32LE(head.length, 12); start.write('JSON', 16, 'latin1');
  return { glb: Buffer.concat([start, head, rest]), turned: found.degrees, found };
}
