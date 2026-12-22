import { useEffect, useRef, useState } from "react";
import { ask, send } from "./api";
import { act, applySkin, set, use, useState$ } from "./store";
import type { OutMode, OutputSettings } from "./types";
import { cx } from "./util";

export const SKINS: [string, string, string[]][] = [
  ["midnight", "Midnight Slate", ["#10141b", "#232b38", "#ff5a4f", "#49b6ff"]],
  ["stealth", "Pioneer Stealth", ["#000000", "#1b1b1d", "#ff2d2d", "#ffa51f"]],
  ["silver", "Technics Silver", ["#c9ccd0", "#eef0f1", "#c8102e", "#0b5fa5"]],
  ["day", "Day Shift", ["#f4f2ed", "#ffffff", "#d62828", "#0a6ebd"]],
];

function Appearance() {
  const skin = useState$((s) => s.ui.skin) ?? "midnight";
  return (
    <div className="skins" role="radiogroup" aria-label="Skin">
      {SKINS.map(([id, label, c]) => (
        <button key={id} role="radio" aria-checked={skin === id} onClick={() => { applySkin(id); act({ type: "ui", key: "skin", value: id }, (s) => { s.ui.skin = id; }); }}>
          <svg viewBox="0 0 120 64" preserveAspectRatio="none" aria-hidden><rect width="120" height="64" fill={c[0]} /><rect x="6" y="8" width="48" height="48" rx="3" fill={c[1]} /><rect x="66" y="8" width="48" height="48" rx="3" fill={c[1]} /><circle cx="30" cy="32" r="15" fill="none" stroke={c[2]} strokeWidth="4" /><circle cx="90" cy="32" r="15" fill="none" stroke={c[3]} strokeWidth="4" /></svg>
          {label}
        </button>
      ))}
    </div>
  );
}

const MODES: [OutMode, string, string][] = [
  ["single", "Speakers only", "One output for the room. The headphone buttons are silent."],
  ["split", "Splitter cable", "For a DJ split cable: the room on the left channel, headphones on the right, both in mono."],
  ["twoCards", "Two sound cards", "The room on one card, headphones on another, for example a USB headset."],
  ["fourChannel", "DJ controller", "One card with four outputs, such as the DDJ-400: the room on 1-2, headphones on 3-4."],
];

function Sound() {
  const o = useState$((s) => s.output);
  const [draft, setDraft] = useState<OutputSettings>(o.settings);
  const put = (p: Partial<OutputSettings>) => {
    const v = { ...draft, ...p };
    setDraft(v);
    if (v.mode !== "twoCards" || v.cue) void ask({ type: "output", value: v });
  };
  const pick = (value: string | null, none: string, f: (v: string | null) => void, label: string) => (
    <label>{label}<select value={value ?? ""} onChange={(e) => f(e.target.value || null)}>
      <option value="">{none}</option>
      {o.cards.map((c) => <option key={c.id} value={c.id}>{c.name}</option>)}
      {value && !o.cards.some((c) => c.id === value) && <option value={value}>Not connected</option>}
    </select></label>
  );
  return (
    <>
      <div className="modes" role="radiogroup" aria-label="How the headphones are connected">
        {MODES.map(([m, l, t]) => <button key={m} role="radio" aria-checked={draft.mode === m} onClick={() => put({ mode: m })}><b>{l}</b><span>{t}</span></button>)}
      </div>
      {pick(draft.master, "Windows default", (v) => put({ master: v }), "Sound card for the room")}
      {draft.mode === "twoCards" && pick(draft.cue, "Choose a card…", (v) => put({ cue: v }), "Sound card for the headphones")}
      <p className={cx("note", o.problem && "bad")}>{o.problem ?? (o.master ? `Playing on ${o.master}${o.rate ? ` at ${(o.rate / 1000).toFixed(1)} kHz` : ""}.${o.cue ? ` Headphones: ${o.cue}.` : ""}` : "No sound card is open.")}</p>
    </>
  );
}

function General() {
  const lyr = useState$((s) => s.lyricsOnline);
  const ctl = useState$((s) => s.controller);
  return (
    <>
      <label className="check"><input type="checkbox" checked={lyr} onChange={(e) => { const on = e.target.checked; act({ type: "lyricsOnline", on }, (s) => { s.lyricsOnline = on; }); }} />
        <span><b>Look up lyrics online</b>Sends the artist, title and length of a loaded song to lrclib.net. Lyrics that were found are kept for use without internet. Files ending in .lrc and lyrics inside a song always work.</span></label>
      <label className="check"><input type="checkbox" checked={ctl.on} onChange={(e) => { const on = e.target.checked; act({ type: "controller", on }, (s) => { s.controller.on = on; }); }} />
        <span><b>Pioneer DDJ-400</b>{!ctl.on ? "Switched off." : ctl.name ? "Connected." : "Not connected. It is recognised as soon as it is plugged in."} If a knob does not react, turn it past the value on the screen first.</span></label>
    </>
  );
}

const KEYS: [string, string][] = [
  ["Space", "Play or pause the active deck"], ["F1 / F2", "Cue deck A / B"], ["Shift+F1 / Shift+F2", "Deck A / B in the headphones"],
  ["F5", "Duck: everything down by 80%, and back"], ["F9", "Start or stop Automix"], ["Alt+1 … 8", "Play a sample"],
  ["Tab in the list", "Arrows choose, Enter loads on the free deck"], ["Ctrl+1 / Ctrl+2", "Load the selected track on deck A / B"],
  ["Ctrl+Q", "Add the selected tracks to Automix"], ["Ctrl+F", "Search"], ["Shift while loading", "Replace a playing deck although Shift Lock is on"],
];

const TABS = ["Appearance", "Sound", "Lyrics and controller", "Keyboard"] as const;

export function Settings() {
  const open = use((s) => s.settings);
  const [tab, setTab] = useState<(typeof TABS)[number]>("Appearance");
  const card = useRef<HTMLDivElement>(null);
  useEffect(() => { if (open) card.current?.focus(); }, [open]);
  if (!open) return null;
  const close = () => set({ settings: false });
  return (
    <div className="veil" onPointerDown={(e) => { if (e.target === e.currentTarget) close(); }}>
      <div className="card settings" role="dialog" aria-label="Settings" ref={card} tabIndex={-1} onKeyDown={(e) => { if (e.key === "Escape") { e.stopPropagation(); close(); } }}>
        <header><h2>Settings</h2><button className="btn icon" aria-label="Close" onClick={close}>×</button></header>
        <nav role="tablist">{TABS.map((t) => <button key={t} role="tab" aria-selected={t === tab} onClick={() => setTab(t)}>{t}</button>)}</nav>
        <div className="page" role="tabpanel">
          {tab === "Appearance" && <Appearance />}
          {tab === "Sound" && <Sound />}
          {tab === "Lyrics and controller" && <General />}
          {tab === "Keyboard" && <dl className="keys">{KEYS.map(([k, t]) => <div key={k}><dt>{k}</dt><dd>{t}</dd></div>)}</dl>}
        </div>
      </div>
    </div>
  );
}
export const stopRadio = () => send({ type: "radioStop" });
