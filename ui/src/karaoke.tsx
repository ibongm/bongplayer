import { useEffect, useRef, useState } from "react";
import { fullscreen, send } from "./api";
import { live } from "./live";
import { StageTabs } from "./mixer";
import { get, set, use } from "./store";
import type { D } from "./types";
import { cx, lineAt } from "./util";
import { Transport } from "./deck";

/** Lyrics for the whole room: the line being sung is large, the ones around it are dim. */
export function Karaoke({ full, setFull }: { full: boolean; setFull: (v: boolean) => void }) {
  const [deck, setDeck] = useState<D>(0);
  const [i, setI] = useState(-1);
  const lyrics = use((s) => s.lyrics[deck]);
  const track = use((s) => s.state?.decks[deck].track ?? null);
  const radio = use((s) => s.state?.radio.on ?? false);
  const online = use((s) => s.state?.lyricsOnline ?? false);
  const bar = useRef<HTMLElement>(null);
  const line = useRef(-1);
  useEffect(() => live.frame(() => {
    const s = get();
    if (!s.state) return;
    // The stage follows the deck the room hears.
    if (live.playing(0) || live.playing(1)) {
      const a = live.audible([s.state.decks[0].volume, s.state.decks[1].volume]);
      if (a !== deck) { setDeck(a); return; }
    }
    const l = s.lyrics[deck];
    if (!l?.synced) return;
    const pos = live.pos(deck);
    const n = lineAt(l.lines, pos);
    if (n !== line.current) { line.current = n; setI(n); }
    const end = l.lines[n + 1]?.t;
    const start = l.lines[n]?.t ?? 0;
    // Before the first line and in long breaks a bar counts down to the next one.
    const wait = end !== undefined && (n < 0 || !l.lines[n].text || end - start > 12);
    bar.current?.style.setProperty("--p", wait ? String(Math.min(1, (pos - start) / (end - start))) : "0");
  }), [deck]);

  let body;
  if (radio && !live.playing(0) && !live.playing(1)) body = <p className="plain">Lyrics are not available for live radio.</p>;
  else if (!track) body = <p className="plain">Load a song to see its lyrics here.</p>;
  else if (!lyrics) body = <p className="plain">No lyrics found for “{track.title}”.{!online && " Looking them up online is switched off in Settings."}</p>;
  else if (!lyrics.synced) body = <div className="sheet" tabIndex={0}>{lyrics.lines.map((l, n) => <p key={n}>{l.text || "\u00a0"}</p>)}</div>;
  else {
    const around = [-2, -1, 0, 1, 2, 3].map((k) => i + k).filter((n) => n >= 0 && n < lyrics.lines.length);
    body = (
      <div className="lines">
        {around.map((n) => {
          const l = lyrics.lines[n];
          return (
            <button key={n} className={cx(n === i && "now", n < i && "past")} aria-current={n === i} title="Click to go to this line"
              onClick={() => send({ type: "seek", deck, to: Math.max(0, l.t) })}>{l.text || "♪"}</button>
          );
        })}
      </div>
    );
  }
  return (
    <section className={cx("karaoke", full && "full")} aria-label="Karaoke" ref={bar}>
      <header>
        <StageTabs />
        {track && <span className={`who d${deck}`}><b>{"AB"[deck]}</b>{track.title}<i>{track.artist}</i></span>}
        <span className="grow" />
        <Transport deck={deck} sync={false} />
        <button className="btn" title="Esc leaves the full screen" onClick={() => { const v = !full; setFull(v); void fullscreen(v); }}>{full ? "Leave full screen" : "Full screen"}</button>
      </header>
      {body}
      <u className="count" />
      {lyrics?.source === "lrclib" && <small>Lyrics: LRCLIB</small>}
    </section>
  );
}
export const leaveKaraoke = () => set({ karaoke: false });
