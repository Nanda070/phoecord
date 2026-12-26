// How a slow graphics card is treated: fewer pixels first, and a still picture when that is not enough.

/** Kept for the visit: this device could not draw the fire. */
export const SLOW = "phoenix-slow";
/** A picture that took longer than this (ms) counts as slow: fewer pixels. */
const LATE = 24;
/** With the fewest pixels, longer than this counts. Phones that save power draw 30 a second: not slow. */
const TOO_LATE = 50;
/** This much slow time (ms) before anything changes. */
const PATIENCE = 800;
/** One long pause is a busy page, not a slow card: no picture counts for more. */
const MOST = 400;
const FEWEST = 0.45;

export class Pace {
  /** The share of the picture's width and height that is drawn. */
  quality = 1;
  private slow = 0;

  /** Takes the time one picture took (ms); says what has to change. */
  next(ms: number): "fewer" | "stop" | undefined {
    const least = this.quality <= FEWEST;
    this.slow = ms > (least ? TOO_LATE : LATE) ? this.slow + Math.min(ms, MOST) : Math.max(0, this.slow - ms / 2);
    if (this.slow < PATIENCE) return;
    this.slow = 0;
    if (least) return "stop";
    this.quality *= 0.72;
    return "fewer";
  }
}
