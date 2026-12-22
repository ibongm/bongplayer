import { useEffect, useRef } from "react";
import { send } from "./api";
import { Fader } from "./controls";
import { live } from "./live";
import { menu } from "./menu";
import { act, get, set, use, useState$ } from "./store";
import type { D } from "./types";
import { cx, time } from "./util";
import { Overview, PAD } from "./waves";

const LOOPS = [0.25, 0.5, 1, 2, 4, 8, 16, 32];
export const beats = (b: number) => (b < 1 ? `1/${1 / b}` : String(b));
export const percent = (p: number) => `${p >= 0 ? "+" : "−"}${Math.abs(p * 100).toFixed(2)}%`;

/** Text that changes many times a second, written directly to the page. */
export function Ticker({ className, text }: { className?: string; text: () => string }) {
  const ref = useRef<HTMLSpanElement>(null);
  const fn = useRef(text);
  fn.current = text;
  useEffect(() => {
    let old = "";
    return live.frame(() => {
      const t = fn.current();
      if (t !== old && ref.current) { ref.current.textContent = t; old = t; }
    });
  }, []);
  return <span className={className} ref={ref} />;
}

export function remaining(d: D): string {
  const t = get().state?.decks[d].track;
  if (!t) return "0:00.0";
  const left = (t.seconds - live.pos(d)) / Math.max(0.1, live.fast.d[d][1]);
  return `−${time(left, true)}`;
}
export function tempo(d: D): string {
  const t = get().state?.decks[d].track;
  return t && t.bpm > 0 ? (t.bpm * live.fast.d[d][1]).toFixed(1) : "–";
}

export function unload(deck: D) { send({ type: "unload", deck, force: get().shift }); }

/** Play and CUE, shared by the full deck and the small one. */
export function Transport({ deck, sync = true }: { deck: D; sync?: boolean }) {
  const ref = useRef<HTMLDivElement>(null);
  const synced = useState$((s) => s.decks[deck].synced);
  const loaded = useState$((s) => s.decks[deck].track !== null);
  useEffect(() => live.frame(() => {
    const [, , on, , , cue] = live.fast.d[deck];
    const el = ref.current;
    if (!el) return;
    el.classList.toggle("playing", on === 1);
    el.classList.toggle("atcue", on === 0 && Math.abs(live.pos(deck) - cue) < 0.02);
  }), [deck]);
  return (
    <div className="transport" ref={ref}>
      <button className="cue" disabled={!loaded} title={`Cue (F${deck + 1})\nStopped: sets the cue point here, or plays while held on it.\nPlaying: back to the cue point.`}
        onPointerDown={(e) => { if (e.button === 0) { e.currentTarget.setPointerCapture(e.pointerId); send({ type: "cueDown", deck }); } }}
        onLostPointerCapture={() => send({ type: "cueUp", deck })}>CUE</button>
      <button className="play" disabled={!loaded} title="Play / pause (Space for the active deck)" aria-label="Play or pause" onClick={() => send({ type: "toggle", deck })}>
        <svg viewBox="0 0 24 24" aria-hidden><path className="ic-play" d="M7 4.500v15l12.500-7.500z" /><path className="ic-pause" d="M6 5h4.500v14H6zM13.500 5H18v14h-4.500z" /></svg>
      </button>
      {sync && <button className={cx("sync", synced && "on")} disabled={!loaded} title="Match tempo and beat to the other deck" onClick={() => send({ type: "sync", deck })}>SYNC</button>}
    </div>
  );
}

