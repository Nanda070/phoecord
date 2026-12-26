// The phoenix's shaders (WebGL2). Light is added up in a half-float buffer, blurred for the glow and
// brought back to the screen's range in `COMPOSITE`. Colours come from the page's flame tokens.
const NOISE = `
float hash(vec2 p) { p = fract(p * vec2(123.34, 456.21)); p += dot(p, p + 45.32); return fract(p.x * p.y); }
float noise(vec2 p) {
  vec2 i = floor(p), f = fract(p);
  f = f * f * (3. - 2. * f);
  return mix(mix(hash(i), hash(i + vec2(1, 0)), f.x), mix(hash(i + vec2(0, 1)), hash(i + vec2(1, 1)), f.x), f.y);
}
float fbm(vec2 p) {
  float v = 0., a = .5;
  for (int i = 0; i < 4; i++) { v += a * noise(p); p = mat2(1.6, 1.2, -1.2, 1.6) * p; a *= .5; }
  return v;
}`;

/** Temperature 0..1.5 to light: ember, the logo's three stops, white heat. */
const RAMP = `
uniform vec3 uFlame1, uFlame2, uFlame3;
vec3 ramp(float h) {
  vec3 c = mix(vec3(.05, .004, .004), uFlame1 * vec3(.62, .3, .3), smoothstep(0., .3, h));
  c = mix(c, uFlame1, smoothstep(.25, .55, h));
  c = mix(c, uFlame2, smoothstep(.5, .8, h));
  c = mix(c, uFlame3, smoothstep(.75, 1.05, h));
  return mix(c, vec3(1., .95, .8), smoothstep(1.05, 1.5, h));
}`;

/** Where a point of the bird is now: the wings beat, the bird turns, the camera looks. */
const POSE = `
uniform float uTime, uForm, uAspect, uBeat;
uniform vec2 uTurn;     // yaw, pitch
uniform vec3 uPlace;    // centre on the screen (-1..1), size
mat2 rot(float a) { float c = cos(a), s = sin(a); return mat2(c, s, -s, c); }
vec3 beat(vec3 p, float side) {
  if (side == 0.) {
    float low = max(0., -.4 - p.y);
    p.x += sin(uTime * 1.5 - low * 2.1 + p.x * 2.) * .11 * low;
    p.z += cos(uTime * 1.1 - low * 1.7 + p.x * 3.) * .16 * low;
    return p;
  }
  vec3 s = vec3(side * .14, .36, .1);
  vec3 q = p - s;
  float reach = length(q.xy);
  // The tips follow the shoulder: a wave runs out along the wing.
  float w = uTime * 1.9 - reach * .85;
  q.xy = rot(side * (sin(w) * .2 - .1) * uBeat) * q.xy;
  q.xz = rot(-side * (.2 + sin(w - .9) * .34) * uBeat) * q.xz;
  return s + q;
}
vec3 turn(vec3 p) {
  p.y += sin(uTime * 1.9 - .6) * .05 * uBeat;
  p.xz = rot(uTurn.x) * p.xz;
  p.yz = rot(uTurn.y) * p.yz;
  return p;
}
vec4 look(vec3 p) {
  float d = 7.5 - p.z;
  vec2 s = p.xy * uPlace.z * 7.5 / d;
  return vec4(s.x / uAspect + uPlace.x, s.y + uPlace.y, 0., 1.);
}`;

export const FEATHER_VERT = `#version 300 es
precision highp float;
layout(location=0) in vec2 aAt;      // along the feather 0..1, across -1..1
layout(location=1) in vec3 aRoot;
layout(location=2) in vec3 aDir;
layout(location=3) in vec3 aBend;
layout(location=4) in vec3 aShape;   // width, side, kind
layout(location=5) in vec3 aLook;    // heat, seed, length
${POSE}
out vec2 vAt; out vec3 vLook; flat out float vKind; out float vWidth;
void main() {
  float t = aAt.x, kind = aShape.z;
  vec3 p = aRoot + aDir * t + aBend * t * t;
  vec3 along = aDir + 2. * aBend * t;
  float w = aShape.x * pow(clamp(t * 7., 0., 1.), .6) * (1. - .55 * t * t);
  if (kind == 1.) w = aShape.x * (.3 * smoothstep(0., .1, t) + .95 * smoothstep(.62, .84, t)) * (1. - pow(t, 14.));
  if (kind == 2.) w = aShape.x * (1. - t);
  if (kind == 3.) w = aShape.x;
  vec3 across = normalize(vec3(-along.y, along.x, 0.) + 1e-5);
  p += across * aAt.y * w;
  // Feathers are cupped, so a turning wing catches the light along its edge.
  p.z -= aAt.y * aAt.y * w * .5;
  gl_Position = look(turn(beat(p, aShape.y)));
  vAt = aAt; vLook = aLook; vKind = kind; vWidth = w;
}`;

