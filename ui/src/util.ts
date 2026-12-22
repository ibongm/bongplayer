import type { Track } from "./types";

export const clamp = (v: number, a: number, b: number) => Math.min(b, Math.max(a, v));
export const cx = (...c: (string | false | null | undefined)[]) => c.filter(Boolean).join(" ");

export function time(s: number, tenths = false): string {
  const v = Math.max(0, tenths ? s : Math.floor(s));
  const h = Math.floor(v / 3600);
  const m = Math.floor(v / 60) % 60;
  const sec = v % 60;
  const tail = tenths ? (Math.floor(sec * 10) / 10).toFixed(1).padStart(4, "0") : String(sec).padStart(2, "0");
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${tail}` : `${m}:${tail}`;
}
export const name = (p: string) => p.split(/[\\/]/).filter(Boolean).pop() ?? p;
export const inside = (path: string, dir: string) => {
  const d = dir.replace(/[\\/]+$/, "");
  return path.startsWith(d) && /[\\/]/.test(path[d.length] ?? "");
};

const plain = (s: string) => s.normalize("NFD").replace(/\p{M}/gu, "").replace(/đ/gi, "d").toLowerCase();
const cache = new WeakMap<Track, string>();
/** Finds "zena" in "Žena" and "djordje" as typed. Every word must occur somewhere. */
export function matches(t: Track, query: string): boolean {
  let text = cache.get(t);
  if (text === undefined) {
    text = plain(`${t.artist} ${t.title} ${t.album} ${t.key} ${name(t.path)}`);
    cache.set(t, text);
  }
  return plain(query).split(/\s+/).every((w) => (text as string).includes(w));
}

export type SortKey = "title" | "artist" | "bpm" | "key" | "seconds";
const camelot = (k: string) => (k ? parseInt(k, 10) * 2 + (k.endsWith("B") ? 1 : 0) : 99);
const words = new Intl.Collator("hr", { numeric: true, sensitivity: "base" });
export function sorter(key: SortKey, down: boolean) {
  const f = (a: Track, b: Track) => {
    if (key === "bpm" || key === "seconds") return a[key] - b[key];
    if (key === "key") return camelot(a.key) - camelot(b.key);
    return words.compare(a[key], b[key]) || words.compare(a.title, b.title);
  };
  return (a: Track, b: Track) => (down ? -f(a, b) : f(a, b));
}

/** Selection as in Windows Explorer: click, Ctrl, Shift. */
export function select(list: string[], old: Set<string>, anchor: string | null, clicked: string, ctrl: boolean, shift: boolean) {
  if (shift && anchor) {
    const [a, b] = [list.indexOf(anchor), list.indexOf(clicked)].sort((x, y) => x - y);
    if (a >= 0) {
      const range = list.slice(a, b + 1);
      return { sel: new Set(ctrl ? [...old, ...range] : range), anchor };
    }
  }
  if (ctrl) {
    const sel = new Set(old);
    if (!sel.delete(clicked)) sel.add(clicked);
    return { sel, anchor: clicked };
  }
  return { sel: new Set([clicked]), anchor: clicked };
}

/** Index of the lyric line being sung; −1 before the first. */
export function lineAt(lines: { t: number }[], pos: number): number {
  let lo = 0;
  let hi = lines.length;
  while (lo < hi) {
    const m = (lo + hi) >> 1;
    if (lines[m].t <= pos) lo = m + 1;
    else hi = m;
  }
  return lo - 1;
}
