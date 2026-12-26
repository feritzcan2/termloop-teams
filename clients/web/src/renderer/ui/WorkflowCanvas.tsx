import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from "react";

type Box = { x: number; y: number; width: number; height: number };
type Overview = { width: number; height: number; nodes: (Box & { tone: string })[] };
const clamp = (scale: number) => Math.min(2, Math.max(.1, scale));

export function WorkflowCanvas({ children, onAdd }: { children: ReactNode; onAdd: (() => void) | null }) {
  const view = useRef<HTMLDivElement>(null);
  const scene = useRef<HTMLDivElement>(null);
  const [zoom, setZoom] = useState(1);
  const [map, setMap] = useState<Overview | null>(null);
  const [frame, setFrame] = useState<Box | null>(null);
  const [showMap, setShowMap] = useState(true);
  const [tight, setTight] = useState(false);
  const [space, setSpace] = useState(false);
  const drag = useRef<{ x: number; y: number } | null>(null);
  const anchor = useRef<{ x: number; y: number } | null>(null);

  useLayoutEffect(() => {
    const el = view.current!;
    const content = scene.current!;
    if (anchor.current) {
      el.scrollLeft = anchor.current.x * zoom - el.clientWidth / 2;
      el.scrollTop = anchor.current.y * zoom - el.clientHeight / 2;
      anchor.current = null;
    }
    const measure = () => {
      const area = content.getBoundingClientRect();
      if (!area.width || !area.height) return;
      const nodes = [...content.querySelectorAll(".line-card, .line-event")].flatMap(node => {
        const box = node.getBoundingClientRect();
        if (!box.width) return [];
        const tone = node.matches(".asks, :has(.says-error, .says-no)") ? "error"
          : node.matches(".live, :has(.says-run)") ? "running"
          : node.matches(":has(.says-ask)") ? "waiting" : node.matches(":has(.says-yes)") ? "passed" : "";
        return [{ x: box.left - area.left, y: box.top - area.top, width: box.width, height: box.height, tone }];
      });
      setMap({ width: area.width, height: area.height, nodes });
      locate();
    };
    const locate = () => setFrame({ x: el.scrollLeft, y: el.scrollTop, width: el.clientWidth, height: el.clientHeight });
    measure();
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(measure);
    observer?.observe(content);
    observer?.observe(el);
    const mutations = new MutationObserver(measure);
    mutations.observe(content, { subtree: true, attributes: true, attributeFilter: ["open", "class", "hidden"], childList: true });
    el.addEventListener("scroll", locate);
    return () => { observer?.disconnect(); mutations.disconnect(); el.removeEventListener("scroll", locate); };
  }, [zoom]);

  useEffect(() => {
    const reset = () => { drag.current = null; setSpace(false); };
    const down = (e: KeyboardEvent) => {
      if (e.code !== "Space" || e.defaultPrevented || e.target instanceof Element && e.target.closest("button, input, textarea, select, summary, [contenteditable], [role=button]")) return;
      if (!view.current?.matches(":hover, :focus-within")) return;
      e.preventDefault();
      setSpace(true);
    };
    const up = (e: KeyboardEvent) => { if (e.code === "Space") reset(); };
    window.addEventListener("keydown", down);
    window.addEventListener("keyup", up);
    window.addEventListener("blur", reset);
    return () => {
      window.removeEventListener("keydown", down);
      window.removeEventListener("keyup", up);
      window.removeEventListener("blur", reset);
    };
  }, []);

  function resize(value: number) {
    const el = view.current!;
    if (clamp(value) === zoom) return;
    anchor.current = { x: (el.scrollLeft + el.clientWidth / 2) / zoom, y: (el.scrollTop + el.clientHeight / 2) / zoom };
    setZoom(clamp(value));
  }
  function fit() {
    const el = view.current!;
    const box = scene.current!.getBoundingClientRect();
    if (!box.width || !box.height || !el.clientWidth || !el.clientHeight) return;
    anchor.current = null;
    setZoom(clamp(Math.min(1, el.clientWidth * zoom / box.width, (el.clientHeight - 52) * zoom / box.height)));
    el.scrollTop = el.scrollLeft = 0;
  }
  return <div className="workflow-board">
    <div className="workflow-lines" ref={view} tabIndex={0} aria-label="Workflow canvas" data-pan={space}
      onDoubleClick={e => {
        if (!(e.target as Element).closest("a, button, summary, article, .line-event, .line-exit, .lines-head, .workflow-none")) onAdd?.();
      }}
      onPointerDown={e => {
        if (!space || e.button !== 0) return;
        e.preventDefault();
        e.currentTarget.setPointerCapture(e.pointerId);
        drag.current = { x: e.clientX + e.currentTarget.scrollLeft, y: e.clientY + e.currentTarget.scrollTop };
      }}
      onPointerMove={e => {
        if (!drag.current) return;
        e.currentTarget.scrollLeft = drag.current.x - e.clientX;
        e.currentTarget.scrollTop = drag.current.y - e.clientY;
      }}
      onPointerUp={() => { drag.current = null; }} onLostPointerCapture={() => { drag.current = null; }}>
      <div className="workflow-scene" ref={scene} style={{ zoom }} data-tight={tight}>{children}</div>
    </div>
    <div className="canvas-controls">
      {showMap && map && frame && (map.width > frame.width + 1 || map.height > frame.height + 1) ?
        <svg className="canvas-map" aria-label="Workflow overview" viewBox={`0 0 ${map.width} ${map.height}`}
          onPointerDown={e => {
            const matrix = e.currentTarget.getScreenCTM();
            if (!matrix) return;
            const p = new DOMPoint(e.clientX, e.clientY).matrixTransform(matrix.inverse());
            view.current!.scrollLeft = p.x - frame.width / 2;
            view.current!.scrollTop = p.y - frame.height / 2;
          }}>
          {map.nodes.map(({ tone, ...box }, i) => <rect key={i} {...box} rx="6" className={tone} />)}
          <rect {...frame} className="map-frame" vectorEffect="non-scaling-stroke" />
        </svg> : null}
      <div role="group" aria-label="Canvas controls">
        <button type="button" aria-label="Zoom out" disabled={zoom <= .10001} onClick={() => resize(zoom - .1)}>−</button>
        <button type="button" aria-label="Reset zoom" onClick={() => resize(1)}>{Math.round(zoom * 100)}%</button>
        <button type="button" aria-label="Zoom in" disabled={zoom >= 1.99999} onClick={() => resize(zoom + .1)}>+</button>
        <button type="button" title="Fit workflow to screen" onClick={fit}>Fit</button>
        <button type="button" title="Toggle compact automatic spacing" aria-pressed={tight} onClick={() => setTight(!tight)}>Auto layout</button>
        <button type="button" aria-pressed={showMap} onClick={() => setShowMap(!showMap)}>Map</button>
      </div>
    </div>
  </div>;
}
