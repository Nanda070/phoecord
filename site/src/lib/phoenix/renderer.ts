// Draws the phoenix on a canvas: feathers, embers, smoke and the glow. No library: WebGL2 only.
// scene.ts puts it behind a page, burn.ts over one.
import { EMBER_FLOATS, FEATHER_FLOATS, emberBuffer, featherBuffer } from "./bird";
import {
  BLUR_FRAG, COMPOSITE_FRAG, EMBER_FRAG, EMBER_VERT, FEATHER_FRAG, FEATHER_VERT, SCREEN_VERT, SMOKE_FRAG, TRAIL_FRAG,
} from "./shaders";

export interface Pose {
  /** 0: only embers, 1: the whole bird. */
  form: number;
  /** The bird's centre on the canvas, -1..1, and its size (1: the wings' span is 5 half-heights). */
  x: number;
  y: number;
  size: number;
  yaw: number;
  pitch: number;
  /** How hard the wings beat. */
  beat: number;
  /** How far the embers circle while the bird rises. */
  swirl: number;
  /** The light of the whole picture, 0..1. */
  dim: number;
}

type Rgb = [number, number, number];
interface Target { fbo: WebGLFramebuffer; tex: WebGLTexture; w: number; h: number }
export interface Program { use(): void; at(name: string): WebGLUniformLocation | null }

const SEGMENTS = 18;

/** A colour token of the page (`#rrggbb`), 0..1. */
export function token(name: string): Rgb {
  const hex = getComputedStyle(document.documentElement).getPropertyValue(name).trim();
  return [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255) as Rgb;
}

export class Renderer {
  readonly gl: WebGL2RenderingContext;
  private readonly over: boolean;
  private readonly feather: Program;
  private readonly ember: Program;
  private readonly blur: Program;
  private readonly smoke: Program;
  private readonly trail: Program;
  private readonly mix: Program;
  private readonly featherVao: WebGLVertexArrayObject;
  private readonly emberVao: WebGLVertexArrayObject;
  private readonly blank: WebGLVertexArrayObject;
  private readonly feathers: number;
  private readonly embers: number;
  private readonly half: boolean;
  private targets: Record<"scene" | "a1" | "a2" | "b1" | "b2" | "smoke" | "now" | "old", Target> | null = null;
  private last = -1;
  private readonly flame: Rgb[];
  private readonly back: Rgb;

  /** Throws where WebGL2 is missing: the page then keeps its still picture. */
  constructor(readonly canvas: HTMLCanvasElement, opts: { embers: number; over?: boolean }) {
    const gl = canvas.getContext("webgl2", { alpha: !!opts.over, antialias: false, depth: false, premultipliedAlpha: true, powerPreference: "high-performance" });
    if (!gl) throw new Error("no WebGL2");
    this.gl = gl;
    this.over = !!opts.over;
    this.half = !!gl.getExtension("EXT_color_buffer_float") || !!gl.getExtension("EXT_color_buffer_half_float");
    this.flame = [token("--flame-1"), token("--flame-2"), token("--flame-3")];
    this.back = token("--bg");
    this.feather = this.program(FEATHER_VERT, FEATHER_FRAG);
    this.ember = this.program(EMBER_VERT, EMBER_FRAG);
    this.blur = this.program(SCREEN_VERT, BLUR_FRAG);
    this.smoke = this.program(SCREEN_VERT, SMOKE_FRAG);
    this.trail = this.program(SCREEN_VERT, TRAIL_FRAG);
    this.mix = this.program(SCREEN_VERT, COMPOSITE_FRAG);
    this.blank = gl.createVertexArray()!;

    const strip = new Float32Array((SEGMENTS + 1) * 4);
    for (let i = 0; i <= SEGMENTS; i++) strip.set([i / SEGMENTS, -1, i / SEGMENTS, 1], i * 4);
    const data = featherBuffer();
    this.feathers = data.length / FEATHER_FLOATS;
    this.featherVao = this.vao(() => {
      this.buffer(strip);
      this.attribute(0, 2, 2, 0, 0);
      this.buffer(data);
      for (let i = 0; i < 5; i++) this.attribute(i + 1, 3, FEATHER_FLOATS, i * 3, 1);
    });
    this.embers = opts.embers;
    this.emberVao = this.vao(() => {
      this.buffer(emberBuffer(opts.embers));
      this.attribute(0, 3, EMBER_FLOATS, 0, 0);
      this.attribute(1, 4, EMBER_FLOATS, 3, 0);
      this.attribute(2, 1, EMBER_FLOATS, 7, 0);
    });
  }

