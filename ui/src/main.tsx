import "@fontsource-variable/sofia-sans";
import "@fontsource-variable/sofia-sans-extra-condensed";
import { Component, useEffect, useState, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { fullscreen } from "./api";
import { DeckPanel, MiniDeck } from "./deck";
import { DragLayer } from "./drag";
import { Automix, Header, RadioStrip, Sampler, Toasts } from "./extras";
import { Karaoke } from "./karaoke";
import { installKeys } from "./keys";
import { LibraryPanel } from "./library";
import { MenuLayer, QuestionLayer } from "./menu";
import { Cross, Mixer, StageTabs } from "./mixer";
import { Settings } from "./settings";
import { start, use } from "./store";
import "./style.css";
import { Scroll } from "./waves";

function Stage() {
  const layout = use((s) => s.layout);
  const karaoke = use((s) => s.karaoke);
  const [full, setFull] = useState(false);
  useEffect(() => {
    const esc = (e: KeyboardEvent) => { if (e.key === "Escape" && full) { setFull(false); void fullscreen(false); } };
    window.addEventListener("keydown", esc);
    return () => window.removeEventListener("keydown", esc);
  }, [full]);
  useEffect(() => { if (!karaoke && full) { setFull(false); void fullscreen(false); } }, [karaoke, full]);
  return (
    <main className={`${layout}${karaoke ? " sing" : ""}`}>
      <section className="waves" aria-label="Waveforms"><Scroll deck={0} /><Scroll deck={1} /></section>
      {karaoke ? <Karaoke full={full} setFull={setFull} />
        : layout === "library" ? <section className="hud"><MiniDeck deck={0} /><div className="between"><StageTabs /><Cross /></div><MiniDeck deck={1} /></section>
        : <section className="console"><DeckPanel deck={0} /><Mixer /><DeckPanel deck={1} /></section>}
      <Sampler />
      <section className="bottom"><LibraryPanel /><Automix /></section>
    </main>
  );
}

function App() {
  const ready = use((s) => s.state !== null);
  if (!ready) return <div className="boot">Starting BongPlayer…</div>;
  return <><Header /><RadioStrip /><Stage /><Settings /><MenuLayer /><QuestionLayer /><DragLayer /><Toasts /></>;
}

/** If a part of the screen fails, the music goes on; this offers to draw the screen again. */
class Guard extends Component<{ children: ReactNode }, { error: string | null }> {
  state = { error: null as string | null };
  static getDerivedStateFromError(e: unknown) { return { error: String(e) }; }
  render() {
    if (this.state.error === null) return this.props.children;
    return <div className="boot"><p>The screen had a problem. The music keeps playing.</p><button className="btn on" onClick={() => location.reload()}>Draw the screen again</button><small>{this.state.error}</small></div>;
  }
}

installKeys();
void start();
createRoot(document.getElementById("root") as HTMLElement).render(<Guard><App /></Guard>);
