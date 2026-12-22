import { useEffect, useRef } from "react";
import { Crossfader, Fader, Knob } from "./controls";
import { live } from "./live";
import { act, set, use, useState$ } from "./store";
import type { D } from "./types";
import { cx } from "./util";

const signed = (v: number, unit: string) => `${v > 0 ? "+" : v < 0 ? "−" : ""}${Math.abs(v).toFixed(1)}${unit}`;
const eqText = (v: number) => (v <= -0.995 ? "off" : v >= 0 ? signed(v * 6, " dB") : `${(40 * Math.log10(1 + v)).toFixed(1).replace("-", "−")} dB`);
const cent = (v: number) => `${Math.round(v * 100)}%`;

/** −48…0 dB to 0…1. */
const scale = (v: number) => Math.max(0, Math.min(1, 1 + (20 * Math.log10(Math.max(v, 1e-6))) / 48));

function Meter({ read, label }: { read: () => number; label: string }) {
  const ref = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    let hold = 0;
    return live.frame(() => {
      const v = scale(read());
      hold = Math.max(v, hold - 0.006);
      ref.current?.style.setProperty("--v", v.toFixed(3));
      ref.current?.style.setProperty("--hold", hold.toFixed(3));
    });
  }, [read]);
  return <span className="meter" ref={ref} role="img" aria-label={label}><i /><u /></span>;
}
const levels = [() => live.fast.d[0][3], () => live.fast.d[1][3]] as const;
const master = [() => live.fast.m[0], () => live.fast.m[1]] as const;

function Channel({ deck }: { deck: D }) {
  const d = useState$((s) => s.decks[deck]);
  const tone = deck === 0 ? "var(--a)" : "var(--b)";
  return (
    <div className={`channel c${deck}`} role="group" aria-label={`Channel ${"AB"[deck]}`}>
      <div className="knobs">
        <div className="cell"><Knob label="GAIN" tip="Input gain" value={d.trim} min={-12} max={12} reset={0} tone={tone} text={(v) => signed(v, " dB")}
          onChange={(v) => act({ type: "trim", deck, value: v }, (s) => { s.decks[deck].trim = v; })} /></div>
        {[2, 1, 0].map((b) => (
          <div className="cell" key={b}>
            <Knob label={["LOW", "MID", "HI"][b]} tip={["Bass", "Middle", "Treble"][b]} value={d.eq[b]} min={-1} max={1} reset={0} tone={tone} dead={d.kill[b]} text={eqText}
              onChange={(v) => act({ type: "eq", deck, band: b, value: v }, (s) => { s.decks[deck].eq[b] = v; })} />
            <button className={cx("kill", d.kill[b] && "on")} aria-pressed={d.kill[b]} title={`Kill ${["bass", "middle", "treble"][b]}`} onClick={() => act({ type: "kill", deck, band: b, on: !d.kill[b] }, (s) => { s.decks[deck].kill[b] = !d.kill[b]; })}>KILL</button>
          </div>
        ))}
        <div className="cell"><Knob label="FILTER" tip="Filter: left cuts highs, right cuts lows" value={d.filter} min={-1} max={1} reset={0} tone="var(--filter)" text={(v) => (v === 0 ? "off" : v < 0 ? `low-pass ${cent(-v)}` : `high-pass ${cent(v)}`)}
          onChange={(v) => act({ type: "filter", deck, value: v }, (s) => { s.decks[deck].filter = v; })} /></div>
      </div>
      <div className="strip">
        <div className="volume">
          <Meter read={levels[deck]} label={`Level of channel ${"AB"[deck]}`} />
          <Fader label={`Volume of deck ${"AB"[deck]}`} value={d.volume} min={0} max={1} reset={1} text={cent}
            onChange={(v) => act({ type: "volume", deck, value: v }, (s) => { s.decks[deck].volume = v; })} />
        </div>
        <button className={cx("pfl", d.pfl && "on")} aria-pressed={d.pfl} title={`Hear deck ${"AB"[deck]} in the headphones (Shift+F${deck + 1})`} aria-label={`Headphones ${"AB"[deck]}`} onClick={() => act({ type: "pfl", deck, on: !d.pfl }, (s) => { s.decks[deck].pfl = !d.pfl; })}>
          <svg viewBox="0 0 24 24" aria-hidden><path d="M4 14v-2a8 8 0 0 1 16 0v2M4 14h3v6H5a1 1 0 0 1-1-1zM20 14h-3v6h2a1 1 0 0 0 1-1z" /></svg>
        </button>
      </div>
    </div>
  );
}

export function StageTabs() {
  const karaoke = use((s) => s.karaoke);
  return (
    <div className="tabs" role="tablist">
      <button role="tab" aria-selected={!karaoke} onClick={() => set({ karaoke: false })}>MIX</button>
      <button role="tab" aria-selected={karaoke} title="Show the lyrics on the whole stage" onClick={() => set({ karaoke: true })}>KARAOKE</button>
    </div>
  );
}

const readCross = () => live.fast.xf;
export function Cross() {
  return <Crossfader read={readCross} onChange={(v) => { live.fast.xf = v; act({ type: "crossfader", value: v }); }} />;
}

export function Mixer() {
  const m = useState$((s) => s.master);
  const mix = useState$((s) => s.cueMix);
  const lvl = useState$((s) => s.cueLevel);
  const heads = useState$((s) => s.output.cue);
  const lim = useRef<HTMLSpanElement>(null);
  useEffect(() => live.frame(() => { lim.current?.classList.toggle("on", live.fast.lim === 1); }), []);
  return (
    <section className="mixer" aria-label="Mixer">
      <StageTabs />
      <div className="channels">
        <Channel deck={0} />
        <div className="master">
          <Knob label="MASTER" tip="Volume of the room" value={m} min={0} max={1} reset={0.9} text={cent} tone="var(--ink)" onChange={(v) => act({ type: "master", value: v }, (s) => { s.master = v; })} />
          <div className="vu"><Meter read={master[0]} label="Left" /><Meter read={master[1]} label="Right" /></div>
          <span className="lim" ref={lim} title="The limiter is holding back peaks. If it stays lit, turn the gain down.">LIMIT</span>
          <Knob label="CUE/MST" tip="Headphones: left = the cued deck, right = what the room hears" value={mix} min={0} max={1} reset={0} text={cent} tone="var(--cue)" onChange={(v) => act({ type: "cueMix", value: v }, (s) => { s.cueMix = v; })} />
          <Knob label="PHONES" tip={heads ? `Headphone volume. Output: ${heads}` : "Headphone volume. No headphone output is set up; see Settings, Sound"} value={lvl} min={0} max={1} reset={0.7} text={cent} tone="var(--cue)" onChange={(v) => act({ type: "cueLevel", value: v }, (s) => { s.cueLevel = v; })} />
        </div>
        <Channel deck={1} />
      </div>
      <Cross />
    </section>
  );
}