  program(vert: string, frag: string): Program {
    const gl = this.gl;
    const p = gl.createProgram()!;
    for (const [type, source] of [[gl.VERTEX_SHADER, vert], [gl.FRAGMENT_SHADER, frag]] as const) {
      const sh = gl.createShader(type)!;
      gl.shaderSource(sh, source);
      gl.compileShader(sh);
      gl.attachShader(p, sh);
      gl.deleteShader(sh);
    }
    gl.linkProgram(p);
    if (!gl.getProgramParameter(p, gl.LINK_STATUS)) {
      const log = gl.getAttachedShaders(p)!.map((s) => gl.getShaderInfoLog(s)).join("\n");
      throw new Error(`phoenix: ${gl.getProgramInfoLog(p)}\n${log}`);
    }
    const places = new Map<string, WebGLUniformLocation | null>();
    return {
      use: () => gl.useProgram(p),
      at: (name) => {
        if (!places.has(name)) places.set(name, gl.getUniformLocation(p, name));
        return places.get(name)!;
      },
    };
  }

  private vao(fill: () => void): WebGLVertexArrayObject {
    const v = this.gl.createVertexArray()!;
    this.gl.bindVertexArray(v);
    fill();
    this.gl.bindVertexArray(null);
    return v;
  }

  private buffer(data: Float32Array<ArrayBuffer>): void {
    const gl = this.gl;
    gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
    gl.bufferData(gl.ARRAY_BUFFER, data, gl.STATIC_DRAW);
  }

  private attribute(at: number, size: number, stride: number, offset: number, every: number): void {
    const gl = this.gl;
    gl.enableVertexAttribArray(at);
    gl.vertexAttribPointer(at, size, gl.FLOAT, false, stride * 4, offset * 4);
    gl.vertexAttribDivisor(at, every);
  }