function Platter({ deck }: { deck: D }) {
  const disc = useRef<HTMLDivElement>(null);
  const ring = useRef<SVGCircleElement>(null);
  const hand = useRef<number | null>(null);
  useEffect(() => live.frame(() => {
    const pos = live.pos(deck);
    // One turn is 1.8 seconds, like a record at 33⅓.
    if (disc.current) disc.current.style.transform = `rotate(${((pos / 1.8) * 360) % 360}deg)`;
    const len = get().state?.decks[deck].track?.seconds ?? 0;
    ring.current?.style.setProperty("stroke-dashoffset", String(100 - (len ? Math.min(1, pos / len) * 100 : 0)));
  }), [deck]);
  const angle = (e: React.PointerEvent) => {
    const b = e.currentTarget.getBoundingClientRect();
    return Math.atan2(e.clientY - b.top - b.height / 2, e.clientX - b.left - b.width / 2);
  };
  const up = () => { if (hand.current !== null) { hand.current = null; send({ type: "touch", deck, on: false }); } };
  return (
    <div className="platter" title="Turn the platter to scratch" aria-hidden
      onPointerDown={(e) => {
        if (e.button !== 0) return;
        e.currentTarget.setPointerCapture(e.pointerId);
        hand.current = angle(e);
        send({ type: "touch", deck, on: true });
      }}
      onPointerMove={(e) => {
        if (hand.current === null) return;
        const a = angle(e);
        let by = a - hand.current;
        if (by > Math.PI) by -= 2 * Math.PI;
        if (by < -Math.PI) by += 2 * Math.PI;
        hand.current = a;
        if (by !== 0) send({ type: "turn", deck, secs: (by / (2 * Math.PI)) * 1.8 });
      }}
      onLostPointerCapture={up}>
      <div className="disc" ref={disc}><i /></div>
      <svg viewBox="0 0 100 100"><circle className="track" cx="50" cy="50" r="47.500" pathLength="100" /><circle ref={ring} className="done" cx="50" cy="50" r="47.500" pathLength="100" /></svg>
      <div className="label"><b>{"AB"[deck]}</b><Ticker text={() => time(live.pos(deck))} /></div>
    </div>
  );
}

function Pads({ deck }: { deck: D }) {
  const cues = useState$((s) => s.decks[deck].cues);
  return (
    <div className="pads" role="group" aria-label="Hot cues">
      {cues.map((t, i) => (
        <button key={i} className={cx("pad", t !== null && "set")} style={{ "--c": PAD[i] } as React.CSSProperties}
          title={t === null ? `Hot cue ${"ABCDEFGH"[i]}: click to set it here` : `Hot cue ${"ABCDEFGH"[i]}: jump to ${time(t, true)}\nShift+click or right-click removes it`}
          onPointerDown={(e) => { if (e.button === 0) send({ type: e.shiftKey ? "clearCue" : "hotCue", deck, slot: i }); }}
          onKeyDown={(e) => { if (e.key === "Enter") send({ type: "hotCue", deck, slot: i }); if (e.key === "Delete") send({ type: "clearCue", deck, slot: i }); }}
          onContextMenu={(e) => { e.preventDefault(); if (t !== null) send({ type: "clearCue", deck, slot: i }); }}>
          <b>{"ABCDEFGH"[i]}</b><span>{t === null ? "" : time(t)}</span>
        </button>
      ))}
    </div>
  );
}

function Loops({ deck }: { deck: D }) {
  const d = useState$((s) => s.decks[deck]);
  const len = d.loop && d.loopOn && d.track && d.track.bpm > 0 ? ((d.loop[1] - d.loop[0]) * d.track.bpm) / 60 : 0;
  return (
    <div className="loops" role="group" aria-label="Loop">
      <div className="row">
        {LOOPS.map((b) => (
          <button key={b} className={cx("btn", Math.abs(len - b) < 0.01 && "on")} title={`Loop ${beats(b)} ${b > 1 ? "beats" : "beat"}. Press again to leave.`} onClick={() => send({ type: "loopBeats", deck, beats: b })}>{beats(b)}</button>
        ))}
      </div>
      <div className="row">
        <button className={cx("btn", d.loopIn !== null && !d.loopOn && "armed")} title="Loop starts here" onClick={() => send({ type: "loopIn", deck })}>IN</button>
        <button className="btn" title="Loop ends here" onClick={() => send({ type: "loopOut", deck })}>OUT</button>
        <button className={cx("btn wide", d.loopOn && "on")} disabled={!d.loop} title="Leave the loop, or go back into it" onClick={() => send({ type: "loopExit", deck })}>{d.loopOn ? "EXIT" : "RELOOP"}</button>
        <button className="btn" disabled={!d.loop} title="Half the loop" onClick={() => send({ type: "loopScale", deck, by: 0.5 })}>½×</button>
        <button className="btn" disabled={!d.loop} title="Double the loop" onClick={() => send({ type: "loopScale", deck, by: 2 })}>2×</button>
      </div>
    </div>
  );
}

