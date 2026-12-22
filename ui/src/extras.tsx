// Header, sampler, radio strip, Automix panel and messages.
import { useEffect, useRef, useState } from "react";
import { pickFile, send } from "./api";
import { beginDrag } from "./drag";
import { live } from "./live";
import { menu } from "./menu";
import { act, dismiss, get, open, set, setLayout, use, useState$, type Layout } from "./store";
import type { MixStyle } from "./types";
import { cx, name, time } from "./util";
import { PAD } from "./waves";

export const AUDIO = ["mp3", "flac", "wav", "m4a", "aac", "ogg", "aif", "aiff"];

function Clock() {
  const [t, setT] = useState(() => new Date());
  useEffect(() => { const i = setInterval(() => setT(new Date()), 5000); return () => clearInterval(i); }, []);
  return <time className="clock">{t.toLocaleTimeString("hr-HR", { hour: "2-digit", minute: "2-digit" })}</time>;
}

export function toggleDuck() { const on = !get().state?.duck; act({ type: "duck", on }, (s) => { s.duck = on; }); }
export function toggleAutomix() { send({ type: "automix", on: !get().state?.automix.on }); }

export function Header() {
  const layout = use((s) => s.layout);
  const lock = useState$((s) => s.shiftLock);
  const duck = useState$((s) => s.duck);
  const auto = useState$((s) => s.automix.on);
  const out = useState$((s) => s.output);
  const ctl = useState$((s) => s.controller.name);
  const L: [Layout, string, string][] = [["standard", "Standard", "Decks, mixer and library"], ["decks", "Decks", "Large decks"], ["library", "Library", "Large library, small decks"]];
  return (
    <header className="top">
      <h1><svg viewBox="0 0 32 32" aria-hidden><circle cx="16" cy="16" r="11.500" /><path d="M16 4.500a11.500 11.500 0 0 1 10 17.250" /><circle className="dot" cx="16" cy="16" r="4.500" /></svg>Bong<span>Player</span></h1>
      <nav aria-label="Layout">{L.map(([id, label, tip]) => <button key={id} aria-pressed={layout === id} title={tip} onClick={() => setLayout(id)}>{label}</button>)}</nav>
      <Clock />
      <span className="grow" />
      <button className={cx("status", (!out.master || out.problem) && "bad")} title={out.problem ?? `Sound: ${out.master}${out.cue ? `\nHeadphones: ${out.cue}` : ""}`} onClick={() => set({ settings: true })}>
        <i />{out.master ? (out.problem ? "Check sound" : out.master) : "No sound"}
      </button>
      {ctl && <span className="status" title="Controller connected"><i />{ctl}</span>}
      <button className={cx("btn", lock && "on")} aria-pressed={lock} title="Shift Lock: a playing deck can't be replaced and a crate can't be deleted unless you hold Shift" onClick={() => act({ type: "shiftLock", on: !lock }, (s) => { s.shiftLock = !lock; })}>SHIFT LOCK</button>
      <button className={cx("btn", auto && "on")} aria-pressed={auto} title="Start or stop Automix (F9)" onClick={toggleAutomix}>AUTOMIX</button>
      <button className={cx("btn duck", duck && "on")} aria-pressed={duck} title="Turn everything down by 80% at once, and back (F5)" onClick={toggleDuck}>DUCK</button>
      <button className="btn icon" title="Settings" aria-label="Settings" onClick={() => set({ settings: true })}>
        <svg viewBox="0 0 24 24" aria-hidden><path d="M4 7h9M17 7h3M4 17h3M11 17h9" /><circle cx="15" cy="7" r="2.200" /><circle cx="9" cy="17" r="2.200" /></svg>
      </button>
    </header>
  );
}

