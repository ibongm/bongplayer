import { useEffect, useRef } from "react";
import { send } from "./api";
import { live } from "./live";
import { get, use } from "./store";
import type { D, State } from "./types";
import { lineAt } from "./util";

export const COLUMNS = 150;
export const PAD = ["#ff4d5e", "#ff9d2e", "#ffd83d", "#5fd35a", "#2fd6c3", "#4aa8ff", "#a47bff", "#ff6fcf"];
const LYRIC = ["#7c5cff", "#0fa3b1", "#d1495b", "#3a86ff", "#b5651d"];
const PX = 110; // pixels per second at normal zoom
const TILE = 1024;

const colours = new Map<string, string>();
/** A colour of the current skin; looked up once, because this is asked on every frame. */
export function css(n: string): string {
  const key = `${document.documentElement.dataset.skin}${n}`;
  let v = colours.get(key);
  if (v === undefined) {
    v = getComputedStyle(document.documentElement).getPropertyValue(n).trim();
    if (v) colours.set(key, v);
  }
  return v;
}

/** Draws columns [from, …) of a waveform, `per` columns to a pixel. */
function bars(g: CanvasRenderingContext2D, wave: Uint8Array, w: number, h: number, from: number, per: number, tones: string[]) {
  const mid = h / 2;
  const n = wave.length / 3;
  for (let k = 0; k < 3; k++) {
    g.fillStyle = tones[k];
    for (let x = 0; x < w; x++) {
      const a = Math.floor(from + x * per);
      const b = Math.max(a + 1, Math.floor(from + (x + 1) * per));
      let v = 0;
      for (let i = Math.max(0, a); i < b && i < n; i++) v = Math.max(v, wave[i * 3 + k]);
      if (v === 0) continue;
      const y = Math.max(0.5, (v / 255) * mid * [0.98, 0.72, 0.5][k]);
      g.fillRect(x, mid - y, 1, y * 2);
    }
  }
}
const tones = (d: D) => { const c = d === 0 ? "a" : "b"; return [css(`--wave-${c}1`), css(`--wave-${c}2`), css(`--wave-${c}3`)]; };

function size(c: HTMLCanvasElement) {
  const k = window.devicePixelRatio || 1;
  const w = Math.round(c.clientWidth * k);
  const h = Math.round(c.clientHeight * k);
  if (c.width !== w || c.height !== h) { c.width = w; c.height = h; }
  return { w, h, k };
}

