import { useEffect, useMemo, useRef, useState } from "react";
import { ask, pickFile, pickFolder, send } from "./api";
import { beginDrag, loadTo } from "./drag";
import { live } from "./live";
import { menu, question, type Item } from "./menu";
import { get, open, set, toast, uiEvents, use, useState$, type View } from "./store";
import type { CrateInfo, D, Track } from "./types";
import { cx, inside, matches, name, select, sorter, time, type SortKey } from "./util";

const ROW = 28;
const same = (a: View, b: View) => JSON.stringify(a) === JSON.stringify(b);

function newCrate(paths: string[] = []) {
  question({
    title: "New crate", ok: "Create", fields: [{ label: "Name", value: "", placeholder: "Friday night" }],
    done: ([n]) => void ask<number>({ type: "crateCreate", name: n }).then(async (id) => {
      if (id === null) return;
      if (paths.length > 0) await ask({ type: "crateAdd", id, paths });
      open({ kind: "crate", id });
    }),
  });
}
async function addFolder() { const p = await pickFolder(); if (p) await ask({ type: "addFolder", path: p }); }
async function importList() { const p = await pickFile("Playlist", ["m3u", "m3u8"]); if (p) await ask({ type: "importPlaylist", path: p }); }
async function crateTo(c: CrateInfo, how: "queue") {
  const paths = await ask<string[]>({ type: "crate", id: c.id });
  if (paths && how === "queue") {
    const n = await ask<number>({ type: "queueAdd", paths, at: null });
    if (n) toast("good", `${n} tracks added to Automix`);
  }
}

function Side() {
  const lib = use((s) => s.library);
  const view = use((s) => s.view);
  const scan = useState$((s) => s.scanning);
  const left = useState$((s) => s.analysing);
  const Row = ({ v, label, count, drop, items }: { v: View; label: string; count?: number; drop?: string; items?: Item[] }) => (
    <button className={cx("place", same(v, view) && "sel")} data-drop={drop} onClick={() => open(v)} onContextMenu={(e) => { if (items) menu(e, items); }}
      onKeyDown={(e) => { if (e.key === "ContextMenu" && items) { const b = e.currentTarget.getBoundingClientRect(); menu({ clientX: b.left + 20, clientY: b.bottom, preventDefault: () => e.preventDefault() }, items); } }}>
      <span>{label}</span>{count !== undefined && <i>{count}</i>}
    </button>
  );
  return (
    <aside aria-label="Places">
      <Row v={{ kind: "all" }} label="All tracks" count={lib.tracks.size} drop="library" />
      <Row v={{ kind: "radio" }} label="Radio" />
      <h3>Crates<button title="New crate" aria-label="New crate" onClick={() => newCrate()}>+</button></h3>
      {lib.crates.map((c) => (
        <Row key={c.id} v={{ kind: "crate", id: c.id }} label={c.name} count={c.count} drop={`crate:${c.id}`} items={[
          { label: "Add to Automix", off: c.count === 0, run: () => void crateTo(c, "queue") },
          { label: "Rename…", run: () => question({ title: "Rename crate", ok: "Rename", fields: [{ label: "Name", value: c.name }], done: ([n]) => void ask({ type: "crateRename", id: c.id, name: n }) }) },
          "line",
          { label: "Delete crate", danger: true, hint: get().state?.shiftLock ? "Shift" : "", run: () => void ask({ type: "crateDelete", id: c.id, force: get().shift }) },
        ]} />
      ))}
      <button className="place add" onClick={() => void importList()}>Import a playlist (M3U)…</button>
      <h3>Folders<button title="Add a music folder" aria-label="Add a music folder" onClick={() => void addFolder()}>+</button></h3>
      {lib.folders.map((f) => (
        <Row key={f} v={{ kind: "folder", path: f }} label={name(f)} items={[
          { label: "Look for new files", run: () => void ask({ type: "rescan" }) }, "line",
          { label: "Remove from the library", hint: "files stay", danger: true, run: () => void ask({ type: "removeFolder", path: f }) },
        ]} />
      ))}
      {lib.folders.length === 0 && <button className="place add" onClick={() => void addFolder()}>Add a music folder…</button>}
      <p className="busy" role="status">{scan ? (scan[1] ? `Reading files: ${scan[0]} of ${scan[1]}` : "Looking for files…") : left > 0 ? `Finding BPM and key: ${left} left` : ""}</p>
    </aside>
  );
}

