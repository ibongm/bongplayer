import { useSyncExternalStore } from "react";
import { ask, connect, onProblem, send, wave, type Command } from "./api";
import { live } from "./live";
import type { CrateInfo, D, Fast, Library, Lyrics, QueueItem, State, Track } from "./types";

export type Layout = "standard" | "decks" | "library";
export type View = { kind: "all" } | { kind: "folder"; path: string } | { kind: "crate"; id: number } | { kind: "radio" };
export interface Toast { id: number; kind: "good" | "warn" | "bad"; text: string }

interface Shape {
  state: State | null;
  queue: QueueItem[];
  library: Library;
  crate: { id: number; paths: string[] } | null;
  waves: [Uint8Array, Uint8Array];
  lyrics: [Lyrics | null, Lyrics | null];
  toasts: Toast[];
  layout: Layout;
  view: View;
  karaoke: boolean;
  settings: boolean;
  active: D;
  shift: boolean;
}

const empty = new Uint8Array();
let S: Shape = {
  state: null, queue: [], library: { tracks: new Map(), folders: [], crates: [] }, crate: null,
  waves: [empty, empty], lyrics: [null, null], toasts: [], layout: "standard", view: { kind: "all" },
  karaoke: false, settings: false, active: 0, shift: false,
};
const subs = new Set<() => void>();
export const get = () => S;
export function set(p: Partial<Shape>) {
  S = { ...S, ...p };
  subs.forEach((f) => f());
}
const sub = (f: () => void) => { subs.add(f); return () => { subs.delete(f); }; };
export const use = <T,>(pick: (s: Shape) => T): T => useSyncExternalStore(sub, () => pick(S));
/** State from the program; components using it render only once it is there. */
export const useState$ = <T,>(pick: (s: State) => T): T => use((s) => pick(s.state as State));

let toastId = 0;
export function toast(kind: Toast["kind"], text: string) {
  if (S.toasts.some((t) => t.text === text)) return;
  const t = { id: ++toastId, kind, text };
  set({ toasts: [...S.toasts.slice(-3), t] });
  setTimeout(() => dismiss(t.id), kind === "good" ? 3500 : 7000);
}
export const dismiss = (id: number) => set({ toasts: S.toasts.filter((t) => t.id !== id) });

/** Shows a control's new value at once; the program confirms it a moment later. */
export function act(c: Command, change?: (s: State) => void) {
  if (change && S.state) {
    const next = structuredClone(S.state);
    change(next);
    hold = performance.now();
    set({ state: next });
  }
  send(c);
}
// While a knob is being turned, slightly older states from the program are not shown.
let hold = 0;
let waiting: State | null = null;
function take(s: State) {
  const left = 180 - (performance.now() - hold);
  if (left <= 0) {
    waiting = null;
    const old = S.state;
    set({ state: s });
    for (const d of [0, 1] as D[]) if (old?.decks[d].track?.path !== s.decks[d].track?.path) void loadWave(d);
    return;
  }
  if (!waiting) setTimeout(() => { const w = waiting; waiting = null; if (w) take(w); }, left);
  waiting = s;
}

async function loadWave(d: D) {
  const path = S.state?.decks[d].track?.path;
  const data = path ? await wave(path) : empty;
  // Quiet recordings fill the picture as well as loud ones do.
  const top = data.reduce((a, b) => Math.max(a, b), 0);
  if (top > 20 && top < 250) for (let i = 0; i < data.length; i++) data[i] = Math.round((data[i] * 250) / top);
  if (S.state?.decks[d].track?.path !== path) return;
  const waves: Shape["waves"] = [...S.waves];
  waves[d] = data;
  set({ waves });
}

export async function reloadLibrary() {
  const r = await ask<{ tracks: Track[]; folders: string[]; crates: CrateInfo[] }>({ type: "library" });
  if (!r) return;
  set({ library: { tracks: new Map(r.tracks.map((t) => [t.path, t])), folders: r.folders, crates: r.crates } });
  const v = S.view;
  if (v.kind === "crate") {
    if (r.crates.some((c) => c.id === v.id)) await loadCrate(v.id);
    else open({ kind: "all" });
  } else if (v.kind === "folder" && !r.folders.includes(v.path)) open({ kind: "all" });
}
async function loadCrate(id: number) {
  const paths = await ask<string[]>({ type: "crate", id });
  if (paths) set({ crate: { id, paths } });
}
export function open(view: View) {
  set({ view, crate: view.kind === "crate" && S.crate?.id === view.id ? S.crate : null });
  if (view.kind === "crate") void loadCrate(view.id);
}
export function setLayout(layout: Layout) {
  set({ layout, karaoke: false });
  send({ type: "ui", key: "layout", value: layout });
}
export function applySkin(skin: unknown) {
  document.documentElement.dataset.skin = typeof skin === "string" && skin ? skin : "midnight";
}

/** Events meant for parts of the screen: load the selected track, turn the browse knob. */
export const uiEvents = new EventTarget();

export async function start() {
  onProblem((m) => toast("bad", m));
  await connect((name, data) => {
    switch (name) {
      case "fast": live.feed(data as Fast); break;
      case "state": take(data as State); break;
      case "queue": set({ queue: data as QueueItem[] }); break;
      case "library": void reloadLibrary(); break;
      case "tracks": {
        const tracks = new Map(S.library.tracks);
        for (const t of data as Track[]) tracks.set(t.path, t);
        set({ library: { ...S.library, tracks } });
        break;
      }
      case "wave": setTimeout(() => void loadWave((data as { deck: D }).deck), 120); break;
      case "lyrics": {
        const { deck, lyrics } = data as { deck: D; lyrics: Lyrics | null };
        const l: Shape["lyrics"] = [...S.lyrics];
        l[deck] = lyrics;
        set({ lyrics: l });
        break;
      }
      case "notice": { const n = data as { kind: Toast["kind"]; text: string }; toast(n.kind, n.text); break; }
      case "ui": {
        const e = data as { type: string; id?: number };
        if (e.type === "openCrate" && e.id) { void reloadLibrary().then(() => open({ kind: "crate", id: e.id as number })); }
        else uiEvents.dispatchEvent(new CustomEvent(e.type, { detail: e }));
        break;
      }
    }
  });
  const r = await ask<{ state: State; queue: QueueItem[] }>({ type: "state" });
  if (r) {
    applySkin(r.state.ui.skin);
    const l = r.state.ui.layout;
    set({ state: r.state, queue: r.queue, layout: l === "decks" || l === "library" ? l : "standard" });
  }
  await reloadLibrary();
  for (const d of [0, 1] as D[]) {
    void loadWave(d);
    const l = await ask<Lyrics | null>({ type: "lyrics", deck: d });
    const lyrics: Shape["lyrics"] = [...S.lyrics];
    lyrics[d] = l;
    set({ lyrics });
  }
}