function Pitch({ deck }: { deck: D }) {
  const pitch = useState$((s) => s.decks[deck].pitch);
  const range = useState$((s) => s.decks[deck].range);
  const lock = useState$((s) => s.decks[deck].keyLock);
  const bend = (v: number) => ({
    onPointerDown: (e: React.PointerEvent<HTMLButtonElement>) => { e.currentTarget.setPointerCapture(e.pointerId); send({ type: "bend", deck, value: v }); },
    onLostPointerCapture: () => send({ type: "bend", deck, value: 0 }),
  });
  const next = range < 0.1 ? 0.16 : range < 0.2 ? 0.5 : 0.08;
  return (
    <div className="pitch">
      <output className={cx(pitch !== 0 && "moved")}>{percent(pitch)}</output>
      <Fader className="tempo" label={`Tempo of deck ${"AB"[deck]}`} tip="Tempo. Up is slower, down is faster, as on a turntable" value={-pitch} min={-range} max={range} reset={0} text={(v) => percent(-v)}
        onChange={(v) => act({ type: "pitch", deck, value: -v }, (s) => { s.decks[deck].pitch = -v; s.decks[deck].synced = false; })} />
      <div className="row"><button className="btn" title="Hold to slow down a little" {...bend(-0.04)}>−</button><button className="btn" title="Hold to speed up a little" {...bend(0.04)}>+</button></div>
      <button className="btn" title="Range of the tempo fader" onClick={() => send({ type: "range", deck, value: next })}>±{Math.round(range * 100)}%</button>
      <button className={cx("btn", lock && "on")} title="Key lock: change tempo without changing the key" onClick={() => send({ type: "keyLock", deck, on: !lock })}>KEY</button>
    </div>
  );
}

export function Heading({ deck }: { deck: D }) {
  const d = useState$((s) => s.decks[deck]);
  const active = use((s) => s.active === deck);
  const t = d.track;
  return (
    <header className={cx(active && "active")}
      onContextMenu={(e) => menu(e, [
        { label: "Unload", off: !t, hint: "Shift if playing", run: () => unload(deck) },
        { label: "Look for lyrics again", off: !t, run: () => send({ type: "lyricsAgain", deck }) },
      ])}>
      <b className="letter" title={active ? "Active deck: Space plays and pauses it" : "Click to make this the active deck (Space)"}>{"AB"[deck]}</b>
      <div className="name">
        <strong title={t?.path}>{d.loading ? `Opening ${d.loading}…` : t ? t.title : "Drop a track here"}</strong>
        <span className={cx(d.error && "bad")}>{d.error ?? (t ? t.artist || "Unknown artist" : "or press A or B in the list")}</span>
      </div>
      {d.auto && <span className="chip" title="Automix plays this deck">AUTO</span>}
      {t?.key && <span className="chip key" title="Key (Camelot)">{t.key}</span>}
      <div className="num" title="Beats per minute now"><Ticker text={() => tempo(deck)} /><i>BPM</i></div>
      <div className="num long" title="Time left"><Ticker text={() => remaining(deck)} /><i>LEFT</i></div>
    </header>
  );
}

export function DeckPanel({ deck }: { deck: D }) {
  return (
    <section className={`deck d${deck}`} aria-label={`Deck ${"AB"[deck]}`} data-drop={`deck:${deck}`} onPointerDownCapture={() => { if (get().active !== deck) set({ active: deck }); }}>
      <Heading deck={deck} />
      <Overview deck={deck} />
      <div className="body">
        <div className="left"><Platter deck={deck} /></div>
        <div className="mid"><Pads deck={deck} /><Loops deck={deck} /><Transport deck={deck} /></div>
        <Pitch deck={deck} />
      </div>
    </section>
  );
}

/** The mini HUD of the library layout. */
export function MiniDeck({ deck }: { deck: D }) {
  return (
    <section className={`deck mini d${deck}`} aria-label={`Deck ${"AB"[deck]}`} data-drop={`deck:${deck}`} onPointerDownCapture={() => { if (get().active !== deck) set({ active: deck }); }}>
      <Heading deck={deck} />
      <div className="row"><Transport deck={deck} /><Overview deck={deck} /></div>
    </section>
  );
}
