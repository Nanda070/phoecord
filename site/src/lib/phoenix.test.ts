// The phoenix's shape is made of numbers only: whole, the same on every visit, and inside its frame.
import { test } from "node:test";
import assert from "node:assert/strict";
import { EMBER_FLOATS, FEATHER_FLOATS, KIND, emberBuffer, featherBuffer, feathers } from "./phoenix/bird.ts";

test("the bird has two equal wings, a tail, one beak and one eye", () => {
  const list = feathers();
  const count = (kind: number) => list.filter((f) => f.kind === kind).length;
  assert.equal(list.filter((f) => f.side === -1).length, list.filter((f) => f.side === 1).length);
  assert.deepEqual([count(KIND.beak), count(KIND.eye)], [1, 1]);
  assert.ok(count(KIND.tail) > 5);
});

test("the buffers are full of finite numbers, the same every time", () => {
  const a = featherBuffer();
  assert.equal(a.length, feathers().length * FEATHER_FLOATS);
  assert.deepEqual(a, featherBuffer());
  const e = emberBuffer(500);
  assert.equal(e.length, 500 * EMBER_FLOATS);
  assert.deepEqual(e, emberBuffer(500));
  assert.ok([...a, ...e].every(Number.isFinite));
});

test("every ember lies on the bird", () => {
  const e = emberBuffer(2000);
  for (let i = 0; i < e.length; i += EMBER_FLOATS) {
    assert.ok(Math.abs(e[i]) < 3.4 && Math.abs(e[i + 1]) < 3.6, `${e[i]}, ${e[i + 1]}`);
  }
});
