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

/** The fire was stopped because it was slow: the button tries again, on a fresh page. */
function offerFire(button: HTMLButtonElement): void {
  button.hidden = false;
  button.setAttribute("aria-pressed", "true");
  button.onclick = () => {
    sessionStorage.removeItem(SLOW);
    localStorage.setItem(STILL, "0");
    location.reload();
  };
}

export function startScene(canvas: HTMLCanvasElement): void {
  const stage = canvas.dataset.stage ?? "home";
  const calm = matchMedia("(prefers-reduced-motion: reduce)").matches;
  const button = document.querySelector<HTMLButtonElement>(".fire-switch");
  let still = calm || localStorage.getItem(STILL) === "1";
  const off = () => canvas.classList.add("off");
  if (sessionStorage.getItem(SLOW)) {
    off();
    if (button && !calm) offerFire(button);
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

  // One picture of the bird, at the top of the page: it scrolls away with the first screen.
  const freeze = () => {
    canvas.classList.add("still");
    fit();
    // The flames need a few pictures behind them.
    for (let i = 60; i >= 0; i--) r.draw(2 - i / 60, { ...place, form: 1, yaw: -0.12, pitch: 0, beat: 1, swirl: 0, dim: 1 });
  };

  const eye = { x: 0, y: 0, yaw: 0, pitch: 0 };
  addEventListener("pointermove", (e) => {
    if (e.pointerType !== "mouse") return;
    eye.x = (e.clientX / innerWidth) * 2 - 1;
    eye.y = 1 - (e.clientY / innerHeight) * 2;
  }, { passive: true });

  let shown = 0;
  let last = 0;
  let clock = 0;
  let frames = 0;
  let held = false;
  let gone = false;
  let frame = 0;

  const tick = (now: number) => {
    frame = requestAnimationFrame(tick);
    const step = Math.min(0.05, (now - last) / 1000);
    const real = now - last;
    last = now;
    if (held) return;
    const h = innerHeight;
    const past = scrollY / h;
    const rise = end && end.offsetParent ? smooth(h * 0.8, h * 0.18, end.getBoundingClientRect().top) : 0;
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
      y: mix(place.y + past * 1.1, 0.33, rise),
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
    if (change === "stop") giveUp();
  };
  // Even the fewest pixels are too many: the still picture takes the canvas's place.
  const giveUp = () => {
    cancelAnimationFrame(frame);
    still = true;
    gone = true;
    sessionStorage.setItem(SLOW, "1");
    const poster = canvas.cloneNode() as HTMLCanvasElement;
    poster.classList.add("off");
    canvas.replaceWith(poster);
    r.end();
    if (button) offerFire(button);
  };
  const run = () => {
    cancelAnimationFrame(frame);
    if (document.hidden || still) return;
    last = performance.now();
    frame = requestAnimationFrame(tick);
  };
  addEventListener("resize", () => { if (!gone) still ? freeze() : fit(); });
  document.addEventListener("visibilitychange", run);
  // The burning button draws a phoenix of its own: one at a time.
  document.addEventListener("phoenix:burn", (e) => { held = (e as CustomEvent<boolean>).detail; });
  canvas.addEventListener("webglcontextlost", () => { cancelAnimationFrame(frame); off(); });
  if (scrollY > innerHeight * 0.3) shown = 1;
  const set = (on: boolean) => {
    still = on;
    if (still) freeze();
    else {
      canvas.classList.remove("still");
      fit();
    }
    run();
    if (button) button.setAttribute("aria-pressed", String(still));
  };
  set(still);
  canvas.classList.add("on");
  if (button && !calm) {
    button.hidden = false;
    button.onclick = () => {
      localStorage.setItem(STILL, still ? "0" : "1");
      set(!still);
    };
  }
}
