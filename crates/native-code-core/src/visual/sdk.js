(() => {
  "use strict";
  // A native Atomics.wait bypasses JavaScript interrupts. Shared memory and
  // blocking primitives have no purpose in a synchronous visual program.
  for (const name of ["Atomics", "SharedArrayBuffer"]) {
    Object.defineProperty(globalThis, name, {value: undefined, writable: false, configurable: false});
  }
  // Keep the bridge private: a program can only return component data and
  // register callbacks; it cannot call or replace the host's dispatch entrypoint.
  const stringify = JSON.stringify.bind(JSON);
  const parse = JSON.parse.bind(JSON);
  const FunctionBody = Function;
  const handlers = new Map();
  let generation = 0;
  let renderView;
  const assert = (condition, message) => { if (!condition) throw new Error(message); };
  const options = (value, allowed) => {
    if (value === undefined) return {};
    assert(value && typeof value === "object" && !Array.isArray(value), "Options must be an object");
    for (const key of Object.keys(value)) assert(allowed.includes(key), `Unsupported style or option: ${key}`);
    return value;
  };
  const text = (value) => {
    assert(typeof value === "string" || typeof value === "number", "Text must be a string or number");
    return String(value);
  };
  const register = (fn, accepts, disabled = false) => {
    assert(typeof fn === "function", "Interactive controls require a function handler");
    assert(handlers.size < 512, "Too many visual handlers");
    const id = `${generation}:${handlers.size}`;
    handlers.set(id, { fn, accepts, disabled });
    return id;
  };
  const children = value => {
    assert(Array.isArray(value), "Layout children must be an array");
    assert(value.length <= 512, "Too many layout children");
    return value;
  };
  const layout = (kind, nodes, o) => {
    o = options(o, kind === "grid" ? ["gap", "columns"] : ["gap"]);
    return {kind, children: children(nodes), gap: o.gap ?? 12,
      ...(kind === "grid" ? {columns: o.columns ?? 2} : {})};
  };
  const color = o => o.color ?? "accent";
  const api = {
    state(initial) {
      assert(initial && typeof initial === "object" && !Array.isArray(initial), "State must be an object");
      return initial;
    },
    column: (nodes, o) => layout("column", nodes, o),
    row: (nodes, o) => layout("row", nodes, o),
    grid: (nodes, o) => layout("grid", nodes, o),
    card: (nodes, o) => layout("card", nodes, o),
    text(value, o) {
      o = options(o, ["size", "color"]);
      return {kind: "text", text: text(value), size: o.size ?? "body", color: o.color ?? "ink"};
    },
    stat(label, value, o) {
      o = options(o, ["detail", "color", "delta", "trend", "better"]);
      assert(o.better === undefined || o.better === "higher" || o.better === "lower", "Stat better must be 'higher' or 'lower'");
      assert(o.trend === undefined || Array.isArray(o.trend), "Stat trend must be an array of numbers");
      return {kind: "stat", label: text(label), value: text(value), detail: o.detail == null ? null : text(o.detail),
        color: o.color ?? "ink", delta: o.delta == null ? null : text(o.delta), trend: o.trend ?? [],
        lower_is_better: o.better === "lower"};
    },
    gauge(label, value, o) {
      o = options(o, ["min", "max", "unit", "color"]);
      return {kind: "gauge", label: text(label), value, min: o.min ?? 0, max: o.max ?? 100,
        unit: o.unit == null ? null : text(o.unit), color: color(o)};
    },
    donut(slices, o) {
      o = options(o, ["label", "value"]);
      assert(Array.isArray(slices), "Donut slices must be an array");
      return {kind: "donut", label: o.label == null ? null : text(o.label), value: o.value == null ? null : text(o.value),
        slices: slices.map((s, i) => {
          options(s, ["label", "value", "color"]);
          return {label: text(s.label), value: s.value, color: s.color ?? `series${i % 6 + 1}`};
        })};
    },
    heatmap(values, o) {
      o = options(o, ["rows", "columns", "color"]);
      assert(Array.isArray(values) && values.every(Array.isArray), "Heatmap values must be an array of rows");
      return {kind: "heatmap", values, rows: (o.rows ?? []).map(text), columns: (o.columns ?? []).map(text),
        color: o.color ?? "positive"};
    },
    progress(label, value, o) {
      o = options(o, ["max", "detail", "color"]);
      return {kind: "progress", label: text(label), value, max: o.max ?? 100,
        detail: o.detail == null ? null : text(o.detail), color: color(o)};
    },
    table(columns, rows, o) {
      o = options(o, ["sortable", "filterable"]);
      assert(Array.isArray(columns) && Array.isArray(rows), "Table columns and rows must be arrays");
      return {kind: "table", columns: columns.map(text), rows: rows.map(row => {
        assert(Array.isArray(row), "Table rows must be arrays"); return row.map(text);
      }), sortable: o.sortable ?? false, filterable: o.filterable ?? false};
    },
    chart(chart_type, series, o) {
      o = options(o, ["labels", "height"]);
      assert(["bar", "stacked-bar", "line", "area"].includes(chart_type), "Chart type must be bar, stacked-bar, line or area");
      assert(Array.isArray(series), "Chart series must be an array");
      return {kind: "chart", chart_type, labels: (o.labels ?? []).map(text), height: o.height ?? 240,
        series: series.map((s, i) => {
          options(s, ["label", "values", "color"]);
          return {label: text(s.label), values: s.values, color: s.color ?? `series${i % 6 + 1}`};
        })};
    },
    button(label, fn, o) {
      o = options(o, ["disabled"]);
      const disabled = o.disabled ?? false;
      return {kind: "button", label: text(label), disabled,
        handler: register(fn, v => v === null, disabled)};
    },
    toggle(label, value, fn) {
      return {kind: "toggle", label: text(label), value,
        handler: register(fn, v => typeof v === "boolean")};
    },
    input(label, value, fn, o) {
      o = options(o, ["placeholder"]);
      return {kind: "input", label: text(label), value: text(value),
        placeholder: o.placeholder == null ? null : text(o.placeholder),
        handler: register(fn, v => typeof v === "string" && v.length <= 4096)};
    },
    select(label, labels, selected, fn) {
      assert(Array.isArray(labels), "Select options must be an array");
      return {kind: "select", label: text(label), options: labels.map(text), selected,
        handler: register(fn, v => Number.isInteger(v) && v >= 0 && v < labels.length)};
    },
    slider(label, value, min, max, fn, o) {
      o = options(o, ["step"]);
      return {kind: "slider", label: text(label), value, min, max, step: o.step ?? 1,
        handler: register(fn, v => typeof v === "number" && Number.isFinite(v) && v >= min && v <= max)};
    },
    tabs(labels, selected, fn) {
      assert(Array.isArray(labels), "Tab labels must be an array");
      return {kind: "tabs", labels: labels.map(text), selected,
        handler: register(fn, v => Number.isInteger(v) && v >= 0 && v < labels.length)};
    },
    section(title, nodes, o) {
      o = options(o, ["gap"]);
      return {kind: "section", title: text(title), children: children(nodes), gap: o.gap ?? 12};
    },
    collapsible(label, nodes, o) {
      o = options(o, ["open", "gap"]);
      return {kind: "collapsible", label: text(label), children: children(nodes),
        open: o.open ?? false, gap: o.gap ?? 8};
    },
    markdown(value) {
      return {kind: "markdown", text: text(value)};
    },
    image(src, o) {
      o = options(o, ["alt", "width", "height"]);
      assert(typeof src === "string" && src.startsWith("data:image/") && src.includes(";base64,"),
        "Images must be data:image/*;base64 URLs");
      return {kind: "image", src, alt: o.alt == null ? null : text(o.alt),
        width: o.width ?? null, height: o.height ?? null};
    },
    timeline(events) {
      assert(Array.isArray(events), "Timeline events must be an array");
      return {kind: "timeline", events: events.map(e => {
        options(e, ["title", "detail", "time", "color"]);
        return {title: text(e.title), detail: e.detail == null ? null : text(e.detail),
          time: e.time == null ? null : text(e.time), color: e.color ?? "accent"};
      })};
    },
    flow(nodes, edges, o) {
      o = options(o, ["height"]);
      assert(Array.isArray(nodes) && Array.isArray(edges), "Flow nodes and edges must be arrays");
      return {kind: "flow", height: o.height ?? 260,
        nodes: nodes.map(n => {
          options(n, ["id", "label", "color"]);
          return {id: text(n.id), label: text(n.label), color: n.color ?? "accent"};
        }),
        edges: edges.map(e => {
          options(e, ["from", "to", "label"]);
          return {from: text(e.from), to: text(e.to), label: e.label == null ? null : text(e.label)};
        })};
    },
    checkbox(label, value, fn) {
      return {kind: "checkbox", label: text(label), value,
        handler: register(fn, v => typeof v === "boolean")};
    },
    radio(label, labels, selected, fn) {
      assert(Array.isArray(labels), "Radio options must be an array");
      return {kind: "radio", label: text(label), options: labels.map(text), selected,
        handler: register(fn, v => Number.isInteger(v) && v >= 0 && v < labels.length)};
    },
    mockup(variant, nodes, o) {
      o = options(o, ["title", "gap"]);
      assert(["app", "browser", "mobile", "terminal"].includes(variant),
        "Mockup variant must be app, browser, mobile or terminal");
      return {kind: "mockup", variant, title: o.title == null ? null : text(o.title),
        children: children(nodes), gap: o.gap ?? 8};
    },
    terminal(lines, o) {
      o = options(o, ["title"]);
      assert(Array.isArray(lines), "Terminal lines must be an array");
      return api.mockup("terminal", lines.map(line => api.text(line, {size: "small"})), o);
    },
    diff(before, after) {
      const a = text(before).split("\n"), b = text(after).split("\n");
      assert(a.length <= 512 && b.length <= 512, "Diff inputs are limited to 512 lines");
      const width = b.length + 1;
      const dp = Array.from({length: a.length + 1}, () => new Uint16Array(width));
      for (let i = a.length - 1; i >= 0; i--) {
        for (let j = b.length - 1; j >= 0; j--) {
          dp[i][j] = a[i] === b[j] ? dp[i + 1][j + 1] + 1 : Math.max(dp[i + 1][j], dp[i][j + 1]);
        }
      }
      const lines = [];
      let i = 0, j = 0;
      while (i < a.length && j < b.length) {
        if (a[i] === b[j]) { lines.push({kind: "context", text: a[i]}); i++; j++; }
        else if (dp[i + 1][j] >= dp[i][j + 1]) { lines.push({kind: "removed", text: a[i]}); i++; }
        else { lines.push({kind: "added", text: b[j]}); j++; }
      }
      while (i < a.length) { lines.push({kind: "removed", text: a[i++]}); }
      while (j < b.length) { lines.push({kind: "added", text: b[j++]}); }
      assert(lines.length <= 512, "Diffs are limited to 512 lines");
      return {kind: "diff", lines};
    },
    sparkline(values, o) {
      o = options(o, ["label", "color"]);
      assert(Array.isArray(values), "Sparkline values must be an array");
      return {kind: "sparkline", label: o.label == null ? null : text(o.label),
        values, color: color(o)};
    },
    scatter(series, o) {
      o = options(o, ["height"]);
      assert(Array.isArray(series), "Scatter series must be an array");
      return {kind: "scatter", height: o.height ?? 240,
        series: series.map((s, i) => {
          options(s, ["label", "points", "color"]);
          assert(Array.isArray(s.points), "Scatter points must be an array of [x, y]");
          return {label: text(s.label), points: s.points, color: s.color ?? `series${i % 6 + 1}`};
        })};
    },
    send(label, value, fn) {
      return {kind: "send", label: text(label), text: text(value),
        handler: register(typeof fn === "function" ? fn : () => {}, v => v === null)};
    },
    canvas(shapes, o) {
      o = options(o, ["width", "height"]);
      assert(Array.isArray(shapes), "Canvas shapes must be an array");
      return {kind: "canvas", shapes, width: o.width ?? 640, height: o.height ?? 320};
    },
    rect(x, y, width, height, o) {
      o = options(o, ["color"]); return {kind: "rect", x, y, width, height, color: color(o)};
    },
    circle(x, y, radius, o) {
      o = options(o, ["color"]); return {kind: "circle", x, y, radius, color: color(o)};
    },
    line(x1, y1, x2, y2, o) {
      o = options(o, ["width", "color"]); return {kind: "line", x1, y1, x2, y2, width: o.width ?? 2, color: color(o)};
    },
    polyline(points, o) {
      o = options(o, ["width", "color"]); return {kind: "polyline", points, width: o.width ?? 2, color: color(o)};
    },
    label(x, y, value, o) {
      o = options(o, ["color"]); return {kind: "label", x, y, text: text(value), color: o.color ?? "ink"};
    },
    object(geometry, o) {
      o = options(o, ["position", "rotation", "scale", "color"]);
      return {geometry, position: o.position ?? [0, 0, 0], rotation: o.rotation ?? [0, 0, 0],
        scale: o.scale ?? [1, 1, 1], color: color(o)};
    },
    scene(objects, o) {
      o = options(o, ["width", "height", "camera"]);
      assert(Array.isArray(objects), "Scene objects must be an array");
      const c = options(o.camera, ["eye", "target", "fov"]);
      return {kind: "scene", objects, width: o.width ?? 640, height: o.height ?? 360,
        camera: {eye: c.eye ?? [5, 4, 6], target: c.target ?? [0, 0, 0], fov: c.fov ?? 45}};
    },
  };
  Object.freeze(api);
  Object.defineProperty(globalThis, "visual", {value: api, writable: false, configurable: false});
  const render = () => {
    handlers.clear();
    generation++;
    const node = renderView();
    assert(node && typeof node === "object" && typeof node.then !== "function", "Render must synchronously return a component");
    const result = stringify(node, (_key, value) => {
      assert(typeof value !== "number" || Number.isFinite(value), "Visual numeric values must be finite");
      assert(typeof value !== "function" && typeof value !== "symbol" && typeof value !== "bigint", "Visual nodes must contain only component data");
      return value;
    });
    assert(typeof result === "string" && result.length <= 1024 * 1024, "Visual tree exceeds 1 MiB");
    return result;
  };
  return Object.freeze({
    init(source) {
      // Source-seeded randomness makes setup data reproducible across checking,
      // publication and reload. The stream advances normally within this VM.
      const multiply = Math.imul;
      let seed = 2166136261;
      for (let i = 0; i < source.length; i++) seed = multiply(seed ^ source.charCodeAt(i), 16777619) >>> 0;
      Object.defineProperty(Math, "random", {writable: false, configurable: false, value: () => {
        seed = (multiply(seed, 1103515245) + 12345) >>> 0;
        return (seed >>> 1) / 2147483648;
      }});
      renderView = FunctionBody("visual", `"use strict";\n${source}`)(api);
      assert(typeof renderView === "function", "Visual program must return a render function: return () => visual.text('Hello')");
    },
    render,
    dispatch(id, payload) {
      const entry = handlers.get(id);
      assert(entry, "This visual control is stale; use the current view");
      assert(!entry.disabled, "This visual control is disabled");
      const value = parse(payload);
      assert(entry.accepts(value), "Invalid value for this visual control");
      const result = entry.fn(value);
      assert(!result || typeof result.then !== "function", "Visual handlers must be synchronous");
      return render();
    },
  });
})()
