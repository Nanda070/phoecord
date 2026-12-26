// The download button burns to ash, a phoenix rises out of it and the button is born again.
// A file starts downloading at the click, never later; a link to another page of the site leads
// there when the bird has risen, and that page's own button rises from the ashes (`REBORN`).
import { osOf } from "../os";
import { SLOW } from "./pace";
import { Renderer, type Pose, type Program } from "./renderer";
import { BURN_FRAG, BURN_VERT } from "./shaders";

const REBORN = "phoenix-reborn";
/** Seconds from the click to the next page. */
const LEAVE = 0.85;
const LENGTH = 3.1;

const clamp = (v: number) => Math.min(1, Math.max(0, v));
const smooth = (a: number, b: number, v: number) => {
  const k = clamp((v - a) / (b - a));
  return k * k * (3 - 2 * k);
};
const mix = (a: number, b: number, k: number) => a + (b - a) * k;

interface State { burn: number; fire: number; back: number; pose: Pose | null }
type Script = (t: number, at: { x: number; y: number }) => State;

const POSE: Pose = { form: 0, x: 0, y: 0, size: 0.1, yaw: 0, pitch: 0, beat: 1.25, swirl: 0.5, dim: 1 };

/** Burns, and the phoenix flies off the top of the screen while the button comes back. */
const file: Script = (t, at) => {
  const grow = smooth(0.55, 1.7, t);
  const away = smooth(1.5, 2.9, t) ** 1.5;
  const size = mix(0.025, 0.15, grow);
  return {
    burn: t < 1.6 ? smooth(0, 1, t) : 1 - smooth(1.75, 2.75, t),
    fire: smooth(0, 0.15, t) * (1 - smooth(2.5, 2.9, t)),
    back: t < 1.6 ? 0 : 1,
    pose: {
      ...POSE, size, form: smooth(0.5, 1.45, t),
      x: at.x, y: at.y + size * 2.4 + grow * 0.12 + away * 2.6,
      yaw: Math.sin(t * 2.2) * 0.35, dim: 1 - smooth(2.7, 3, t),
    },
  };
};

/** Burns, and the phoenix flies at the visitor until the next page opens. */
const leave: Script = (t, at) => {
  const grow = smooth(0.2, 0.92, t) ** 1.6;
  return {
    burn: smooth(0, 0.58, t), fire: smooth(0, 0.08, t), back: 0,
    pose: {
      ...POSE, form: smooth(0.17, 0.65, t), size: mix(0.03, 0.62, grow),
      x: mix(at.x, 0, grow), y: mix(at.y + 0.08, -0.15, grow), yaw: Math.sin(t * 2) * 0.25,
    },
  };
};

/** Only the birth: for the page the visitor came to through the fire. */
const born: Script = (t) => ({ burn: 1 - smooth(0.15, 1.5, t), fire: 1 - smooth(1.3, 1.7, t), back: 1, pose: null });

/** The button as a picture: its own colours and words, as the browser has laid them out. */
function picture(button: HTMLElement, box: DOMRect, scale: number): HTMLCanvasElement {
  const c = document.createElement("canvas");
  c.width = Math.round(box.width * scale);
  c.height = Math.round(box.height * scale);
  const g = c.getContext("2d")!;
  const css = getComputedStyle(button);
  const root = getComputedStyle(document.documentElement);
  // `body` is zoomed, so CSS sizes and the box on the screen differ.
  const px = (box.width / button.offsetWidth) * scale;
  const fill = g.createLinearGradient(0, 0, c.width, c.height * 0.18);
  [["--flame-1", 0], ["--flame-2", 0.6], ["--flame-3", 1]].forEach(([name, at]) => fill.addColorStop(at as number, root.getPropertyValue(name as string).trim()));
  g.fillStyle = fill;
  g.beginPath();
  g.roundRect(0, 0, c.width, c.height, parseFloat(css.borderTopLeftRadius) * px);
  g.fill();
  g.fillStyle = css.color;
  g.font = `${css.fontWeight} ${parseFloat(css.fontSize) * px}px ${css.fontFamily}`;
  g.textAlign = "center";
  g.textBaseline = "middle";
  g.fillText(button.textContent!.trim(), c.width / 2, c.height / 2 + px);
  return c;
}

class Fire {
  private readonly canvas = document.createElement("canvas");
  private readonly r: Renderer;
  private readonly program: Program;
  private readonly texture: WebGLTexture;
  busy = false;

  constructor() {
    this.canvas.className = "burn";
    this.canvas.setAttribute("aria-hidden", "true");
    this.r = new Renderer(this.canvas, { embers: 9_000, over: true });
    this.program = this.r.program(BURN_VERT, BURN_FRAG);
    this.texture = this.r.gl.createTexture()!;
    // Next to <body>, which is zoomed: here a CSS pixel is a pixel of the window.
    document.documentElement.append(this.canvas);
    this.fit();
    // The first picture makes the graphics card build the shaders: now, not at the click.
    this.r.draw(0, { ...POSE, form: 0.01, dim: 0 });
  }

  private fit(): void {
    const scale = Math.min(devicePixelRatio, 1.25);
    this.r.resize(Math.round(innerWidth * scale), Math.round(innerHeight * scale));
  }