export const FEATHER_FRAG = `#version 300 es
precision highp float;
in vec2 vAt; in vec3 vLook; flat in float vKind; in float vWidth;
uniform float uTime, uForm;
out vec4 o;
${NOISE}${RAMP}
void main() {
  float t = vAt.x, s = abs(vAt.y), heat = vLook.x, seed = vLook.y * 40., len = vLook.z;
  if (vKind == 3.) {
    float d = length(vec2(t * 2. - 1., vAt.y));
    o = vec4(ramp(1.5) * 1.6 * smoothstep(.62, .3, d), smoothstep(1., .8, d)) * smoothstep(.8, 1., uForm);
    return;
  }
  // Fire runs along every feather towards its tip.
  float run = fbm(vec2(vAt.y * 1.6 + seed, t * len * 3.2 - uTime * 1.15 + seed));
  float lick = fbm(vec2(vAt.y * 3. - seed, t * len * 7. - uTime * 2.1));
  float quill = exp(-s * s * 90.);
  float barb = .5 + .5 * sin((t * len * 46. - s * 4.2) * 3.1416);
  float rim = smoothstep(.55, .97, s);
  float h = heat * (1. - .5 * t) * (.2 + .56 * run) + quill * .34 * (1. - t) + rim * (.2 + .5 * lick) * (.5 + .5 * heat) + barb * .06;
  if (vKind == 2.) h = .84 + .26 * (1. - s) - t * .2;
  if (vKind == 1.) {
    // The tail feathers end in an eye, as a peacock's do.
    vec2 e = vec2((t - .84) * len / .115, vAt.y * .95);
    float ring = length(e);
    h += smoothstep(.45, .1, ring) * .9 + smoothstep(.2, .0, abs(ring - .78)) * .5;
  }
  // The tip and the edges burn away.
  float left = 1.12 - pow(t, 2.6) * (vKind == 1. ? .55 : 1.) - rim * .28 * t;
  float a = smoothstep(.0, .22, left - lick * .62) * smoothstep(1., .82, s);
  if (vKind == 2.) a = smoothstep(1., .7, s);
  // uForm: the bird burns down to embers and back, feather by feather.
  float ash = noise(vec2(vAt.y * 2. + seed, t * len * 9.)) * .55 + vLook.y * .45;
  float live = smoothstep(0., .1, uForm * 1.15 - ash);
  float edge = live * (1. - smoothstep(.1, .3, uForm * 1.15 - ash));
  h += edge * .5;
  a *= live;
  float shade = mix(.42, 1.3, clamp(h, 0., 1.));
  o = vec4(ramp(h) * shade * (1. + edge * .9), .94) * a;
}`;

export const EMBER_VERT = `#version 300 es
precision highp float;
layout(location=0) in vec3 aPlace;
layout(location=1) in vec4 aSeed;
layout(location=2) in float aSide;
${POSE}
uniform float uPixels, uSwirl;
out float vHeat; out float vLight;
void main() {
  float life = fract(uTime * (.09 + .2 * aSeed.x) + aSeed.y);
  // On the bird: an ember lies on its feather, comes loose and rises with the hot air.
  vec3 on = beat(aPlace, aSide);
  float loose = aSeed.z < .5 ? life : life * .12;
  vec3 up = vec3(
    sin(uTime * 1.3 + aSeed.w * 40. + loose * 6.) * .3 + (aPlace.x * .25),
    1.25 * loose + .1,
    cos(uTime * 1.1 + aSeed.x * 40. + loose * 5.) * .35) * loose;
  on = turn(on + up);
  // Without the bird: a slow field of embers over the whole screen.
  vec2 field = vec2(
    (aSeed.w * 2. - 1.) * 1.15 + sin(uTime * .35 + aSeed.y * 30.) * .06,
    fract(aSeed.z * 9. + uTime * (.016 + .04 * aSeed.x)) * 2.3 - 1.15);
  // Between the two they circle the place where the bird rises.
  float mine = smoothstep(0., 1., clamp(uForm * 1.7 - aSeed.x * .7, 0., 1.));
  float ring = sin(mine * 3.1416) * uSwirl;
  float a = aSeed.w * 6.2832 + mine * 7. + uTime * .6;
  vec3 p = mix(on, vec3(cos(a) * (1.1 + aSeed.z * 1.4), (aSeed.y - .5) * 3.6 + mine * 1.2 - .6, sin(a) * 1.3), ring * .62);
  gl_Position = mix(vec4(field, 0., 1.), look(p), mine);
  float far = mix(1., 7.5 / (7.5 - p.z), mine);
  float size = mix(1., 3.4, pow(aSeed.x, 5.)) * far;
  float twinkle = .55 + .45 * sin(uTime * (3. + aSeed.y * 6.) + aSeed.w * 60.);
    vLight = mix(aSeed.y < .16 ? .75 : .0, (aSeed.z < .5 ? 1. : .5) * (1. - loose), mine) * twinkle + ring * .55;
  // A dim ember is red, not a dark yellow.
  vHeat = mix(.42 + .4 * aSeed.y, 1.15 - loose * .8, mine) * mix(.62, 1., clamp(vLight, 0., 1.));
  gl_PointSize = max(1., size * uPixels * (1. + ring * .5));
}`;

