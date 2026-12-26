// The phoenix as data: every feather is a curve with a width, so the bird needs no model file.
// Units: the wing's span is about 5. The bird faces the viewer with its wings raised.
export type Vec3 = [number, number, number];

/** What a feather is, for the shaders. */
export const KIND = { feather: 0, tail: 1, beak: 2, eye: 3 } as const;

/** Floats per feather: root 3, dir 3, bend 3, shape 3 (width, side, kind), look 3 (heat, seed, length). */
export const FEATHER_FLOATS = 15;
/** Floats per ember: a place on the bird 3, its seeds 4, side 1. */
export const EMBER_FLOATS = 8;

/** The same numbers on every visit (mulberry32), so the bird always has the same shape. */
export function random(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const lerp = (a: number, b: number, t: number) => a + (b - a) * t;
const rad = (deg: number) => (deg * Math.PI) / 180;

/** A value on a broken line through `points` ([at, value], in order). */
function along(points: [number, number][], at: number): number {
  for (let i = 1; i < points.length; i++) {
    const [x1, y1] = points[i];
    const [x0, y0] = points[i - 1];
    if (at <= x1) {
      const k = (at - x0) / (x1 - x0);
      return lerp(y0, y1, k * k * (3 - 2 * k));
    }
  }
  return points[points.length - 1][1];
}

interface Feather { root: Vec3; dir: Vec3; bend: Vec3; width: number; side: number; kind: number; heat: number }

/** The wing's arm from the shoulder (0) to the last finger (1). */
const ARM_X: [number, number][] = [[0, 0.14], [0.35, 0.62], [0.65, 1.02], [1, 1.36]];
const ARM_Y: [number, number][] = [[0, 0.36], [0.35, 0.66], [0.65, 1.1], [1, 1.52]];
const FAN: [number, number][] = [[0, -84], [0.35, -52], [0.65, -8], [0.85, 32], [1, 64]];
const REACH: [number, number][] = [[0, 0.72], [0.35, 1.0], [0.65, 1.42], [0.85, 1.62], [1, 1.5]];

function wing(side: number, rnd: () => number): Feather[] {
  const out: Feather[] = [];
  // Back to front: the long flight feathers, then shorter and shorter rows over their roots.
  const rows = [
    { n: 25, reach: 1, width: 0.1, bend: 0.3, heat: 0.5, z: 0 },
    { n: 24, reach: 0.6, width: 0.085, bend: 0.2, heat: 0.66, z: 0.03 },
    { n: 26, reach: 0.36, width: 0.066, bend: 0.12, heat: 0.8, z: 0.06 },
    { n: 28, reach: 0.2, width: 0.05, bend: 0.07, heat: 0.95, z: 0.09 },
  ];
  for (const row of rows) {
    for (let i = 0; i < row.n; i++) {
      const u = i / (row.n - 1);
      const angle = rad(along(FAN, u) + (rnd() - 0.5) * 5);
      const len = along(REACH, u) * row.reach * lerp(0.94, 1.06, rnd());
      const dx = Math.cos(angle);
      const dy = Math.sin(angle);
      const z = row.z + 0.16 - u * 0.22;
      out.push({
        root: [side * along(ARM_X, u), along(ARM_Y, u), z],
        dir: [side * dx * len, dy * len, -0.18 * len],
        // Each feather curves away from the wing's leading edge.
        bend: [side * dy * len * row.bend, -dx * len * row.bend, 0.16 * len],
        width: row.width * lerp(0.9, 1.15, rnd()),
        side, kind: KIND.feather, heat: row.heat,
      });
    }
  }
  return out;
}

function tail(rnd: () => number): Feather[] {
  const out: Feather[] = [];
  const n = 11;
  for (let i = 0; i < n; i++) {
    const k = (i / (n - 1)) * 2 - 1;
    const angle = rad(-90 + k * 36);
    const len = lerp(2.75, 1.7, Math.abs(k) ** 1.3) * lerp(0.95, 1.05, rnd());
    out.push({
      root: [k * 0.1, -0.42, -0.1],
      dir: [Math.cos(angle) * len, Math.sin(angle) * len, -0.2],
      bend: [k * 0.95, 0.55 * k * k, 0.3],
      width: 0.1, side: 0, kind: KIND.tail, heat: 0.7,
    });
  }
  for (let i = 0; i < 13; i++) {
    const k = (i / 12) * 2 - 1;
    const angle = rad(-90 + k * 52);
    out.push({
      root: [k * 0.14, -0.3, 0],
      dir: [Math.cos(angle) * 0.8, Math.sin(angle) * 0.8, 0],
      bend: [k * 0.14, 0.05, 0.05],
      width: 0.075, side: 0, kind: KIND.feather, heat: 0.75,
    });
  }
  return out;
}

/** The middle of the body, neck and head from the tail (0) to the crown (1), and how wide it is there. */
const SPINE_X: [number, number][] = [[0, 0], [0.55, 0], [0.78, -0.07], [1, 0.03]];
const SPINE_Y: [number, number][] = [[0, -0.5], [0.55, 0.42], [0.78, 0.84], [1, 1.16]];
const GIRTH: [number, number][] = [[0, 0.09], [0.3, 0.24], [0.5, 0.24], [0.72, 0.115], [0.88, 0.1], [1, 0.085]];

function body(rnd: () => number): Feather[] {
  const out: Feather[] = [];
  const rows = 26;
  // Like roof tiles: a higher row lies over the one below it.
  for (let r = 0; r < rows; r++) {
    const v = r / (rows - 1);
    const girth = along(GIRTH, v);
    const n = Math.max(4, Math.round(girth * 38));
    for (let i = 0; i < n; i++) {
      const a = ((i + (r % 2) * 0.5) / n) * Math.PI - Math.PI / 2;
      const x = Math.sin(a);
      const len = lerp(0.3, 0.13, v) * lerp(0.85, 1.15, rnd());
      out.push({
        root: [along(SPINE_X, v) + x * girth, along(SPINE_Y, v), 0.12 + Math.cos(a) * girth],
        dir: [x * len * 0.35, -len, 0.02],
        bend: [0, 0, -0.03],
        width: lerp(0.062, 0.032, v), side: 0, kind: KIND.feather, // Lit from the middle, so the breast looks round.
        heat: lerp(0.62, 1.0, v) * lerp(1.12, 0.5, Math.abs(x) ** 2),
      });
    }
  }
  return out;
}

/** The head looks to the right: a crest behind it, the beak in front, one eye. */
function head(): Feather[] {
  const out: Feather[] = [];
  const at: Vec3 = [0.05, 1.14, 0.24];
  for (let i = 0; i < 7; i++) {
    const k = i / 6;
    const angle = rad(lerp(172, 92, k));
    const len = lerp(0.42, 0.78, Math.sin(k * Math.PI));
    out.push({
      root: [at[0] - 0.02, at[1] + 0.03, at[2]],
      dir: [Math.cos(angle) * len, Math.sin(angle) * len, 0],
      bend: [-0.14, -0.1, 0],
      width: 0.034, side: 0, kind: KIND.feather, heat: 0.95,
    });
  }
  for (let i = 0; i < 9; i++) {
    const angle = rad(lerp(150, 330, i / 8));
    out.push({
      root: [at[0] + 0.045, at[1] + 0.005, at[2] + 0.05],
      dir: [Math.cos(angle) * 0.16, Math.sin(angle) * 0.13, 0],
      bend: [-0.02, 0, 0],
      width: 0.045, side: 0, kind: KIND.feather, heat: 1.15,
    });
  }
  out.push({ root: [at[0] + 0.06, at[1], at[2] + 0.06], dir: [0.26, 0.02, 0], bend: [0, -0.11, 0], width: 0.06, side: 0, kind: KIND.beak, heat: 1.3 });
  out.push({ root: [at[0] + 0.035, at[1] + 0.022, at[2] + 0.09], dir: [0.044, 0, 0], bend: [0, 0, 0], width: 0.022, side: 0, kind: KIND.eye, heat: 1.5 });
  return out;
}

export function feathers(): Feather[] {
  const rnd = random(7);
  return [...tail(rnd), ...wing(-1, rnd), ...wing(1, rnd), ...body(rnd), ...head()];
}

/** The feathers as one buffer, `FEATHER_FLOATS` each, back to front. */
export function featherBuffer(list = feathers()): Float32Array<ArrayBuffer> {
  const rnd = random(11);
  const out = new Float32Array(list.length * FEATHER_FLOATS);
  list.forEach((f, i) => {
    out.set([...f.root, ...f.dir, ...f.bend, f.width, f.side, f.kind, f.heat, rnd(), Math.hypot(...f.dir)], i * FEATHER_FLOATS);
  });
  return out;
}

/** `count` embers, each with a place on a feather it burns off from. */
export function emberBuffer(count: number, list = feathers()): Float32Array<ArrayBuffer> {
  const rnd = random(23);
  const flying = list.filter((f) => f.kind < KIND.beak);
  // Long feathers get more: the embers follow the bird's surface, not the number of its feathers.
  const sums: number[] = [];
  let sum = 0;
  for (const f of flying) sums.push((sum += Math.hypot(...f.dir)));
  const out = new Float32Array(count * EMBER_FLOATS);
  for (let i = 0; i < count; i++) {
    const pick = rnd() * sum;
    let lo = 0;
    let hi = sums.length - 1;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (sums[mid] < pick) lo = mid + 1;
      else hi = mid;
    }
    const f = flying[lo];
    const t = Math.sqrt(rnd());
    const off = (rnd() - 0.5) * f.width;
    out.set([
      f.root[0] + f.dir[0] * t + f.bend[0] * t * t + off,
      f.root[1] + f.dir[1] * t + f.bend[1] * t * t + off,
      f.root[2] + f.dir[2] * t + f.bend[2] * t * t,
      rnd(), rnd(), rnd(), rnd(), f.side,
    ], i * EMBER_FLOATS);
  }
  return out;
}
