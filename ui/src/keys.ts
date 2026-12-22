import { send } from "./api";
import { toggleAutomix, toggleDuck } from "./extras";
import { act, get, set, uiEvents } from "./store";
import type { D } from "./types";

const typing = (t: EventTarget | null) => t instanceof HTMLElement && (t.matches("input:not([type=range]):not([type=checkbox]), textarea, select") || t.isContentEditable);

/** Keys a browser would use for itself: reload, back, find, zoom, print. They would stop the
 *  show or leave the program. */
export function isBrowserKey(e: Pick<KeyboardEvent, "key" | "ctrlKey" | "altKey" | "shiftKey">): boolean {
  const k = e.key.toLowerCase();
  if (["f3", "f5", "f6", "f7", "f11", "browserback", "browserforward", "browserrefresh", "browsersearch", "browserhome"].includes(k)) return true;
  if (e.altKey && (k === "arrowleft" || k === "arrowright")) return true;
  return e.ctrlKey && ["r", "p", "f", "g", "j", "u", "s", "o", "+", "-", "=", "0"].includes(k);
}

export function installKeys() {
  const cueing = new Set<D>();
  window.addEventListener("keydown", (e) => {
    if (e.key === "Shift") set({ shift: true });
    if (isBrowserKey(e)) e.preventDefault();
    const busy = get().settings || document.querySelector(".question");
    const f = /^F([12])$/.exec(e.key);
    if (f) {
      e.preventDefault();
      const deck = (Number(f[1]) - 1) as D;
      if (e.repeat) return;
      if (e.shiftKey) {
        const on = !get().state?.decks[deck].pfl;
        act({ type: "pfl", deck, on }, (s) => { s.decks[deck].pfl = on; });
      } else { cueing.add(deck); send({ type: "cueDown", deck }); }
    } else if (e.key === "F5") { if (!e.repeat) toggleDuck(); }
    else if (e.key === "F9") { e.preventDefault(); if (!e.repeat) toggleAutomix(); }
    else if (e.altKey && /^Digit[1-8]$/.test(e.code)) {
      e.preventDefault();
      if (!e.repeat) send({ type: "samplePlay", slot: Number(e.code[5]) - 1 });
    } else if (e.ctrlKey && e.key.toLowerCase() === "f") uiEvents.dispatchEvent(new Event("find"));
    else if (e.key === " " && !typing(e.target) && !busy) {
      // Space always means play, also when a button was clicked just before.
      e.preventDefault();
      if (!e.repeat) send({ type: "toggle", deck: get().active });
    }
  }, true);
  window.addEventListener("keyup", (e) => {
    if (e.key === "Shift") set({ shift: false });
    if (e.key === " " && !typing(e.target)) e.preventDefault();
    const f = /^F([12])$/.exec(e.key);
    const deck = f ? ((Number(f[1]) - 1) as D) : null;
    if (deck !== null && cueing.delete(deck)) send({ type: "cueUp", deck });
  }, true);
  window.addEventListener("blur", () => {
    set({ shift: false });
    for (const deck of cueing) send({ type: "cueUp", deck });
    cueing.clear();
  });
  // No browser menu, no back button on the mouse, no zooming, no opening of dropped files.
  window.addEventListener("contextmenu", (e) => { if (!typing(e.target)) e.preventDefault(); });
  for (const n of ["mousedown", "mouseup", "auxclick"] as const) window.addEventListener(n, (e) => { if (e.button === 3 || e.button === 4) e.preventDefault(); });
  window.addEventListener("wheel", (e) => { if (e.ctrlKey) e.preventDefault(); }, { passive: false });
  for (const n of ["dragover", "drop"] as const) window.addEventListener(n, (e) => e.preventDefault());
}