const COLS: [SortKey, string][] = [["title", "Title"], ["artist", "Artist"], ["bpm", "BPM"], ["key", "Key"], ["seconds", "Time"]];

export function freeDeck(): D {
  const s = get().state;
  if (live.playing(0) && !live.playing(1)) return 1;
  if (live.playing(1) && !live.playing(0)) return 0;
  return s?.decks[0].track && !s.decks[1].track ? 1 : 0;
}

function Table() {
  const view = use((s) => s.view);
  const lib = use((s) => s.library);
  const crate = use((s) => s.crate);
  const on = [useState$((s) => s.decks[0].track?.path), useState$((s) => s.decks[1].track?.path)];
  const [find, setFind] = useState("");
  const [sort, setSort] = useState<{ key: SortKey; down: boolean } | null>({ key: "artist", down: false });
  const [sel, setSel] = useState<Set<string>>(new Set());
  const anchor = useRef<string | null>(null);
  const cursor = useRef<string | null>(null);
  const box = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const [scroll, setScroll] = useState({ top: 0, h: 400 });

  useEffect(() => { setSort(view.kind === "crate" ? null : { key: "artist", down: false }); setSel(new Set()); setFind(""); anchor.current = null; if (box.current) box.current.scrollTop = 0; }, [view]);

  const rows = useMemo(() => {
    let list: Track[];
    if (view.kind === "crate") list = (crate?.id === view.id ? crate.paths : []).flatMap((p) => lib.tracks.get(p) ?? []);
    else {
      list = [...lib.tracks.values()];
      if (view.kind === "folder") list = list.filter((t) => inside(t.path, view.path));
    }
    if (find.trim()) list = list.filter((t) => matches(t, find));
    return sort ? list.sort(sorter(sort.key, sort.down)) : list;
  }, [view, lib, crate, find, sort]);
  const paths = useMemo(() => rows.map((r) => r.path), [rows]);

  useEffect(() => {
    const el = box.current;
    if (!el) return;
    const o = new ResizeObserver(() => setScroll((s) => ({ ...s, h: el.clientHeight })));
    o.observe(el);
    return () => o.disconnect();
  }, []);

  const go = (i: number, shift = false) => {
    const p = paths[Math.max(0, Math.min(paths.length - 1, i))];
    if (!p) return;
    const r = select(paths, sel, anchor.current, p, false, shift);
    anchor.current = r.anchor;
    cursor.current = p;
    setSel(r.sel);
    const y = paths.indexOf(p) * ROW;
    const el = box.current;
    if (el) { if (y < el.scrollTop) el.scrollTop = y; else if (y + ROW > el.scrollTop + el.clientHeight) el.scrollTop = y + ROW - el.clientHeight; }
  };
  const at = () => (cursor.current ? paths.indexOf(cursor.current) : -1);

  // The controller's browse knob and LOAD buttons, and Ctrl+F.
  useEffect(() => {
    const browse = (e: Event) => go(at() + (e as CustomEvent<{ steps: number }>).detail.steps);
    const load = (e: Event) => {
      const { deck, force } = (e as CustomEvent<{ deck: D; force: boolean }>).detail;
      const p = cursor.current && sel.has(cursor.current) ? cursor.current : paths[0];
      if (p) loadTo(deck, p, force); else toast("warn", "Select a track first");
    };
    const focus = () => { input.current?.focus(); input.current?.select(); };
    uiEvents.addEventListener("browse", browse);
    uiEvents.addEventListener("loadSelected", load);
    uiEvents.addEventListener("find", focus);
    return () => { uiEvents.removeEventListener("browse", browse); uiEvents.removeEventListener("loadSelected", load); uiEvents.removeEventListener("find", focus); };
  });

  const chosen = () => paths.filter((p) => sel.has(p));
  const queue = async (list: string[], next = false) => {
    const n = await ask<number>({ type: "queueAdd", paths: list, at: next ? 0 : null });
    if (n) toast("good", `${n} ${n === 1 ? "track" : "tracks"} added to Automix`);
  };
  const context = (e: React.MouseEvent, t: Track) => {
    let list = chosen();
    if (!sel.has(t.path)) { list = [t.path]; setSel(new Set(list)); anchor.current = cursor.current = t.path; }
    const many = list.length > 1 ? ` (${list.length})` : "";
    menu(e, [
      { label: "Load on deck A", hint: "Ctrl+1", off: list.length > 1, run: () => loadTo(0, t.path) },
      { label: "Load on deck B", hint: "Ctrl+2", off: list.length > 1, run: () => loadTo(1, t.path) },
      "line",
      { label: `Add to Automix${many}`, hint: "Ctrl+Q", run: () => void queue(list) },
      { label: `Play next in Automix${many}`, run: () => void queue(list, true) },
      { label: `Add to crate${many}`, sub: [...lib.crates.map((c) => ({ label: c.name, run: () => void ask<number>({ type: "crateAdd", id: c.id, paths: list }).then((n) => { if (n !== null) toast("good", n ? `Added to ${c.name}` : `Already in ${c.name}`); }) })), ...(lib.crates.length ? ["line" as const] : []), { label: "New crate…", run: () => newCrate(list) }] },
      ...(view.kind === "crate" ? ["line" as const, { label: `Remove from this crate${many}`, hint: "Del", danger: true, run: () => void ask({ type: "crateRemove", id: view.id, paths: list }) }] : []),
    ]);
  };

  const first = Math.max(0, Math.floor(scroll.top / ROW) - 6);
  const shown = rows.slice(first, first + Math.ceil(scroll.h / ROW) + 12);
  const title = view.kind === "all" ? "All tracks" : view.kind === "folder" ? name(view.path) : view.kind === "crate" ? lib.crates.find((c) => c.id === view.id)?.name : "";
  return (
    <div className="table" data-drop={view.kind === "crate" ? `crate:${view.id}` : "library"}>
      <div className="bar">
        <h2>{title}</h2>
        <input ref={input} type="search" placeholder="Search title, artist, album or key (Ctrl+F)" aria-label="Search" value={find} spellCheck={false}
          onChange={(e) => { setFind(e.target.value); if (box.current) box.current.scrollTop = 0; }}
          onKeyDown={(e) => { if (e.key === "ArrowDown" || e.key === "Enter") { e.preventDefault(); box.current?.focus(); go(0); } if (e.key === "Escape") { setFind(""); box.current?.focus(); } }} />
        <span className="count">{sel.size > 1 ? `${sel.size} selected of ` : ""}{rows.length} {rows.length === 1 ? "track" : "tracks"}</span>
      </div>
      <div className="cols" role="row">
        {COLS.map(([k, l]) => (
          <button key={k} role="columnheader" className={k} aria-sort={sort?.key === k ? (sort.down ? "descending" : "ascending") : "none"}
            onClick={() => setSort(sort?.key === k ? (sort.down && view.kind === "crate" ? null : { key: k, down: !sort.down }) : { key: k, down: false })}>{l}{sort?.key === k && <i>{sort.down ? "▾" : "▴"}</i>}</button>
        ))}
        <span />
      </div>
      <div className="rows" ref={box} tabIndex={0} role="grid" aria-label={title} aria-rowcount={rows.length} aria-multiselectable
        onScroll={(e) => setScroll({ top: e.currentTarget.scrollTop, h: e.currentTarget.clientHeight })}
        onKeyDown={(e) => {
          const k = e.key;
          const c = cursor.current;
          const page = Math.floor(scroll.h / ROW) - 1;
          if (k === "ArrowDown") go(at() + 1, e.shiftKey);
          else if (k === "ArrowUp") go(at() - 1, e.shiftKey);
          else if (k === "PageDown") go(at() + page, e.shiftKey);
          else if (k === "PageUp") go(at() - page, e.shiftKey);
          else if (k === "Home") go(0, e.shiftKey);
          else if (k === "End") go(rows.length - 1, e.shiftKey);
          else if (k === "Enter" && c) loadTo(freeDeck(), c);
          else if (e.ctrlKey && k.toLowerCase() === "a") setSel(new Set(paths));
          else if (e.ctrlKey && k.toLowerCase() === "q" && sel.size) void queue(chosen());
          else if (e.ctrlKey && (k === "1" || k === "2") && c) loadTo((Number(k) - 1) as D, c);
          else if (k === "Delete" && view.kind === "crate" && sel.size) void ask({ type: "crateRemove", id: view.id, paths: chosen() });
          else return;
          e.preventDefault();
          e.stopPropagation();
        }}>
        <div style={{ height: rows.length * ROW }}>
          {shown.map((t, i) => (
            <div key={t.path} role="row" aria-selected={sel.has(t.path)} style={{ top: (first + i) * ROW }}
              className={cx("tr", sel.has(t.path) && "sel", t.problem && "broken", on[0] === t.path && "onA", on[1] === t.path && "onB")}
              title={t.problem ? `${t.problem}\n${t.path}` : undefined}
              onPointerDown={(e) => {
                if (e.button !== 0) return;
                const keep = sel.has(t.path) && !e.ctrlKey && !e.shiftKey;
                let now = sel;
                if (!keep) {
                  const r = select(paths, sel, anchor.current, t.path, e.ctrlKey, e.shiftKey);
                  anchor.current = r.anchor;
                  now = r.sel;
                  setSel(r.sel);
                }
                cursor.current = t.path;
                const list = now.has(t.path) ? paths.filter((p) => now.has(p)) : [t.path];
                beginDrag(e, () => list, () => (list.length > 1 ? `${list.length} tracks` : t.title));
              }}
              onClick={(e) => { if (!e.ctrlKey && !e.shiftKey && sel.size > 1) { setSel(new Set([t.path])); anchor.current = t.path; } }}
              onDoubleClick={() => loadTo(freeDeck(), t.path)}
              onContextMenu={(e) => context(e, t)}>
              <span className="title">{t.title}</span>
              <span className="artist">{t.artist}</span>
              <span className="bpm">{t.bpm > 0 ? t.bpm.toFixed(1) : t.analysed || t.problem ? "–" : "…"}</span>
              <span className="key">{t.key}</span>
              <span className="seconds">{t.seconds > 0 ? time(t.seconds) : ""}</span>
              <span className="quick" onPointerDown={(e) => e.stopPropagation()} onDoubleClick={(e) => e.stopPropagation()}>
                <button className="a" tabIndex={-1} title="Load on deck A" onClick={() => loadTo(0, t.path)}>A</button>
                <button className="b" tabIndex={-1} title="Load on deck B" onClick={() => loadTo(1, t.path)}>B</button>
                <button tabIndex={-1} title="Add to Automix" onClick={() => void queue([t.path])}>+</button>
              </span>
            </div>
          ))}
        </div>
        {rows.length === 0 && (
          <div className="nothing">
            {find ? <p>Nothing matches “{find}”.</p>
              : view.kind === "crate" ? <p>This crate is empty. Drag tracks onto it.</p>
              : <><p>Your library is empty.</p><button className="btn on" onClick={() => void addFolder()}>Add a music folder</button><p>or drop files here from Windows Explorer</p></>}
          </div>
        )}
      </div>
    </div>
  );
}

