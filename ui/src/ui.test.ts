import { describe, expect, it } from "vitest";
import { isBrowserKey } from "./keys";
import { follow } from "./live";
import type { Track } from "./types";
import { inside, lineAt, matches, select, sorter, time } from "./util";

const t = (p: Partial<Track>): Track => ({ path: "x", title: "", artist: "", album: "", seconds: 0, bpm: 0, key: "", firstBeat: 0, start: 0, end: 0, analysed: true, problem: "", ...p });

describe("list", () => {
  it("finds Croatian names typed without accents", () => {
    const a = t({ artist: "Đorđe Balašević", title: "Priča o Vasi Ladačkom", path: "C:\\M\\a.mp3" });
    expect(matches(a, "djordje")).toBe(false);
    expect(matches(a, "dorde prica")).toBe(true);
    expect(matches(a, "Đorđe")).toBe(true);
    expect(matches(a, "vasi xyz")).toBe(false);
  });
  it("sorts keys around the Camelot wheel and names the Croatian way", () => {
    const keys = ["10A", "2B", "2A", "", "1B"].map((key) => t({ key }));
    expect(keys.sort(sorter("key", false)).map((k) => k.key)).toEqual(["1B", "2A", "2B", "10A", ""]);
    const names = ["Žaba", "Cvijet", "Čaj", "Zora"].map((title) => t({ title }));
    expect(names.sort(sorter("title", false)).map((k) => k.title)).toEqual(["Cvijet", "Čaj", "Zora", "Žaba"]);
  });
  it("selects like Windows Explorer", () => {
    const l = ["a", "b", "c", "d", "e"];
    let r = select(l, new Set(), null, "b", false, false);
    expect([...r.sel]).toEqual(["b"]);
    r = select(l, r.sel, r.anchor, "d", false, true);
    expect([...r.sel]).toEqual(["b", "c", "d"]);
    r = select(l, r.sel, r.anchor, "c", true, false);
    expect([...r.sel]).toEqual(["b", "d"]);
    r = select(l, new Set(["d"]), "d", "a", false, true);
    expect([...r.sel]).toEqual(["a", "b", "c", "d"]);
  });
  it("knows which files are inside a folder", () => {
    expect(inside("C:\\Music\\a.mp3", "C:\\Music")).toBe(true);
    expect(inside("C:\\Music2\\a.mp3", "C:\\Music")).toBe(false);
    expect(inside("D:\\a.mp3", "D:\\")).toBe(true);
  });
});

describe("time", () => {
  it("is written the usual way", () => {
    expect([time(0), time(65), time(3725), time(-3), time(9.96, true), time(75.25, true)]).toEqual(["0:00", "1:05", "1:02:05", "0:00", "0:09.9", "1:15.2"]);
  });
  it("finds the line being sung", () => {
    const l = [{ t: 2 }, { t: 4 }, { t: 9 }];
    expect([0, 2, 3.9, 4, 100].map((p) => lineAt(l, p))).toEqual([-1, 0, 0, 1, 2]);
    expect(lineAt([], 5)).toBe(-1);
  });
  it("moves smoothly between reports and jumps on a seek", () => {
    let c = { pos: 10, at: 0, speed: 1, on: true };
    c = follow(c, 10.03, 1, true, 25); // expected 10.025
    expect(c.pos).toBeGreaterThan(10.025);
    expect(c.pos).toBeLessThan(10.027);
    c = follow(c, 50, 1, true, 50);
    expect(c.pos).toBe(50);
  });
});

describe("browser keys", () => {
  const k = (key: string, m: Partial<KeyboardEvent> = {}) => isBrowserKey({ key, ctrlKey: false, altKey: false, shiftKey: false, ...m });
  it("cannot reload or leave the program", () => {
    expect([k("F5"), k("r", { ctrlKey: true }), k("ArrowLeft", { altKey: true }), k("BrowserBack"), k("p", { ctrlKey: true })]).toEqual([true, true, true, true, true]);
  });
  it("leaves typing and copying alone", () => {
    expect([k("r"), k("a", { ctrlKey: true }), k("c", { ctrlKey: true }), k("v", { ctrlKey: true }), k("ArrowLeft")]).toEqual([false, false, false, false, false]);
  });
});
