export type D = 0 | 1;

export interface Track {
  path: string; title: string; artist: string; album: string; seconds: number;
  bpm: number; key: string; firstBeat: number; start: number; end: number;
  analysed: boolean; problem: string;
}
export interface Deck {
  track: Track | null; loading: string | null; error: string | null; auto: boolean;
  pitch: number; range: number; keyLock: boolean; synced: boolean;
  trim: number; volume: number; eq: number[]; kill: boolean[]; filter: number; pfl: boolean;
  cues: (number | null)[]; loop: [number, number] | null; loopOn: boolean; loopIn: number | null;
}
export type MixStyle = "smooth" | "bassSwap" | "cut" | "echoOut";
export type OutMode = "single" | "split" | "fourChannel" | "twoCards";
export interface OutputSettings { mode: OutMode; master: string | null; cue: string | null }
export interface Slot { path: string | null; name: string; gain: number; error: string | null }
export interface Station { name: string; url: string }
export interface State {
  decks: [Deck, Deck];
  master: number; cueMix: number; cueLevel: number; samplerVolume: number; radioVolume: number;
  duck: boolean; sampler: Slot[];
  automix: { on: boolean; status: string; next: D | null; style: MixStyle; fade: number; sync: boolean; repeat: boolean };
  radio: { on: boolean; url: string; station: string; title: string; status: string; message: string };
  stations: Station[];
  output: {
    settings: OutputSettings; cards: { id: string; name: string; isDefault: boolean }[];
    master: string | null; cue: string | null; rate: number; problem: string | null;
  };
  shiftLock: boolean; lyricsOnline: boolean; controller: { on: boolean; name: string | null };
  scanning: [number, number] | null; analysing: number;
  ui: Record<string, unknown>;
}
export interface QueueItem { id: number; path: string }
export interface CrateInfo { id: number; name: string; count: number }
export interface Library { tracks: Map<string, Track>; folders: string[]; crates: CrateInfo[] }
export interface Lyrics { lines: { t: number; text: string }[]; synced: boolean; source: string }
/** [position, speed, playing, level, stalled, cue point] per deck. */
export type FastDeck = [number, number, number, number, number, number];
export interface Fast { d: [FastDeck, FastDeck]; m: [number, number]; lim: number; xf: number; smp: number; mix: number }