export const EMBER_FRAG = `#version 300 es
precision highp float;
in float vHeat; in float vLight;
out vec4 o;
${RAMP}
void main() {
  float d = length(gl_PointCoord * 2. - 1.);
  float a = smoothstep(1., .0, d);
  o = vec4(ramp(vHeat) * a * a * vLight * 1.7, 0.);
}`;

export const SCREEN_VERT = `#version 300 es
precision highp float;
out vec2 vUv;
void main() { vec2 p = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2); vUv = p; gl_Position = vec4(p * 2. - 1., 0., 1.); }`;

/** One direction of a Gaussian blur, 9 taps in 5 reads. */
export const BLUR_FRAG = `#version 300 es
precision highp float;
in vec2 vUv; uniform sampler2D uTex; uniform vec2 uStep; out vec4 o;
void main() {
  vec4 c = texture(uTex, vUv) * .227027;
  c += (texture(uTex, vUv + uStep * 1.384615) + texture(uTex, vUv - uStep * 1.384615)) * .316216;
  c += (texture(uTex, vUv + uStep * 3.230769) + texture(uTex, vUv - uStep * 3.230769)) * .070270;
  o = c;
}`;

/** The fire that streams off the bird: the last picture carried up by the air, cooler every time. */
export const TRAIL_FRAG = `#version 300 es
precision highp float;
in vec2 vUv; uniform sampler2D uPrev, uTex; uniform float uTime, uStep, uAspect; out vec4 o;
${NOISE}
void main() {
  vec2 p = vUv * vec2(uAspect, 1.);
  float a = noise(p * 9. - vec2(0., uTime * 1.9)), b = noise(p * 22. - vec2(3., uTime * 3.3));
  vec2 wind = vec2((a - .5) * .34 + (b - .5) * .22, .15 + .3 * a) * uStep;
  vec3 old = texture(uPrev, vUv - wind * vec2(1. / uAspect, 1.)).rgb;
  old *= exp(-vec3(1.5, 2.9, 5.2) * uStep * (.7 + 1.5 * b));
  // Fire cools to red: green and blue may not outlive it, or the smoke turns olive.
  old.g = min(old.g, old.r * .5);
  old.b = min(old.b, old.r * .16);
  o = vec4(max(old - .015 * uStep, texture(uTex, vUv).rgb * .62), 1.);
}`;

/** Slow hot smoke behind the bird; drawn small, since it has no detail. */
export const SMOKE_FRAG = `#version 300 es
precision highp float;
in vec2 vUv; uniform float uTime, uAspect, uForm; uniform vec3 uPlace; out vec4 o;
${NOISE}${RAMP}
void main() {
  vec2 p = (vUv * 2. - 1. - uPlace.xy) * vec2(uAspect, 1.);
  vec2 q = p * 1.15 + vec2(0., -uTime * .07);
  float w = fbm(q + fbm(q * 1.4 + uTime * .05) * 1.7);
  float near = exp(-dot(p, p) * mix(.5, .85, uForm));
  float low = smoothstep(.7, -1.3, vUv.y * 2. - 1.);
  float m = pow(w, 2.) * (near * mix(.1, .85, uForm) + low * .26);
  o = vec4(mix(uFlame1 * vec3(.8, .32, .4), uFlame2, near * w) * m, 0.);
}`;