  private target(w: number, h: number): Target {
    const gl = this.gl;
    const tex = gl.createTexture()!;
    gl.bindTexture(gl.TEXTURE_2D, tex);
    if (this.half) gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA16F, w, h, 0, gl.RGBA, gl.HALF_FLOAT, null);
    else gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA8, w, h, 0, gl.RGBA, gl.UNSIGNED_BYTE, null);
    for (const [k, v] of [[gl.TEXTURE_MIN_FILTER, gl.LINEAR], [gl.TEXTURE_MAG_FILTER, gl.LINEAR], [gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE], [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE]]) gl.texParameteri(gl.TEXTURE_2D, k, v);
    const fbo = gl.createFramebuffer()!;
    gl.bindFramebuffer(gl.FRAMEBUFFER, fbo);
    gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, tex, 0);
    return { fbo, tex, w, h };
  }

  /** The canvas' own size in pixels. */
  resize(w: number, h: number): void {
    if (this.targets && this.canvas.width === w && this.canvas.height === h) return;
    const gl = this.gl;
    this.canvas.width = w;
    this.canvas.height = h;
    for (const t of Object.values(this.targets ?? {})) {
      gl.deleteFramebuffer(t.fbo);
      gl.deleteTexture(t.tex);
    }
    const part = (n: number) => this.target(Math.max(1, Math.ceil(w / n)), Math.max(1, Math.ceil(h / n)));
    this.targets = { scene: part(1), a1: part(4), a2: part(4), b1: part(12), b2: part(12), smoke: part(8), now: part(3), old: part(3) };
    this.last = -1;
  }

  /** The flame's three stops, for a program with the ramp in it. */
  colours(p: Program): void {
    this.flame.forEach((c, i) => this.gl.uniform3fv(p.at(`uFlame${i + 1}`), c));
  }

  private pose(p: Program, time: number, pose: Pose): void {
    const gl = this.gl;
    p.use();
    this.colours(p);
    gl.uniform1f(p.at("uTime"), time);
    gl.uniform1f(p.at("uForm"), pose.form);
    gl.uniform1f(p.at("uAspect"), this.canvas.width / this.canvas.height);
    gl.uniform1f(p.at("uBeat"), pose.beat);
    gl.uniform2f(p.at("uTurn"), pose.yaw, pose.pitch);
    gl.uniform3f(p.at("uPlace"), pose.x, pose.y, pose.size);
  }

  private onto(t: Target | null): void {
    const gl = this.gl;
    gl.bindFramebuffer(gl.FRAMEBUFFER, t?.fbo ?? null);
    gl.viewport(0, 0, t?.w ?? this.canvas.width, t?.h ?? this.canvas.height);
  }

  private screen(p: Program, textures: Record<string, Target>): void {
    const gl = this.gl;
    Object.entries(textures).forEach(([name, t], i) => {
      gl.activeTexture(gl.TEXTURE0 + i);
      gl.bindTexture(gl.TEXTURE_2D, t.tex);
      gl.uniform1i(p.at(name), i);
    });
    gl.bindVertexArray(this.blank);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  }

  private blurInto(from: Target, a: Target, b: Target): void {
    const gl = this.gl;
    this.blur.use();
    this.onto(a);
    gl.uniform2f(this.blur.at("uStep"), 1 / a.w, 0);
    this.screen(this.blur, { uTex: from });
    this.onto(b);
    gl.uniform2f(this.blur.at("uStep"), 0, 1 / b.h);
    this.screen(this.blur, { uTex: a });
  }

  /** One picture. `under` draws into the scene before the bird (the burning button). */
  draw(time: number, pose: Pose, under?: () => void): void {
    const gl = this.gl;
    const t = this.targets;
    if (!t) return;
    this.onto(t.scene);
    gl.clearColor(0, 0, 0, 0);
    gl.clear(gl.COLOR_BUFFER_BIT);
    gl.enable(gl.BLEND);
    gl.blendFunc(gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
    if (under) {
      gl.bindVertexArray(this.blank);
      under();
    }
    if (pose.form > 0.002) {
      this.pose(this.feather, time, pose);
      gl.bindVertexArray(this.featherVao);
      gl.drawArraysInstanced(gl.TRIANGLE_STRIP, 0, (SEGMENTS + 1) * 2, this.feathers);
    }
    if (pose.form > 0.002 || !this.over) {
      this.pose(this.ember, time, pose);
      gl.uniform1f(this.ember.at("uPixels"), Math.max(1.2, (this.canvas.height / 430) * (pose.form < 0.002 ? 1 : Math.min(1.15, 0.35 + pose.size * 2.2))));
      gl.uniform1f(this.ember.at("uSwirl"), pose.swirl);
      gl.bindVertexArray(this.emberVao);
      gl.drawArrays(gl.POINTS, 0, this.embers);
    }
    gl.disable(gl.BLEND);

    const step = this.last < 0 ? 0 : Math.min(0.05, Math.max(0, time - this.last));
    this.last = time;
    this.onto(t.now);
    this.trail.use();
    gl.uniform1f(this.trail.at("uTime"), time);
    gl.uniform1f(this.trail.at("uStep"), step);
    gl.uniform1f(this.trail.at("uAspect"), t.now.w / t.now.h);
    this.screen(this.trail, { uPrev: t.old, uTex: t.scene });
    [t.now, t.old] = [t.old, t.now];

    this.blurInto(t.scene, t.a1, t.a2);
    this.blurInto(t.a2, t.b1, t.b2);
    this.blurInto(t.b2, t.b1, t.b2);
    if (!this.over) {
      this.onto(t.smoke);
      this.pose(this.smoke, time, pose);
      this.screen(this.smoke, {});
    }
    this.onto(null);
    this.mix.use();
    gl.uniform3fv(this.mix.at("uBack"), this.back);
    gl.uniform1f(this.mix.at("uTime"), time);
    gl.uniform1f(this.mix.at("uOver"), this.over ? 1 : 0);
    gl.uniform1f(this.mix.at("uDim"), pose.dim);
    this.screen(this.mix, { uScene: t.scene, uGlow: t.a2, uWide: t.b2, uSmoke: t.smoke, uTrail: t.old });
  }

  /** Gives the graphics memory back at once. */
  end(): void {
    this.gl.getExtension("WEBGL_lose_context")?.loseContext();
  }
}
