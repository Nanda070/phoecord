// The phoenix's shape is made of numbers only: whole, the same on every visit, and inside its frame.
import { test } from "node:test";
import assert from "node:assert/strict";
import { Pace } from "./phoenix/pace.ts";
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

/** What a card that needs `ms` for every picture is told within ten seconds. */
const told = (ms: number) => {
  const pace = new Pace();
  const said: string[] = [];
  for (let t = 0; t < 10_000 && !said.includes("stop"); t += ms) {
    const change = pace.next(ms);
    if (change) said.push(change);
  }
  return said;
};

test("a slow graphics card gets fewer pixels, then a still picture", () => {
  assert.deepEqual(told(16.7), []);
  // Thirty a second is what a phone that saves power allows: it keeps the fire.
  assert.deepEqual(told(33.4), ["fewer", "fewer", "fewer"]);
  for (const ms of [60, 150, 400]) assert.deepEqual(told(ms), ["fewer", "fewer", "fewer", "stop"], `${ms} ms`);
});

test("a window the browser holds back keeps its fire", () => {
  assert.deepEqual(told(1000), []);
});

test("one long pause changes nothing", () => {
  const pace = new Pace();
  assert.equal(pace.next(3000), undefined);
  for (let i = 0; i < 100; i++) assert.equal(pace.next(16.7), undefined);
  assert.equal(pace.quality, 1);
});
