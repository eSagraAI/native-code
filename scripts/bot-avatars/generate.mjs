#!/usr/bin/env node
// Genera las máscaras SVG de los bots de Native Code a partir de las
// definiciones de gallery/ de open-bot-avatar (MIT, Dominik Scholz).
// Cada estado produce hasta tres capas monocromas que la UI tiñe en tiempo de
// ejecución (cuerpo, cintas y ojos), una por archivo y estado.
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { avatarFrame, validateAvatar } from "open-bot-avatar";

const here = dirname(fileURLToPath(import.meta.url));
const root = resolve(here, "../..");
const definitionsDir = join(here, "definitions");
const outputDir = join(root, "crates/native-code-gpui/assets/bots");

// Estados que expone la UI y el instante fijo que se usa para su pose base.
const STATES = {
  idle: { time: 0 },
  thinking: { time: 0 },
  working: { time: 1.75 },
  waiting: { time: 0 },
  blocked: { time: 0 },
  done: { time: 0, stateAge: 2 },
};

const f = (n) => Math.round(n * 10000) / 10000;
const mat = (m) => `matrix(${m.map(f).join(" ")})`;
const esc = (s) =>
  String(s).replaceAll("&", "&amp;").replaceAll("<", "&lt;").replaceAll(">", "&gt;").replaceAll('"', "&quot;");

function eyeMarkup(mark) {
  if (mark.shape === "path") return `<path d="${esc(mark.d)}"/>`;
  if (mark.shape === "arc") {
    return `<path d="${esc(mark.d)}" fill="none" stroke="#000" stroke-width="${f(mark.strokeWidth)}" stroke-linecap="round"/>`;
  }
  return `<rect x="${f(mark.x)}" y="${f(mark.y)}" width="${f(mark.width)}" height="${f(mark.height)}" rx="${f(mark.radius)}"/>`;
}

function svgDoc(inner) {
  return (
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100" overflow="visible">` +
    inner +
    `</svg>\n`
  );
}

function masksFor(frame) {
  const bodyShapes = frame.shapes.filter((s) => s.kind === "slice");
  const eyeShapes = frame.shapes.filter((s) => s.kind === "eye");
  const ribbonShapes = frame.shapes.filter((s) => s.kind === "ribbon");
  const usedPaths = new Set([...bodyShapes].map((s) => s.path));
  const defs = frame.paths
    .filter((p) => usedPaths.has(p.id))
    .map((p) => `<path id="${esc(p.id)}" d="${esc(p.d)}"${p.evenOdd ? ' fill-rule="evenodd"' : ""}/>`)
    .join("");
  const rootTransform = mat(frame.root);

  const body =
    bodyShapes.length === 0
      ? null
      : svgDoc(
          `<defs>${defs}</defs><g transform="${rootTransform}">` +
            bodyShapes.map((s) => `<use href="#${esc(s.path)}" transform="${mat(s.matrix)}"/>`).join("") +
            `</g>`,
        );
  const eyes =
    eyeShapes.length === 0
      ? null
      : svgDoc(
          `<g transform="${rootTransform}">` +
            eyeShapes
              .map((s) => `<g transform="${mat(s.matrix)}">${eyeMarkup(s.mark)}</g>`)
              .join("") +
            `</g>`,
        );
  const ribbons =
    ribbonShapes.length === 0
      ? null
      : svgDoc(
          `<g transform="${rootTransform}">` +
            ribbonShapes.map((s) => `<path d="${esc(s.d)}" transform="${mat(s.matrix)}"/>`).join("") +
            `</g>`,
        );
  return { body, eyes, ribbons };
}

const ids = readdirSync(definitionsDir)
  .filter((name) => name.endsWith(".json"))
  .map((name) => name.slice(0, -5))
  .sort();

rmSync(outputDir, { recursive: true, force: true });
mkdirSync(outputDir, { recursive: true });

let files = 0;
const rustStates = Object.keys(STATES);
const rustAvatars = [];
for (const id of ids) {
  const definition = JSON.parse(readFileSync(join(definitionsDir, `${id}.json`), "utf8"));
  const valid = validateAvatar(definition);
  if (!valid.ok) {
    console.error(`[bots] ${id}: definición inválida: ${valid.errors.join("; ")}`);
    process.exit(1);
  }
  const dir = join(outputDir, id);
  mkdirSync(dir, { recursive: true });
  const states = [];
  for (const [state, timing] of Object.entries(STATES)) {
    const frame = avatarFrame(definition, {
      color: "#459cf7",
      eyeColor: "#151515",
      motion: "neutral",
      state,
      ...timing,
    });
    const masks = masksFor(frame);
    const present = new Set();
    for (const [layer, svg] of Object.entries(masks)) {
      if (!svg) continue;
      const target = join(dir, `${state}.${layer}.svg`);
      writeFileSync(target, svg);
      present.add(layer);
      files += 1;
    }
    states.push({ state, present });
  }
  rustAvatars.push({ id, states });
}

const rustPath = join(root, "crates/native-code-gpui/src/monos/bot_assets.rs");
const lit = (id, state, layer) => `"../../assets/bots/${id}/${state}.${layer}.svg"`;
const lines = [
  "//! SVG de avatares de bot generados por scripts/bot-avatars/generate.mjs.",
  "//! No editar a mano.",
  "",
  `pub(super) const STATES: [&str; ${rustStates.length}] = [${rustStates.map((s) => JSON.stringify(s)).join(", ")}];`,
  `pub(super) const AVATARS: [&str; ${rustAvatars.length}] = [${rustAvatars.map((a) => JSON.stringify(a.id)).join(", ")}];`,
  "",
  "pub(super) struct AvatarLayers {",
  "    pub path: &'static str,",
  "    pub body: &'static [u8],",
  "    pub ribbons: Option<(&'static str, &'static [u8])>,",
  "    pub eyes: Option<(&'static str, &'static [u8])>,",
  "}",
  "",
  "static LAYERS: [[AvatarLayers; 6]; 10] = [",
];
for (const { id, states } of rustAvatars) {
  lines.push("    [");
  for (const { state, present } of states) {
    const body = `include_bytes!(${lit(id, state, "body")})`;
    const ribbons = present.has("ribbons")
      ? `Some((${JSON.stringify(`bots/${id}/${state}.ribbons.svg`)}, include_bytes!(${lit(id, state, "ribbons")})))`
      : "None";
    const eyes = present.has("eyes")
      ? `Some((${JSON.stringify(`bots/${id}/${state}.eyes.svg`)}, include_bytes!(${lit(id, state, "eyes")})))`
      : "None";
    lines.push(
      `        AvatarLayers { path: ${JSON.stringify(`bots/${id}/${state}.body.svg`)}, body: ${body}, ribbons: ${ribbons}, eyes: ${eyes} },`,
    );
  }
  lines.push("    ],");
}
lines.push(
  "];",
  "",
  "pub(super) fn layers(name: &str, state: &str) -> &'static AvatarLayers {",
  "    let avatar = AVATARS.iter().position(|id| *id == name).unwrap_or(0);",
  "    let state = STATES.iter().position(|id| *id == state).unwrap_or(0);",
  "    &LAYERS[avatar][state]",
  "}",
  "",
);
writeFileSync(rustPath, lines.join("\n"));

const expected = ids.map((id) => join(outputDir, id)).filter((dir) => existsSync(dir));
console.log(`[bots] ${ids.length} avatares, ${Object.keys(STATES).length} estados, ${files} SVG en ${expected.length} carpetas`);
console.log(`[bots] Tabla Rust actualizada: ${rustPath}`);
