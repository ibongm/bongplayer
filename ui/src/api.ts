// The one place that talks to the program: through Tauri in the real app, through a local
// test server in a browser.
import { invoke, isTauri } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export type Command = { type: string; [k: string]: unknown };
export const inApp = isTauri();

async function raw(c: Command): Promise<unknown> {
  if (inApp) return invoke("call", { c });
  const r = await fetch("/call", { method: "POST", body: JSON.stringify(c) });
  if (!r.ok) throw new Error(await r.text());
  return r.json();
}

const text = (e: unknown) => (e instanceof Error ? e.message : String(e));

let complain: (msg: string) => void = () => {};
export const onProblem = (f: (msg: string) => void) => { complain = f; };

// Live controls must arrive in the order they were made (CUE down before CUE up), so they go
// one after another. While one is on its way, newer values of the same knob replace older ones.
const line: { c: Command; key: string | null }[] = [];
let busy = false;
const KNOBS = new Set(["pitch", "trim", "volume", "eq", "filter", "crossfader", "master", "cueMix", "cueLevel", "samplerVolume", "radioVolume", "sampleGain", "seek"]);

async function pump() {
  if (busy) return;
  busy = true;
  for (let next = line.shift(); next; next = line.shift()) {
    try { await raw(next.c); } catch (e) { complain(text(e)); }
  }
  busy = false;
}

/** A live control. Problems are shown as a message. */
export function send(c: Command) {
  const key = KNOBS.has(c.type) ? `${c.type}/${String(c.deck ?? c.slot ?? "")}/${String(c.band ?? "")}` : null;
  const last = line[line.length - 1];
  if (key && last?.key === key) last.c = c;
  else line.push({ c, key });
  void pump();
}

/** A question, or work that may take a while. Returns null after showing a problem. */
export async function ask<T>(c: Command): Promise<T | null> {
  try { return (await raw(c)) as T; } catch (e) { complain(text(e)); return null; }
}

export async function wave(path: string): Promise<Uint8Array> {
  try {
    if (inApp) return new Uint8Array(await invoke<ArrayBuffer>("wave", { path }));
    return new Uint8Array(await (await fetch("/wave", { method: "POST", body: path })).arrayBuffer());
  } catch { return new Uint8Array(); }
}

const EVENTS = ["fast", "state", "queue", "tracks", "library", "wave", "lyrics", "notice", "ui"] as const;
export type EventName = (typeof EVENTS)[number];

export async function connect(on: (name: EventName, data: unknown) => void) {
  if (inApp) {
    await Promise.all(EVENTS.map((n) => listen(n, (e) => on(n, e.payload))));
    return;
  }
  const es = new EventSource("/events");
  for (const n of EVENTS) es.addEventListener(n, (e) => on(n, JSON.parse((e as MessageEvent<string>).data)));
  await new Promise((r) => { es.onopen = r; });
}

export async function pickFolder(): Promise<string | null> {
  if (!inApp) return window.prompt("Folder path (test mode)");
  const { open } = await import("@tauri-apps/plugin-dialog");
  const r = await open({ directory: true, title: "Choose a music folder" });
  return typeof r === "string" ? r : null;
}
export async function pickFile(title: string, extensions: string[]): Promise<string | null> {
  if (!inApp) return window.prompt(`${title}: file path (test mode)`);
  const { open } = await import("@tauri-apps/plugin-dialog");
  const r = await open({ multiple: false, title, filters: [{ name: title, extensions }] });
  return typeof r === "string" ? r : null;
}
export async function fullscreen(on: boolean) {
  try {
    if (inApp) {
      const { getCurrentWindow } = await import("@tauri-apps/api/window");
      await getCurrentWindow().setFullscreen(on);
    } else if (on) await document.documentElement.requestFullscreen();
    else if (document.fullscreenElement) await document.exitFullscreen();
  } catch { /* the stage still fills the window */ }
}
/** Files dragged in from Windows Explorer. */
export async function onFiles(move: (x: number, y: number) => void, drop: (x: number, y: number, paths: string[]) => void, leave: () => void) {
  if (!inApp) return;
  const { getCurrentWebview } = await import("@tauri-apps/api/webview");
  await getCurrentWebview().onDragDropEvent((e) => {
    const p = e.payload;
    if (p.type === "leave") { leave(); return; }
    const k = window.devicePixelRatio || 1;
    const [x, y] = [p.position.x / k, p.position.y / k];
    if (p.type === "drop") drop(x, y, p.paths);
    else move(x, y);
  });
}
