// Dragging tracks inside the program. Windows switches the browser's own drag and drop off
// when a program accepts files, so this uses plain pointer events.
//
// A drop target is any element with data-drop: "deck:0", "queue", "crate:5", "sample:3".
import { useEffect, useState } from "react";
import { ask, onFiles, send } from "./api";
import { act, get, toast } from "./store";
import type { D } from "./types";

interface Drag { paths: string[]; label: string; x: number; y: number; queueId?: number }
let drag: Drag | null = null;
let show: (d: Drag | null) => void = () => {};
let lit: Element | null = null;

function target(x: number, y: number) {
  return document.elementFromPoint(x, y)?.closest("[data-drop]") ?? null;
}
function light(el: Element | null) {
  if (el === lit) return;
  lit?.classList.remove("drop");
  el?.classList.add("drop");
  lit = el;
}
/** Place in the queue under the pointer. */
function queueIndex(y: number): number | undefined {
  const rows = [...document.querySelectorAll<HTMLElement>("[data-qi]")];
  for (const r of rows) {
    const b = r.getBoundingClientRect();
    if (y < b.top + b.height / 2) return Number(r.dataset.qi);
  }
  return undefined;
}

export function loadTo(deck: D, path: string, force = false) {
  send({ type: "load", deck, path, force: force || get().shift });
}

async function dropOn(el: Element, paths: string[], y: number, queueId?: number) {
  const [kind, arg] = ((el as HTMLElement).dataset.drop ?? "").split(":");
  if (paths.length === 0) return;
  if (kind === "deck") loadTo(Number(arg) as D, paths[0]);
  else if (kind === "queue") {
    const at = queueIndex(y);
    if (queueId !== undefined) {
      const from = get().queue.findIndex((q) => q.id === queueId);
      const to = at === undefined ? get().queue.length : at > from ? at - 1 : at;
      send({ type: "queueMove", id: queueId, to });
    } else {
      const n = await ask<number>({ type: "queueAdd", paths, at: at ?? null });
      if (n) toast("good", `${n} ${n === 1 ? "track" : "tracks"} added to Automix`);
    }
  } else if (kind === "crate") {
    const n = await ask<number>({ type: "crateAdd", id: Number(arg), paths });
    if (n !== null) toast("good", n ? `${n} ${n === 1 ? "track" : "tracks"} added to the crate` : "Already in this crate");
  } else if (kind === "sample") {
    act({ type: "sampleSet", slot: Number(arg), path: paths[0] });
  } else if (kind === "library") {
    const n = await ask<string[]>({ type: "addFiles", paths });
    if (n) toast("good", `${n.length} ${n.length === 1 ? "track" : "tracks"} added to the library`);
  }
}

/** Call from onPointerDown. Dragging begins after a few pixels, so clicks stay clicks. */
export function beginDrag(e: React.PointerEvent, paths: () => string[], label: () => string, queueId?: number) {
  if (e.button !== 0) return;
  const [x0, y0] = [e.clientX, e.clientY];
  const move = (m: PointerEvent) => {
    if (!drag && Math.hypot(m.clientX - x0, m.clientY - y0) < 6) return;
    drag = drag ? { ...drag, x: m.clientX, y: m.clientY } : { paths: paths(), label: label(), x: m.clientX, y: m.clientY, queueId };
    document.body.classList.add("dragging");
    light(target(m.clientX, m.clientY));
    show(drag);
  };
  const end = (m: PointerEvent | KeyboardEvent) => {
    window.removeEventListener("pointermove", move);
    window.removeEventListener("pointerup", end);
    window.removeEventListener("keydown", esc, true);
    document.body.classList.remove("dragging");
    const [d, el] = [drag, lit];
    light(null);
    drag = null;
    show(null);
    if (d && el && m instanceof PointerEvent) {
      void dropOn(el, d.paths, m.clientY, d.queueId);
      // The click that follows a drag must not press what is under it.
      window.addEventListener("click", (c) => { c.stopPropagation(); c.preventDefault(); }, { capture: true, once: true });
      setTimeout(() => window.dispatchEvent(new MouseEvent("click", { bubbles: false })), 0);
    }
  };
  const esc = (k: KeyboardEvent) => { if (k.key === "Escape") { k.stopPropagation(); end(k); } };
  window.addEventListener("pointermove", move);
  window.addEventListener("pointerup", end);
  window.addEventListener("keydown", esc, true);
}

export function DragLayer() {
  const [d, setD] = useState<Drag | null>(null);
  useEffect(() => {
    show = setD;
    void onFiles(
      (x, y) => light(target(x, y)),
      (x, y, paths) => { const el = target(x, y); light(null); if (el) void dropOn(el, paths, y); },
      () => light(null),
    );
    return () => { show = () => {}; };
  }, []);
  return d && <div className="ghost" style={{ left: d.x + 14, top: d.y + 10 }}>{d.label}</div>;
}