  burn(button: HTMLElement, script: Script, length: number, hit?: { x: number; y: number }): void {
    if (this.busy) return;
    this.busy = true;
    this.fit();
    const gl = this.r.gl;
    const first = button.getBoundingClientRect();
    gl.bindTexture(gl.TEXTURE_2D, this.texture);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, picture(button, first, Math.max(2, devicePixelRatio)));
    for (const [k, v] of [[gl.TEXTURE_MIN_FILTER, gl.LINEAR], [gl.TEXTURE_MAG_FILTER, gl.LINEAR], [gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE], [gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE]]) gl.texParameteri(gl.TEXTURE_2D, k, v);
    const press = hit
      ? { x: (hit.x - first.left) / first.height, y: 1 - (hit.y - first.top) / first.height }
      : { x: first.width / first.height / 2, y: 0.5 };

    // Two birds at once are too much for a small graphics card: the page's own one waits.
    document.dispatchEvent(new CustomEvent("phoenix:burn", { detail: script !== born }));
    button.classList.add("burning");
    this.canvas.classList.add("on");
    const start = performance.now();
    const seed = Math.random() * 40;
    const done = () => {
      this.busy = false;
      this.canvas.classList.remove("on");
      button.classList.remove("burning");
      document.dispatchEvent(new CustomEvent("phoenix:burn", { detail: false }));
    };
    const tick = (now: number) => {
      const t = Math.max(0, (now - start) / 1000);
      if (t >= length || !this.busy) return done();
      requestAnimationFrame(tick);
      // Read again every time: the visitor may scroll.
      const b = button.getBoundingClientRect();
      const at = { x: ((b.left + b.width / 2) / innerWidth) * 2 - 1, y: 1 - ((b.top + b.height / 2) / innerHeight) * 2 };
      const s = script(t, at);
      const long = b.width / b.height;
      const [left, right, bottom, top] = [1.2, 1.2, 0.5, 4.5];
      this.r.draw(seed + t, s.pose ?? { ...POSE, form: 0 }, () => {
        const p = this.program;
        p.use();
        this.r.colours(p);
        gl.activeTexture(gl.TEXTURE0);
        gl.bindTexture(gl.TEXTURE_2D, this.texture);
        gl.uniform1i(p.at("uButton"), 0);
        const sx = (2 * b.height) / innerWidth;
        const sy = (2 * b.height) / innerHeight;
        gl.uniform4f(p.at("uAt"), -left, -bottom, long + left + right, 1 + bottom + top);
        gl.uniform4f(p.at("uRect"), (b.left / innerWidth) * 2 - 1 - left * sx, 1 - (b.bottom / innerHeight) * 2 - bottom * sy, (long + left + right) * sx, (1 + bottom + top) * sy);
        gl.uniform1f(p.at("uLong"), long);
        gl.uniform1f(p.at("uBurn"), s.burn);
        gl.uniform1f(p.at("uBack"), s.back);
        gl.uniform1f(p.at("uFire"), s.fire);
        gl.uniform1f(p.at("uTime"), seed + t);
        gl.uniform2f(p.at("uHit"), press.x, press.y);
        gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
      });
    };
    requestAnimationFrame(tick);
  }

  /** The page is shown again from the browser's memory: everything as it was. */
  stop(): void {
    this.busy = false;
  }
}

/** Every `[data-burn]` link on the page burns when it is pressed. */
export function lightButtons(): void {
  const links = document.querySelectorAll<HTMLAnchorElement>("a[data-burn]");
  if (!links.length || matchMedia("(prefers-reduced-motion: reduce)").matches) return;
  let fire: Fire | null | undefined;
  const ready = (): Fire | null => {
    // Too slow for the bird is too slow for the button: a plain link.
    if (sessionStorage.getItem(SLOW)) return null;
    if (fire === undefined) {
      try { fire = new Fire(); } catch { fire = null; }
    }
    return fire;
  };
  for (const a of links) {
    a.addEventListener("pointerenter", ready, { once: true });
    a.addEventListener("focus", ready, { once: true });
    a.addEventListener("click", (e) => {
      // A new tab or window: nothing on this page changes.
      if (e.button || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
      const f = ready();
      if (!f || f.busy) return;
      const hit = e.detail ? { x: e.clientX, y: e.clientY } : undefined;
      if (/\/releases\/download\//.test(a.href)) {
        f.burn(a, file, LENGTH, hit);
        return;
      }
      e.preventDefault();
      if (new URL(a.href).origin === location.origin) sessionStorage.setItem(REBORN, "1");
      f.burn(a, leave, LEAVE + 2, hit);
      setTimeout(() => { location.href = a.href; }, LEAVE * 1000);
    });
  }
  addEventListener("pageshow", (e) => { if (e.persisted) fire?.stop(); });

  if (sessionStorage.getItem(REBORN)) {
    sessionStorage.removeItem(REBORN);
    // The button for the visitor's system, or the first one.
    const a = document.querySelector<HTMLAnchorElement>(`.os[data-os="${osOf(navigator.userAgent, navigator.maxTouchPoints)}"] a[data-burn]`) ?? links[0];
    const box = a.getBoundingClientRect();
    if (box.top < innerHeight && box.bottom > 0) document.fonts.ready.then(() => ready()?.burn(a, born, 1.8));
  }
}