function Radio() {
  const list = useState$((s) => s.stations);
  const r = useState$((s) => s.radio);
  const edit = (st?: { name: string; url: string }) => question({
    title: st ? "Edit station" : "New station", ok: "Save",
    fields: [{ label: "Name", value: st?.name ?? "" }, { label: "Stream address", value: st?.url ?? "", placeholder: "http://…/listen.pls or …/radio.mp3" }],
    done: ([n, url]) => void ask({ type: "stationSave", name: n, url, old: st?.url ?? null }),
  });
  return (
    <div className="table radio">
      <div className="bar"><h2>Radio</h2><span className="grow" /><button className="btn" onClick={() => edit()}>Add a station…</button></div>
      <div className="stations">
        {list.map((s) => {
          const on = r.on && r.url === s.url;
          return (
            <div key={s.url} className={cx("station", on && "on")} onContextMenu={(e) => menu(e, [{ label: "Edit…", run: () => edit(s) }, { label: "Delete", danger: true, run: () => send({ type: "stationDelete", url: s.url }) }])}>
              <button className="btn" onClick={() => send(on ? { type: "radioStop" } : { type: "radioPlay", url: s.url, name: s.name })}>{on ? "Stop" : "Play"}</button>
              <strong>{s.name}</strong>
              <span>{on ? (r.status === "playing" ? r.title || "On air" : r.message || "Connecting…") : s.url}</span>
              <button className="link" onClick={() => edit(s)}>Edit</button>
            </div>
          );
        })}
        {list.length === 0 && <p className="nothing">No stations saved yet.</p>}
        <p className="note">Radio plays beside the decks. If Automix is running it waits, and goes on when the radio stops or falls silent.</p>
      </div>
    </div>
  );
}

export function LibraryPanel() {
  const radio = use((s) => s.view.kind === "radio");
  return <><Side />{radio ? <Radio /> : <Table />}</>;
}
export const showSettings = () => set({ settings: true });
