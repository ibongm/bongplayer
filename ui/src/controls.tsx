import { useEffect, useRef } from "react";
import { live } from "./live";
import { clamp, cx } from "./util";

interface Common {
  label: string; value: number; min: number; max: number; reset: number; tip?: string;
  text?: (v: number) => string; onChange: (v: number) => void;
}

/** Turns drags, the wheel and arrow keys into values. Double click or right click resets. */
function useControl({ value, min, max, reset, onChange }: Common, pixels: number) {
  const from = useRef<{ y: number; v: number } | null>(null);
  const step = (max - min) / 50;
  const put = (v: number) => { const n = clamp(v, min, max); if (n !== value) onChange(n); };
  return {
    onPointerDown: (e: React.PointerEvent<HTMLElement>) => {
      if (e.button !== 0) return;
      e.currentTarget.setPointerCapture(e.pointerId);
      from.current = { y: e.clientY, v: value };
    },
    onPointerMove: (e: React.PointerEvent) => {
      if (!from.current) return;
      const k = e.shiftKey ? 0.2 : 1;
      let v = from.current.v + ((from.current.y - e.clientY) / pixels) * (max - min) * k;
      // The middle is a little sticky, so neutral is easy to find.
      if (reset > min && reset < max && Math.abs(v - reset) < (max - min) * 0.018) v = reset;
      put(v);
    },
    onPointerUp: () => { from.current = null; },
    onLostPointerCapture: () => { from.current = null; },
    onDoubleClick: () => onChange(reset),
    onContextMenu: (e: React.MouseEvent) => { e.preventDefault(); onChange(reset); },
    onWheel: (e: React.WheelEvent) => put(value - Math.sign(e.deltaY) * step),
    onKeyDown: (e: React.KeyboardEvent) => {
      const by = { ArrowUp: step, ArrowRight: step, ArrowDown: -step, ArrowLeft: -step }[e.key];
      if (by) put(value + by);
      else if (e.key === "Home") onChange(reset);
      else return;
      e.preventDefault();
      e.stopPropagation();
    },
    role: "slider",
    tabIndex: 0,
    "aria-valuemin": min,
    "aria-valuemax": max,
    "aria-valuenow": value,
  };
}

export function Knob(p: Common & { tone?: string; dead?: boolean }) {
  const at = (p.value - p.min) / (p.max - p.min);
  const zero = (p.reset - p.min) / (p.max - p.min);
  const text = p.text?.(p.value) ?? "";
  const [a, b] = [Math.min(at, zero), Math.max(at, zero)];
  return (
    <div className={cx("knob", p.dead && "dead")} {...useControl(p, 150)} aria-label={p.label} aria-valuetext={text}
      title={`${p.tip ?? p.label}${text ? `: ${text}` : ""}\nDrag up or down. Double-click to reset.`}
      style={{ "--from": `${a * 270}deg`, "--to": `${b * 270}deg`, "--turn": `${at * 270 - 135}deg`, "--tone": p.tone } as React.CSSProperties}>
      <span className="cap" /><em>{p.label}</em>
    </div>
  );
}

export function Fader(p: Common & { className?: string; children?: React.ReactNode }) {
  const ref = useRef<HTMLDivElement>(null);
  const at = (p.value - p.min) / (p.max - p.min);
  const text = p.text?.(p.value) ?? "";
  const c = useControl(p, Math.max(60, (ref.current?.clientHeight ?? 160) - 26));
  return (
    <div ref={ref} className={cx("fader", p.className)} {...c} aria-label={p.label} aria-orientation="vertical" aria-valuetext={text}
      title={`${p.tip ?? p.label}: ${text}\nDrag. Double-click to reset.`} style={{ "--at": at } as React.CSSProperties}>
      {p.children}<i className="slot" /><span className="handle" />
    </div>
  );
}

/** The crossfader also moves by itself while Automix mixes, so it always follows `read`. */
export function Crossfader({ read, onChange }: { read: () => number; onChange: (v: number) => void }) {
  const ref = useRef<HTMLDivElement>(null);
  const drag = useRef<number | null>(null);
  useEffect(() => live.frame(() => {
    const el = ref.current;
    const v = read().toFixed(3);
    if (el && el.dataset.v !== v) {
      el.dataset.v = v;
      el.style.setProperty("--at", v);
      el.setAttribute("aria-valuenow", v);
    }
  }), [read]);
  const put = (v: number) => onChange(Math.abs(v - 0.5) < 0.015 ? 0.5 : clamp(v, 0, 1));
  const at = (e: React.PointerEvent) => {
    const b = e.currentTarget.getBoundingClientRect();
    return { x: (e.clientX - b.left - 40) / (b.width - 80), w: b.width - 80 };
  };
  return (
    <div className="xfader" ref={ref} role="slider" tabIndex={0} aria-label="Crossfader" aria-valuemin={0} aria-valuemax={1}
      title={"Crossfader: A on the left, B on the right.\nDouble-click for the middle."}
      onPointerDown={(e) => {
        if (e.button !== 0) return;
        const { x, w } = at(e);
        e.currentTarget.setPointerCapture(e.pointerId);
        // On the handle: hold it where it was grabbed. Beside it: jump there.
        const on = Math.abs(x - read()) * w < 26;
        drag.current = on ? x - read() : 0;
        if (!on) put(x);
      }}
      onPointerMove={(e) => { if (drag.current !== null) put(at(e).x - drag.current); }}
      onLostPointerCapture={() => { drag.current = null; }}
      onDoubleClick={() => onChange(0.5)}
      onContextMenu={(e) => { e.preventDefault(); onChange(0.5); }}
      onWheel={(e) => put(read() + Math.sign(e.deltaY) * 0.05)}
      onKeyDown={(e) => {
        if (e.key === "ArrowLeft") put(read() - 0.05);
        else if (e.key === "ArrowRight") put(read() + 0.05);
        else return;
        e.preventDefault();
      }}>
      <b className="a">A</b><i className="slot" /><span className="handle" /><b className="b">B</b>
    </div>
  );
}