export function RadioStrip() {
  const r = useState$((s) => s.radio);
  const vol = useState$((s) => s.radioVolume);
  if (!r.on) return null;
  const text = r.status === "playing" ? r.title || "On air" : r.status === "connecting" ? "Connecting…" : r.message;
  return (
    <section className={cx("onair", r.status !== "playing" && "off")} aria-label="Radio">
      <b>{r.status === "failed" ? "RADIO" : "ON AIR"}</b><strong>{r.station}</strong><span title={text}>{text}</span>
      <input type="range" min={0} max={1} step={0.01} value={vol} aria-label="Radio volume" title="Radio volume" onChange={(e) => { const v = Number(e.target.value); act({ type: "radioVolume", value: v }, (s) => { s.radioVolume = v; }); }} />
      <button className="btn" onClick={() => send({ type: "radioStop" })}>Stop radio</button>
    </section>
  );
}

export function Sampler() {
  const slots = useState$((s) => s.sampler);
  const vol = useState$((s) => s.samplerVolume);
  const ref = useRef<HTMLElement>(null);
  useEffect(() => {
    let old = -1;
    return live.frame(() => {
      if (live.fast.smp === old) return;
      old = live.fast.smp;
      ref.current?.querySelectorAll(".sample").forEach((e, i) => e.classList.toggle("on", (old & (1 << i)) !== 0));
    });
  }, []);
  const choose = async (slot: number) => { const p = await pickFile("Sound for the sampler", AUDIO); if (p) send({ type: "sampleSet", slot, path: p }); };
  return (
    <section className="sampler" ref={ref} aria-label="Sampler">
      <h2 title="Music goes down by 9 dB while a sample plays">SAMPLER</h2>
      {slots.map((x, i) => (
        <button key={i} className={cx("sample", x.path && "set", x.error && "broken")} data-drop={`sample:${i}`} style={{ "--c": PAD[i] } as React.CSSProperties}
          title={x.path ? `${x.name}${x.error ? `\n${x.error}` : ""}\nAlt+${i + 1}. Right-click for more.` : `Empty. Drop a sound here, or click to choose one.`}
          onPointerDown={(e) => { if (e.button === 0 && x.path) send({ type: "samplePlay", slot: i }); }}
          onClick={(e) => { if (!x.path) void choose(i); else if (e.detail === 0) send({ type: "samplePlay", slot: i }); }}
          onContextMenu={(e) => menu(e, x.path ? [
            { label: "Stop", run: () => send({ type: "sampleStop", slot: i }) },
            { label: "Volume", sub: [6, 3, 0, -3, -6, -12].map((g) => ({ label: `${g > 0 ? "+" : ""}${g} dB`, hint: Math.abs(x.gain - g) < 0.5 ? "✓" : "", run: () => act({ type: "sampleGain", slot: i, value: g }, (s) => { s.sampler[i].gain = g; }) })) },
            "line",
            { label: "Choose another sound…", run: () => void choose(i) },
            { label: "Empty this slot", danger: true, run: () => send({ type: "sampleClear", slot: i }) },
          ] : [{ label: "Choose a sound…", run: () => void choose(i) }])}>
          <b>{i + 1}</b><span>{x.path ? x.name : "Empty"}</span>
        </button>
      ))}
      <input type="range" min={0} max={1} step={0.01} value={vol} aria-label="Sampler volume" title="Sampler volume" onChange={(e) => { const v = Number(e.target.value); act({ type: "samplerVolume", value: v }, (s) => { s.samplerVolume = v; }); }} />
    </section>
  );
}

const STYLES: [MixStyle, string, string][] = [
  ["smooth", "Smooth", "Crossfade over the whole length"],
  ["bassSwap", "Bass swap", "Both tracks overlap, the bass changes over in the middle"],
  ["cut", "Cut", "Straight to the next track"],
  ["echoOut", "Echo out", "The old track leaves with an echo"],
];

