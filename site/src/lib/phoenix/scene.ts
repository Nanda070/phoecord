// The phoenix behind a page. On the home page it burns down to embers as the visitor scrolls and
// rises again at the end; on /download it waits beside the title. The page works without it: where
// WebGL2 is missing a still picture stands there, and with reduced motion it does not move.
import { Pace, SLOW } from "./pace";
import { Renderer, type Pose } from "./renderer";

const clamp = (v: number) => Math.min(1, Math.max(0, v));
const smooth = (a: number, b: number, v: number) => {
  const k = clamp((v - a) / (b - a));
  return k * k * (3 - 2 * k);
};
const mix = (a: number, b: number, k: number) => a + (b - a) * k;

/** How long the bird takes to rise after the page opens, in seconds. */
const RISE = 2.4;
/** The visitor stopped the fire: kept for the next page. */
const STILL = "phoenix-still";
/** The most pixels one picture may have: a 4K screen gets a scaled one. */
const MOST_PIXELS = 2_300_000;

type Place = Pick<Pose, "x" | "y" | "size">;

/** Where the bird stands beside the page's first words. */
function perch(stage: string, w: number, h: number): Place {
  const phone = w < 640;
  if (stage === "download") return phone ? { x: 0.6, y: 0.8, size: 0.06 } : { x: 0.5, y: 0.47, size: 0.18 };
  if (phone) return { x: 0, y: 0.55, size: Math.min(0.12, (w / h) * 0.28) };
  // Under 1024 px the words take the whole width: the bird stands above them.
  if (w < 1024) return { x: 0.2, y: 0.4, size: Math.min(0.18, (w / h) * 0.26) };
  return { x: 0.44, y: -0.02, size: Math.min(0.315, (w / h) * 0.19) };
}

/** The still picture stands in the canvas's place; the button lights the fire. */
function rest(canvas: HTMLCanvasElement, button: HTMLButtonElement | null): void {
  canvas.classList.add("off");
  if (!button) return;
  button.hidden = false;
  button.setAttribute("aria-pressed", "true");
  button.onclick = () => {
    sessionStorage.removeItem(SLOW);
    localStorage.setItem(STILL, "0");
    canvas.classList.remove("on", "off");
    startScene(canvas);
  };
}

export function startScene(canvas: HTMLCanvasElement): void {
  const stage = canvas.dataset.stage ?? "home";
  const button = document.querySelector<HTMLButtonElement>(".fire-switch");
  const off = () => canvas.classList.add("off");
  // Nothing is drawn for a visitor who wants no motion: the picture, and no button to start it.
  if (matchMedia("(prefers-reduced-motion: reduce)").matches) {
    off();
    return;
  }
  if (sessionStorage.getItem(SLOW) || localStorage.getItem(STILL) === "1") {
    rest(canvas, button);
    return;
  }
  let r: Renderer;
  try {
    r = new Renderer(canvas, { embers: innerWidth < 640 ? 9_000 : 24_000 });
  } catch {
    off();
    return;
  }
  const end = document.querySelector<HTMLElement>("[data-reborn]");
  const pace = new Pace();
  let place: Place = { x: 0, y: 0, size: 0.3 };

  const fit = () => {
    const box = canvas.getBoundingClientRect();
    const scale = Math.min(devicePixelRatio, 1.5, Math.sqrt(MOST_PIXELS / (box.width * box.height))) * pace.quality;
    r.resize(Math.max(1, Math.round(box.width * scale)), Math.max(1, Math.round(box.height * scale)));
    place = perch(stage, box.width, box.height);
  };
  fit();

  // Ends every listener of this scene when the fire stops.
  const life = new AbortController();
  const { signal } = life;

  const eye = { x: 0, y: 0, yaw: 0, pitch: 0 };
  addEventListener("pointermove", (e) => {
    if (e.pointerType !== "mouse") return;
    eye.x = (e.clientX / innerWidth) * 2 - 1;
    eye.y = 1 - (e.clientY / innerHeight) * 2;
  }, { passive: true, signal });

  let shown = 0;
  let last = 0;
  let clock = 0;
  let frames = 0;
  let held = false;
  let frame = 0;

  const tick = (now: number) => {
    frame = requestAnimationFrame(tick);
    const step = Math.min(0.05, (now - last) / 1000);
    const real = now - last;
    last = now;
    if (held) return;
    const h = innerHeight;
    const past = scrollY / h;
    const top = end && end.offsetParent ? end.getBoundingClientRect().top : h;
    const rise = smooth(h * 0.8, h * 0.18, top);
    const stay = stage === "home" ? 1 - smooth(0.12, 0.92, past) : 1 - smooth(0.05, 0.7, past);
    shown = Math.min(1, shown + step / RISE);
    const form = Math.max(stay * smooth(0, 1, shown), rise);
    // Between its two places the page has only embers: half the pictures are enough.
    frames++;
    if (form < 0.002 && frames % 2) return;
    clock += form < 0.002 ? step * 2 : step;

    const k = 1 - Math.exp(-step * 3.2);
    eye.yaw += ((eye.x - place.x) * 0.42 - eye.yaw) * k;
    eye.pitch += (-eye.y * 0.16 - eye.pitch) * k;
    r.draw(clock, {
      form,
      x: mix(place.x, 0, rise),
      y: mix(place.y + past * 1.1, 0.33 + Math.max(0, -top / h) * 2, rise),
      size: mix(place.size, Math.min(0.235, (innerWidth / h) * 0.17), rise),
      yaw: eye.yaw + Math.sin(clock * 0.5) * 0.14,
      pitch: eye.pitch,
      beat: 1,
      swirl: 1,
      dim: mix(0.72, 1, form),
    });

    // A slow graphics card gets fewer pixels rather than fewer pictures.
    if (form < 0.002 || frames < 3) return;
    const change = pace.next(real);
    if (change === "fewer") fit();
    if (change === "stop") {
      sessionStorage.setItem(SLOW, "1");
      stop();
    }
  };
  // A new canvas for the still picture: the old one keeps its last frame.
  const stop = () => {
    cancelAnimationFrame(frame);
    life.abort();
    const poster = canvas.cloneNode() as HTMLCanvasElement;
    canvas.replaceWith(poster);
    r.end();
    rest(poster, button);
  };
  const run = () => {
    cancelAnimationFrame(frame);
    if (document.hidden) return;
    last = performance.now();
    frame = requestAnimationFrame(tick);
  };
  addEventListener("resize", fit, { signal });
  document.addEventListener("visibilitychange", run, { signal });
  // The burning button draws a phoenix of its own: one at a time.
  document.addEventListener("phoenix:burn", (e) => { held = (e as CustomEvent<boolean>).detail; }, { signal });
  canvas.addEventListener("webglcontextlost", () => { cancelAnimationFrame(frame); off(); }, { signal });
  if (scrollY > innerHeight * 0.3) shown = 1;
  run();
  canvas.classList.add("on");
  if (button) {
    button.hidden = false;
    button.setAttribute("aria-pressed", "false");
    button.onclick = () => {
      localStorage.setItem(STILL, "1");
      stop();
    };
  }
}
