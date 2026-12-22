import { useEffect, useLayoutEffect, useRef, useState } from "react";

export type Item = { label: string; hint?: string; danger?: boolean; off?: boolean; run?: () => void; sub?: Item[] } | "line";
let show: (m: { x: number; y: number; items: Item[] } | null) => void = () => {};
export function menu(e: { clientX: number; clientY: number; preventDefault: () => void }, items: Item[]) {
  e.preventDefault();
  show({ x: e.clientX, y: e.clientY, items });
}

function List({ x, y, items, close, left }: { x: number; y: number; items: Item[]; close: () => void; left?: number }) {
  const ref = useRef<HTMLUListElement>(null);
  const [at, setAt] = useState({ x, y });
  const [open, setOpen] = useState<{ i: number; x: number; y: number; left: number } | null>(null);
  useLayoutEffect(() => {
    const b = ref.current?.getBoundingClientRect();
    if (!b) return;
    const over = x + b.width > innerWidth - 4;
    setAt({ x: over ? Math.max(4, (left ?? x) - b.width) : x, y: Math.max(4, Math.min(y, innerHeight - b.height - 4)) });
    ref.current?.querySelector<HTMLElement>("button:not(:disabled)")?.focus({ preventScroll: true });
  }, [x, y, left]);
  const enter = (i: number, el: HTMLElement) => {
    const it = items[i];
    const b = el.getBoundingClientRect();
    setOpen(it !== "line" && it.sub ? { i, x: b.right - 3, y: b.top - 5, left: b.left + 3 } : null);
  };
  const keys = (e: React.KeyboardEvent) => {
    const all = [...(ref.current?.querySelectorAll<HTMLElement>(":scope > li > button:not(:disabled)") ?? [])];
    const i = all.indexOf(document.activeElement as HTMLElement);
    if (e.key === "ArrowDown") all[(i + 1) % all.length]?.focus();
    else if (e.key === "ArrowUp") all[(i - 1 + all.length) % all.length]?.focus();
    else if (e.key === "ArrowRight") { const el = all[i]; if (el) enter(Number(el.dataset.i), el); }
    else return;
    e.preventDefault();
    e.stopPropagation();
  };
  const sub = open && items[open.i];
  return (
    <>
      <ul className="menu" role="menu" ref={ref} style={{ left: at.x, top: at.y }} onKeyDown={keys}>
        {items.map((it, i) => it === "line" ? <li key={i} className="line" /> : (
          <li key={i}>
            <button role="menuitem" data-i={i} disabled={it.off} className={it.danger ? "danger" : ""}
              onPointerEnter={(e) => enter(i, e.currentTarget)}
              onClick={(e) => { if (it.sub) enter(i, e.currentTarget); else { close(); it.run?.(); } }}>
              <span>{it.label}</span><i>{it.sub ? "▸" : it.hint}</i>
            </button>
          </li>
        ))}
      </ul>
      {open && sub && sub !== "line" && sub.sub && <List x={open.x} y={open.y} left={open.left} items={sub.sub} close={close} />}
    </>
  );
}

export function MenuLayer() {
  const [m, setM] = useState<{ x: number; y: number; items: Item[] } | null>(null);
  useEffect(() => {
    show = setM;
    const close = (e: Event) => { if (!(e.target instanceof Element && e.target.closest(".menu"))) setM(null); };
    const esc = (e: KeyboardEvent) => { if (e.key === "Escape") setM(null); };
    window.addEventListener("pointerdown", close, true);
    window.addEventListener("blur", close);
    window.addEventListener("wheel", close, true);
    window.addEventListener("keydown", esc);
    return () => {
      window.removeEventListener("pointerdown", close, true);
      window.removeEventListener("blur", close);
      window.removeEventListener("wheel", close, true);
      window.removeEventListener("keydown", esc);
    };
  }, []);
  return m && <List key={`${m.x},${m.y}`} {...m} close={() => setM(null)} />;
}

// ---- a small question -----------------------------------------------------------------------

interface Q { title: string; fields: { label: string; value: string; placeholder?: string }[]; ok: string; done: (v: string[]) => void }
let showQ: (q: Q | null) => void = () => {};
export const question = (q: Q) => showQ(q);

export function QuestionLayer() {
  const [q, setQ] = useState<Q | null>(null);
  useEffect(() => { showQ = setQ; }, []);
  if (!q) return null;
  const close = () => setQ(null);
  return (
    <div className="veil" onPointerDown={(e) => { if (e.target === e.currentTarget) close(); }}>
      <form className="card question" role="dialog" aria-label={q.title} onKeyDown={(e) => { if (e.key === "Escape") close(); }}
        onSubmit={(e) => {
          e.preventDefault();
          const v = new FormData(e.currentTarget).getAll("f").map(String);
          close();
          q.done(v);
        }}>
        <h2>{q.title}</h2>
        {q.fields.map((f, i) => (
          <label key={f.label}>{f.label}<input name="f" defaultValue={f.value} placeholder={f.placeholder} autoFocus={i === 0} spellCheck={false} onFocus={(e) => e.target.select()} /></label>
        ))}
        <footer><button type="button" className="btn" onClick={close}>Cancel</button><button className="btn on">{q.ok}</button></footer>
      </form>
    </div>
  );
}