export const COMPOSITE_FRAG = `#version 300 es
precision highp float;
in vec2 vUv;
uniform sampler2D uScene, uGlow, uWide, uSmoke, uTrail;
uniform vec3 uBack; uniform float uTime, uOver, uDim;
out vec4 o;
${NOISE}
void main() {
  // Hot air bends what is behind it.
  float heat = texture(uWide, vUv - vec2(0., .04)).r;
  vec2 bend = (vec2(noise(vUv * vec2(26., 14.) - vec2(0., uTime * 2.4)), noise(vUv * 21. + uTime)) - .5) * .006 * smoothstep(.02, .3, heat);
  vec4 s = texture(uScene, vUv + bend);
  vec3 trail = texture(uTrail, vUv + bend * .5).rgb;
  vec3 light = s.rgb + trail * mix(.85, .4, uOver) * (1. - s.a * .7) + (texture(uGlow, vUv).rgb * .38 + texture(uWide, vUv).rgb * .6) * mix(1., .6, uOver);
  vec3 smoke = texture(uSmoke, vUv).rgb;
  float grain = (hash(vUv * 913. + fract(uTime)) - .5) / 255. * 1.6;
  if (uOver > .5) {
    // Over the page: light only, so what is under it stays readable.
    vec3 c = (1. - exp(-light * 1.35)) * uDim;
    o = vec4(c, clamp(max(max(c.r, max(c.g, c.b)), s.a * uDim), 0., 1.));
    return;
  }
  vec3 c = uBack * (1. - s.a * .75 * uDim);
  light = (light + smoke * (1. - s.a)) * uDim;
  c += (1. - c) * (1. - exp(-light * 1.35));
  o = vec4(c + grain, 1.);
}`;

/** The burning button. `uAt` counts in the button's own heights, so the flames have one size. */
export const BURN_VERT = `#version 300 es
precision highp float;
uniform vec4 uRect;  // the quad on the screen: x, y, width, height, in -1..1
uniform vec4 uAt;    // the same quad in button units: left, bottom, width, height
out vec2 vAt;
void main() {
  vec2 q = vec2(gl_VertexID & 1, gl_VertexID >> 1);
  vAt = uAt.xy + q * uAt.zw;
  gl_Position = vec4(uRect.xy + q * uRect.zw, 0., 1.);
}`;

export const BURN_FRAG = `#version 300 es
precision highp float;
in vec2 vAt;
uniform sampler2D uButton;
uniform float uLong;     // the button's width over its height
uniform float uBurn;     // 0: whole, 1: ash
uniform float uBack;     // 1 while it is being reborn
uniform float uTime, uFire;
uniform vec2 uHit;       // where it was pressed
out vec4 o;
${NOISE}${RAMP}
// How long this point of the button lasts, 0..1.
float lasts(vec2 p) {
  float d = length((p - uHit) * vec2(1., .7)) / max(uHit.x, uLong - uHit.x);
  return clamp(d * .62 + fbm(p * 3.1 + 7.) * .5 - .06, 0., 1.);
}
float inside(vec2 p) { return step(0., p.x) * step(p.x, uLong) * step(0., p.y) * step(p.y, 1.); }
float front(vec2 p) {
  if (inside(p) < .5) return 0.;
  float k = lasts(p) - uBurn * 1.12;
  return smoothstep(-.2, .0, k) * smoothstep(.16, .02, k);
}
void main() {
  vec4 c = vec4(0.);
  if (inside(vAt) > .5) {
    vec4 b = texture(uButton, vec2(vAt.x / uLong, 1. - vAt.y));
    float k = lasts(vAt) - uBurn * 1.12;
    float whole = smoothstep(.0, .03, k) * b.a;
    float hot = smoothstep(.13, .0, k) * smoothstep(-.03, .02, k) * step(.001, uBurn);
    // The way back through COMPOSITE's curve, so the button keeps its colours on the canvas.
    vec3 face = -log(1. - min(b.rgb, .97)) / 1.35 * .92;
    // Paper chars before it glows; what comes back comes out of the light.
    face *= mix(1. - .92 * smoothstep(.24, .05, k) * step(.001, uBurn), 1. + 1.6 * smoothstep(.3, .0, k), uBack);
    c = vec4(face, 1.) * whole;
    c.rgb += ramp(1.25) * hot * b.a * 2.2;
  }
  // Flames: the burning edge below this point, carried up and torn by the air.
  float fire = 0.;
  for (int i = 0; i < 18; i++) {
    float k = float(i) / 18.;
    float rise = k * k * 2.3;
    float sway = (noise(vec2(vAt.x * 2.2, vAt.y * 1.5 - uTime * 4.2)) - .5) * (rise * .85);
    fire += front(vAt - vec2(sway, rise)) * (1. - k) * (.55 + .45 * noise(vec2(vAt.x * 5., vAt.y * 2.6 - uTime * 7. + k)));
  }
  fire = fire / 18. * uFire;
  float torn = fbm(vec2(vAt.x * 3.4, vAt.y * 2.1 - uTime * 5.));
  float h = fire * 5.2 - torn * .75;
  float a = smoothstep(.0, .35, h);
  c.rgb = mix(c.rgb, ramp(.3 + h * .95) * 1.5, a * .92);
  c.a = max(c.a, a * .8);
  o = c;
}`;
