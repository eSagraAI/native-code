// Native build stub: keep provider ids aligned with the app's harness list
// without dragging the React session model into the arcade bundle.
export const HARNESSES = [
  "claude",
  "codex",
  "cursor",
  "grok",
  "opencode",
  "pi",
  "omp",
  "fx",
  "hermes",
  "antigravity",
  "devin",
] as const;
export type HarnessId = (typeof HARNESSES)[number];
