import { existsSync } from "node:fs";
import { homedir } from "node:os";
import { delimiter, join } from "node:path";

function pathKey(env) {
  return Object.keys(env).find((key) => key.toLowerCase() === "path") ?? "PATH";
}

function hasCargoInPath(env) {
  const key = pathKey(env);
  const dirs = (env[key] ?? "").split(delimiter).filter(Boolean);
  const names = process.platform === "win32" ? ["cargo.exe", "cargo.cmd", "cargo"] : ["cargo"];
  return dirs.some((dir) => names.some((name) => existsSync(join(dir, name))));
}

/**
 * Devuelve una copia del entorno con `~/.cargo/bin` en PATH si cargo todavía no
 * se puede resolver. En Windows es habitual que rustup instale los binarios ahí
 * sin añadirlos al PATH de la sesión actual; esto evita fallos engañosos en los
 * scripts de desarrollo.
 */
export function withCargoInPath(env = process.env) {
  if (hasCargoInPath(env)) return env;
  const bin = join(homedir(), ".cargo", "bin");
  const name = process.platform === "win32" ? "cargo.exe" : "cargo";
  if (!existsSync(join(bin, name))) return env;
  const key = pathKey(env);
  return {
    ...env,
    [key]: `${bin}${delimiter}${env[key] ?? ""}`,
  };
}