/** The scrolling waveform with beat lines, cue flags, loop and lyrics painted on it. */
export function Scroll({ deck }: { deck: D }) {
  const ref = useRef<HTMLCanvasElement>(null);
  const zoom = useRef(1);
  const hand = useRef<{ x: number; id: number } | null>(null);
  useEffect(() => {
    const c = ref.current;
    const g = c?.getContext("2d");
    if (!c || !g) return;
    let tiles = new Map<number, HTMLCanvasElement>();
    let made = "";
    let madeFor: Uint8Array | null = null;
    return live.frame(() => {
      const s = get();
      const st = s.state;
      if (!st || c.clientWidth === 0) return;
      const { w, h, k } = size(c);
      const d = st.decks[deck];
      const wave = s.waves[deck];
      const skin = document.documentElement.dataset.skin ?? "";
      const pps = PX * k * zoom.current;
      const key = `${h}/${pps}/${skin}`;
      if (key !== made || wave !== madeFor) { tiles = new Map(); made = key; madeFor = wave; }
      g.clearRect(0, 0, w, h);
      const pos = live.pos(deck);
      const mid = Math.round(w / 2);
      const X = (t: number) => mid + (t - pos) * pps;
      const [t0, t1] = [pos - mid / pps, pos + (w - mid) / pps];
      if (d.track) {
        if (d.loop) {
          g.fillStyle = css(deck === 0 ? "--a" : "--b");
          g.globalAlpha = d.loopOn ? 0.28 : 0.1;
          g.fillRect(X(d.loop[0]), 0, (d.loop[1] - d.loop[0]) * pps, h);
          g.globalAlpha = 1;
        }
        const first = Math.max(0, Math.floor((t0 * pps) / TILE));
        for (let i = first; i * TILE < t1 * pps && i * TILE < (wave.length / 3 / COLUMNS) * pps; i++) {
          let t = tiles.get(i);
          if (!t) {
            t = document.createElement("canvas");
            t.width = TILE;
            t.height = h;
            const tg = t.getContext("2d");
            if (tg) bars(tg, wave, TILE, h, (i * TILE * COLUMNS) / pps, COLUMNS / pps, tones(deck));
            tiles.set(i, t);
            if (tiles.size > 24) { const old = tiles.keys().next().value; if (old !== undefined) tiles.delete(old); }
          }
          g.drawImage(t, Math.round(X((i * TILE) / pps)), 0);
        }
        if (d.track.bpm > 0) {
          const beat = 60 / d.track.bpm;
          g.fillStyle = css("--grid");
          for (let n = Math.ceil((Math.max(0, t0) - d.track.firstBeat) / beat); ; n++) {
            const t = d.track.firstBeat + n * beat;
            if (t > t1 || t > d.track.seconds) break;
            g.fillRect(Math.round(X(t)), 0, k, h);
          }
        }
        paintLyrics(g, s.lyrics[deck], X, t0, t1, h, k, pos, d.track.seconds);
        g.font = `700 ${11 * k}px "Sofia Sans Variable"`;
        g.textBaseline = "top";
        d.cues.forEach((t, i) => {
          if (t === null || t < t0 - 1 || t > t1) return;
          const x = Math.round(X(t));
          g.fillStyle = PAD[i];
          g.fillRect(x - k, 0, 2 * k, h);
          g.fillRect(x, 0, 14 * k, 14 * k);
          g.fillStyle = "#000";
          g.fillText("ABCDEFGH"[i], x + 3.5 * k, 1.5 * k);
        });
        const cue = live.fast.d[deck][5];
        if (cue > t0 && cue < t1) {
          const x = Math.round(X(cue));
          g.fillStyle = css("--cue");
          g.beginPath(); g.moveTo(x - 6 * k, h); g.lineTo(x + 6 * k, h); g.lineTo(x, h - 8 * k); g.fill();
        }
      }
      g.fillStyle = css("--playhead");
      g.fillRect(mid - k, 0, 2 * k, h);
    });
  }, [deck]);
  const has = use((s) => s.state?.decks[deck].track != null);
  const picture = use((s) => s.waves[deck].length > 0);
  const problem = use((s) => s.state?.decks[deck].error);
  return (
    <div className={`wave w${deck}`} data-drop={`deck:${deck}`}>
      <b>{"AB"[deck]}</b>
      <canvas ref={ref} aria-label={`Waveform of deck ${"AB"[deck]}`}
        title="Drag to scratch. Wheel to zoom."
        onPointerDown={(e) => {
          if (e.button !== 0 || !has) return;
          e.currentTarget.setPointerCapture(e.pointerId);
          hand.current = { x: e.clientX, id: e.pointerId };
          send({ type: "touch", deck, on: true });
        }}
        onPointerMove={(e) => {
          if (!hand.current) return;
          const dx = hand.current.x - e.clientX;
          hand.current.x = e.clientX;
          if (dx !== 0) send({ type: "turn", deck, secs: dx / (PX * zoom.current) });
        }}
        onLostPointerCapture={() => { if (hand.current) { hand.current = null; send({ type: "touch", deck, on: false }); } }}
        onWheel={(e) => { zoom.current = Math.min(4, Math.max(0.25, zoom.current * (e.deltaY < 0 ? 1.25 : 0.8))); }} />
      {has && !picture && <span className="hint">{problem ?? "Drawing the waveform…"}</span>}
    </div>
  );
}

