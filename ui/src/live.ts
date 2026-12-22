// Fast-moving values (positions, meters). They never go through React; canvases read them on
// every frame.
import type { D, Fast } from "./types";

type Clock = { pos: number; at: number; speed: number; on: boolean };

/** Keeps a smooth position between the program's reports (about 40 a second). */
export function follow(c: Clock, reported: number, speed: number, on: boolean, now: number): Clock {
  const guess = c.on ? c.pos + (c.speed * (now - c.at)) / 1000 : c.pos;
  const off = reported - guess;
  // Jumps are shown at once, small timing differences are smoothed away.
  const pos = !on || Math.abs(off) > 0.08 ? reported : guess + off * 0.12;
  return { pos, at: now, speed, on };
}

class Live {
  fast: Fast = { d: [[0, 1, 0, 0, 0, 0], [0, 1, 0, 0, 0, 0]], m: [0, 0], lim: 0, xf: 0.5, smp: 0, mix: 0 };
  private clock: [Clock, Clock] = [{ pos: 0, at: 0, speed: 1, on: false }, { pos: 0, at: 0, speed: 1, on: false }];
  private last = [0, 0];
  private frames = new Set<(now: number) => void>();
  private running = false;

  feed(f: Fast) {
    const now = performance.now();
    for (const d of [0, 1] as D[]) {
      const [pos, speed, on] = f.d[d];
      // A platter moved by hand: follow the reports, not the tempo.
      const moved = Math.abs(pos - this.last[d]) > 1e-6;
      this.clock[d] = follow(this.clock[d], pos, speed, on === 1 && moved, now);
      this.last[d] = pos;
    }
    this.fast = f;
  }
  pos(d: D): number {
    const c = this.clock[d];
    const age = Math.min(performance.now() - c.at, 200);
    return c.on ? c.pos + (c.speed * age) / 1000 : c.pos;
  }
  playing(d: D): boolean { return this.fast.d[d][2] === 1; }
  /** The deck the room hears most. */
  audible(vol: [number, number]): D {
    const x = this.fast.xf;
    const a = this.playing(0) ? Math.cos((x * Math.PI) / 2) * vol[0] : -1;
    const b = this.playing(1) ? Math.sin((x * Math.PI) / 2) * vol[1] : -1;
    return b > a ? 1 : 0;
  }
  /** Calls `f` on every screen refresh until the returned function is called. */
  frame(f: (now: number) => void): () => void {
    this.frames.add(f);
    if (!this.running) {
      this.running = true;
      const loop = (now: number) => {
        this.frames.forEach((g) => g(now));
        if (this.frames.size > 0) requestAnimationFrame(loop);
        else this.running = false;
      };
      requestAnimationFrame(loop);
    }
    return () => { this.frames.delete(f); };
  }
}
export const live = new Live();