export function Automix() {
  const a = useState$((s) => s.automix);
  const queue = use((s) => s.queue);
  const tracks = use((s) => s.library.tracks);
  const [sel, setSel] = useState<number | null>(null);
  const change = (p: Partial<typeof a>) => act({ type: "automixSet", ...p }, (s) => { Object.assign(s.automix, p); });
  const total = queue.reduce((n, q) => n + (tracks.get(q.path)?.seconds ?? 0), 0);
  const list = useRef<HTMLOListElement>(null);
  const [shown, setShown] = useState(200);
  return (
    <section className="automix" aria-label="Automix" data-drop="queue">
      <div className="head">
        <button className={cx("go", a.on && "on")} title="F9" onClick={toggleAutomix}>{a.on ? "Stop Automix" : "Start Automix"}</button>
        <button className="btn" disabled={!a.on} title="Mix into the next track now" onClick={() => send({ type: "mixNow" })}>Next now</button>
      </div>
      {a.on && <p className="now" role="status">{a.status || "Starting"}</p>}
      <div className="opts">
        <label>Mix<select value={a.style} title={STYLES.find((s) => s[0] === a.style)?.[2]} onChange={(e) => change({ style: e.target.value as MixStyle })}>{STYLES.map(([v, l]) => <option key={v} value={v}>{l}</option>)}</select></label>
        <label className={cx(a.style === "cut" && "off")}>Length<select value={a.fade} disabled={a.style === "cut"} onChange={(e) => change({ fade: Number(e.target.value) })}>{[2, 4, 6, 8, 10, 12, 16, 20, 30].map((f) => <option key={f} value={f}>{f} s</option>)}</select></label>
        <label className="check" title="Match the tempo of the next track, if they are within 8%"><input type="checkbox" checked={a.sync} onChange={(e) => change({ sync: e.target.checked })} />Sync BPM</label>
        <label className="check" title="Played tracks go back to the end of the queue"><input type="checkbox" checked={a.repeat} onChange={(e) => change({ repeat: e.target.checked })} />Repeat</label>
      </div>
      <div className="sum">
        <span>{queue.length === 0 ? "Queue is empty" : `${queue.length} ${queue.length === 1 ? "track" : "tracks"}, ${time(total)}`}</span>
        <button className="link" disabled={queue.length < 2} onClick={() => send({ type: "queueShuffle" })}>Shuffle</button>
        <button className="link" disabled={queue.length === 0} onClick={() => send({ type: "queueClear" })}>Clear</button>
      </div>
      <ol ref={list} tabIndex={0} aria-label="Queue" onScroll={(e) => { const t = e.currentTarget; if (t.scrollTop + t.clientHeight > t.scrollHeight - 300 && shown < queue.length) setShown(shown + 200); }}
        onKeyDown={(e) => { if (e.key === "Delete" && sel !== null) { send({ type: "queueRemove", ids: [sel] }); e.stopPropagation(); } }}>
        {queue.slice(0, shown).map((q, i) => {
          const t = tracks.get(q.path);
          return (
            <li key={q.id} data-qi={i} className={cx(t?.problem && "broken", sel === q.id && "sel", i === 0 && a.next !== null && "next")} title={t?.problem || undefined}
              onPointerDown={(e) => { setSel(q.id); beginDrag(e, () => [q.path], () => t?.title ?? name(q.path), q.id); }}
              onContextMenu={(e) => { setSel(q.id); menu(e, [
                { label: "Play next", off: i === 0, run: () => send({ type: "queueMove", id: q.id, to: 0 }) },
                { label: "Move to the end", off: i === queue.length - 1, run: () => send({ type: "queueMove", id: q.id, to: queue.length }) },
                "line", { label: "Remove", hint: "Del", danger: true, run: () => send({ type: "queueRemove", ids: [q.id] }) }]); }}>
              <span className="n">{i === 0 && a.next !== null ? "AB"[a.next] : i + 1}</span>
              <span className="t"><b>{t?.title ?? name(q.path)}</b><i>{t?.artist}</i></span>
              <span className="d">{t ? time(t.seconds) : ""}</span>
              <button aria-label="Remove" title="Remove" onPointerDown={(e) => e.stopPropagation()} onClick={() => send({ type: "queueRemove", ids: [q.id] })}>×</button>
            </li>
          );
        })}
        {queue.length === 0 && <li className="empty">Drag tracks or whole crates here, or right-click tracks and choose “Add to Automix”.</li>}
      </ol>
    </section>
  );
}

export function Toasts() {
  const t = use((s) => s.toasts);
  return <div className="toasts" role="alert">{t.map((x) => <button key={x.id} className={x.kind} title="Close" onClick={() => dismiss(x.id)}>{x.text}</button>)}</div>;
}
export const goRadio = () => open({ kind: "radio" });