function paintLyrics(g: CanvasRenderingContext2D, l: ReturnType<typeof get>["lyrics"][0], X: (t: number) => number, t0: number, t1: number, h: number, k: number, pos: number, end: number) {
  if (!l?.synced) return;
  const top = h - 17 * k;
  g.font = `600 ${11.5 * k}px "Sofia Sans Variable"`;
  g.textBaseline = "middle";
  const now = lineAt(l.lines, pos);
  for (let i = Math.max(0, lineAt(l.lines, t0)); i < l.lines.length; i++) {
    const { t, text } = l.lines[i];
    if (t > t1) break;
    if (!text) continue;
    const [x, x2] = [X(t), X(Math.min(l.lines[i + 1]?.t ?? end, t + 12))];
    g.globalAlpha = i === now ? 0.95 : 0.6;
    g.fillStyle = LYRIC[i % LYRIC.length];
    g.fillRect(x, top, Math.max(2, x2 - x - 2 * k), 17 * k);
    g.globalAlpha = 1;
    g.save();
    g.beginPath();
    g.rect(x, top, x2 - x - 4 * k, 17 * k);
    g.clip();
    g.fillStyle = "#fff";
    g.fillText(text, Math.max(x, 0) + 5 * k, top + 9 * k);
    g.restore();
  }
}

/** The whole track at a glance. Click to jump. */
export function Overview({ deck }: { deck: D }) {
  const ref = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const c = ref.current;
    const g = c?.getContext("2d");
    if (!c || !g) return;
    let pic: HTMLCanvasElement | null = null;
    let key = "";
    let of: Uint8Array | null = null;
    return live.frame(() => {
      const s = get();
      if (!s.state || c.clientWidth === 0) return;
      const { w, h, k } = size(c);
      const d = s.state.decks[deck];
      const wave = s.waves[deck];
      const now = `${w}/${h}/${document.documentElement.dataset.skin}`;
      if (now !== key || of !== wave) {
        key = now;
        of = wave;
        pic = document.createElement("canvas");
        pic.width = w;
        pic.height = h;
        const pg = pic.getContext("2d");
        if (pg && wave.length > 0) bars(pg, wave, w, h, 0, wave.length / 3 / w, tones(deck));
      }
      g.clearRect(0, 0, w, h);
      const len = d.track?.seconds ?? 0;
      if (!d.track || len <= 0) return;
      const at = (live.pos(deck) / len) * w;
      if (pic) {
        g.globalAlpha = 0.35;
        g.drawImage(pic, 0, 0);
        g.globalAlpha = 1;
        if (at < w) g.drawImage(pic, at, 0, w - at, h, at, 0, w - at, h);
      }
      if (d.loop) {
        g.globalAlpha = d.loopOn ? 0.5 : 0.2;
        g.fillStyle = css(deck === 0 ? "--a" : "--b");
        g.fillRect((d.loop[0] / len) * w, 0, Math.max(2 * k, ((d.loop[1] - d.loop[0]) / len) * w), h);
        g.globalAlpha = 1;
      }
      d.cues.forEach((t, i) => {
        if (t === null) return;
        g.fillStyle = PAD[i];
        g.fillRect((t / len) * w - k, 0, 2 * k, h);
      });
      g.fillStyle = css("--playhead");
      g.fillRect(at - k, 0, 2 * k, h);
    });
  }, [deck]);
  const go = (e: React.PointerEvent) => {
    const b = e.currentTarget.getBoundingClientRect();
    const len = (get().state as State).decks[deck].track?.seconds;
    if (len) send({ type: "seek", deck, to: Math.min(1, Math.max(0, (e.clientX - b.left) / b.width)) * len });
  };
  return (
    <canvas ref={ref} className="overview" title="Click to jump" aria-label={`Overview of deck ${"AB"[deck]}`}
      onPointerDown={(e) => { if (e.button === 0) { e.currentTarget.setPointerCapture(e.pointerId); go(e); } }}
      onPointerMove={(e) => { if (e.buttons & 1) go(e); }} />
  );
}
