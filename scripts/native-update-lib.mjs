// Native Code release/update feed helpers shared by packaging, release and
// verification scripts. Uses Node's built-in Ed25519 and BLAKE2b-512 to emit
// Minisign-compatible prehashed signatures verified by minisign-verify in Rust.
import { spawnSync } from "node:child_process";
import {
  createHash,
  createPrivateKey,
  createPublicKey,
  generateKeyPairSync,
  randomBytes,
  sign as cryptoSign,
  verify as cryptoVerify,
} from "node:crypto";
import { readFileSync } from "node:fs";
import { basename } from "node:path";
import { compareVersions, parseVersion } from "./version.mjs";

export const APP_ID = "ai.esagra.nativecode";
export const CHANNEL = "stable";
export const FEED_SCHEMA = 1;
export const WINDOWS_TARGET = "windows-x86_64-nsis";
export const KEY_FORMAT = "native-code-update-key-v1";
const SPKI_ED25519_PREFIX = Buffer.from("302a300506032b6570032100", "hex");

export function sha256Hex(data) {
  return createHash("sha256").update(data).digest("hex");
}

export function sha256File(path) {
  return sha256Hex(readFileSync(path));
}

export function canonicalJson(value) {
  if (value === null) return "null";
  const kind = typeof value;
  if (kind === "boolean") return value ? "true" : "false";
  if (kind === "number") {
    if (!Number.isFinite(value)) throw new Error("Canonical JSON only supports finite numbers");
    return JSON.stringify(value);
  }
  if (kind === "string") return JSON.stringify(value);
  if (Array.isArray(value)) {
    return `[${value.map((item) => canonicalJson(item)).join(",")}]`;
  }
  if (kind === "object") {
    const keys = Object.keys(value)
      .filter((key) => value[key] !== undefined)
      .sort();
    return `{${keys
      .map((key) => `${JSON.stringify(key)}:${canonicalJson(value[key])}`)
      .join(",")}}`;
  }
  throw new Error(`Unsupported value in canonical JSON: ${kind}`);
}

function rawPublicKey(publicKeyObject) {
  const der = publicKeyObject.export({ format: "der", type: "spki" });
  if (der.length !== SPKI_ED25519_PREFIX.length + 32) {
    throw new Error("Unexpected Ed25519 public key encoding");
  }
  return Buffer.from(der.subarray(SPKI_ED25519_PREFIX.length));
}

function publicKeyObjectFromRaw(raw) {
  if (!Buffer.isBuffer(raw) || raw.length !== 32) {
    throw new Error("Ed25519 public key must be 32 bytes");
  }
  return createPublicKey({
    key: Buffer.concat([SPKI_ED25519_PREFIX, raw]),
    format: "der",
    type: "spki",
  });
}

function privateKeyObject(key) {
  const der = Buffer.from(key.private_key, "base64");
  return createPrivateKey({ key: der, format: "der", type: "pkcs8" });
}

function keyIdBytes(key) {
  const bytes = Buffer.from(key.key_id, "hex");
  if (bytes.length !== 8) throw new Error("Update key id must be 8 bytes (16 hex chars)");
  return bytes;
}

/** Generate a Native Code update signing key. Keep the private file out of git. */
export function generateSigningKey() {
  const { publicKey, privateKey } = generateKeyPairSync("ed25519");
  return {
    format: KEY_FORMAT,
    algorithm: "ed25519",
    key_id: randomBytes(8).toString("hex"),
    public_key: rawPublicKey(publicKey).toString("base64"),
    private_key: privateKey.export({ format: "der", type: "pkcs8" }).toString("base64"),
  };
}

/** Load and validate a signing key object or JSON file path. */
export function loadSigningKey(source) {
  const key = typeof source === "string" ? JSON.parse(readFileSync(source, "utf8")) : source;
  if (!key || typeof key !== "object") throw new Error("Invalid update signing key");
  if (key.format !== KEY_FORMAT || key.algorithm !== "ed25519") {
    throw new Error(`Unsupported update signing key format (expected ${KEY_FORMAT} / ed25519)`);
  }
  if (typeof key.key_id !== "string" || !/^[0-9a-f]{16}$/i.test(key.key_id)) {
    throw new Error("Update signing key has an invalid key_id");
  }
  keyIdBytes(key);
  const privateObject = privateKeyObject(key);
  const derivedPublic = rawPublicKey(createPublicKey(privateObject));
  const storedPublic = Buffer.from(key.public_key, "base64");
  if (derivedPublic.length !== 32 || !derivedPublic.equals(storedPublic)) {
    throw new Error("Update signing key public_key does not match private_key");
  }
  return {
    format: KEY_FORMAT,
    algorithm: "ed25519",
    key_id: key.key_id.toLowerCase(),
    public_key: derivedPublic.toString("base64"),
    private_key: key.private_key,
  };
}

/** Minisign-compatible public key value embedded via NATIVE_CODE_UPDATER_PUBKEY. */
export function publicKeyEnv(key) {
  const normalized = loadSigningKey(key);
  const raw = Buffer.from(normalized.public_key, "base64");
  return Buffer.concat([
    Buffer.from("Ed", "ascii"),
    Buffer.from(normalized.key_id, "hex"),
    raw,
  ]).toString("base64");
}

/** Parse the 42-byte Minisign public key blob used in NATIVE_CODE_UPDATER_PUBKEY. */
export function parsePublicKeyEnv(value) {
  if (typeof value !== "string") throw new Error("Update public key must be a base64 string");
  const bytes = Buffer.from(value.trim(), "base64");
  if (bytes.length !== 42) throw new Error("Update public key must decode to 42 bytes");
  const algorithm = bytes.subarray(0, 2).toString("ascii");
  if (algorithm !== "Ed" && algorithm !== "ED") {
    throw new Error("Update public key is not an Ed25519 Minisign key");
  }
  return {
    algorithm,
    keyId: Buffer.from(bytes.subarray(2, 10)),
    raw: Buffer.from(bytes.subarray(10, 42)),
  };
}

function signPrehashedBytes(data, key, trustedComment) {
  const normalized = loadSigningKey(key);
  const id = Buffer.from(normalized.key_id, "hex");
  const digest = createHash("blake2b512").update(data).digest();
  const privateObject = privateKeyObject(normalized);
  const signature = cryptoSign(null, digest, privateObject);
  const packet = Buffer.concat([Buffer.from("ED", "ascii"), id, signature]);
  const global = cryptoSign(
    null,
    Buffer.concat([signature, Buffer.from(trustedComment, "utf8")]),
    privateObject,
  );
  return [
    "untrusted comment: signature from Native Code update key",
    packet.toString("base64"),
    `trusted comment: ${trustedComment}`,
    global.toString("base64"),
  ].join("\n");
}

/** Sign bytes as a prehashed Minisign signature (base64 of the 4-line text). */
export function signMinisign(data, key, trustedComment = "file:data\tprehashed") {
  return Buffer.from(signPrehashedBytes(data, key, trustedComment), "utf8").toString("base64");
}

/** Verify a prehashed Minisign signature against NATIVE_CODE_UPDATER_PUBKEY. */
export function verifyMinisign(data, encodedSignature, publicKey) {
  try {
    const parsedKey = parsePublicKeyEnv(publicKey);
    const text = Buffer.from(encodedSignature, "base64").toString("utf8");
    const lines = text.split(/\r?\n/);
    if (lines.length < 4) return false;
    const packet = Buffer.from(lines[1], "base64");
    if (packet.length !== 74) return false;
    if (packet.subarray(0, 2).toString("ascii") !== "ED") return false;
    if (!packet.subarray(2, 10).equals(parsedKey.keyId)) return false;
    const signature = packet.subarray(10, 74);
    if (!lines[2].startsWith("trusted comment: ")) return false;
    const trustedComment = lines[2].slice("trusted comment: ".length);
    const globalSignature = Buffer.from(lines[3], "base64");
    if (globalSignature.length !== 64) return false;
    const publicObject = publicKeyObjectFromRaw(parsedKey.raw);
    const digest = createHash("blake2b512").update(data).digest();
    if (!cryptoVerify(null, digest, publicObject, signature)) return false;
    return cryptoVerify(
      null,
      Buffer.concat([signature, Buffer.from(trustedComment, "utf8")]),
      publicObject,
      globalSignature,
    );
  } catch {
    return false;
  }
}

export function defaultTimestamp(env = process.env) {
  const epoch = env.SOURCE_DATE_EPOCH;
  if (epoch !== undefined && /^\d+$/.test(epoch)) return Number(epoch);
  return Math.floor(Date.now() / 1000);
}

/** Sign an installer/portable package and return the feed artifact metadata. */
export function signArtifact(data, { filename, key, timestamp = defaultTimestamp() }) {
  if (!filename || basename(filename) !== filename) {
    throw new Error(`Invalid artifact filename: ${filename}`);
  }
  const trustedComment = `timestamp:${timestamp}\tfile:${filename}\tprehashed`;
  return {
    filename,
    sha256: sha256Hex(data),
    size: data.length,
    signature: signMinisign(data, key, trustedComment),
  };
}

/** Sign the canonical JSON of a feed object (without its top-level signature). */
export function signFeed(fields, key, { timestamp = defaultTimestamp(), filename = "latest.json" } = {}) {
  if (!fields || typeof fields !== "object" || Array.isArray(fields)) {
    throw new Error("Feed fields must be an object");
  }
  if ("signature" in fields) throw new Error("Feed fields must not already contain a signature");
  const canonical = Buffer.from(canonicalJson(fields), "utf8");
  const trustedComment = `timestamp:${timestamp}\tfile:${filename}\tprehashed`;
  return {
    ...fields,
    signature: signMinisign(canonical, key, trustedComment),
  };
}

/** Build and validate feed fields (not yet signed). */
export function buildFeedFields({
  version,
  notes,
  publishedAt,
  targets,
}) {
  parseVersion(version);
  if (!targets || typeof targets !== "object" || Object.keys(targets).length === 0) {
    throw new Error("The update feed needs at least one target");
  }
  for (const [target, artifact] of Object.entries(targets)) {
    validateArtifact(target, artifact);
  }
  return {
    schema: FEED_SCHEMA,
    app_id: APP_ID,
    channel: CHANNEL,
    version: version.trim(),
    published_at: publishedAt,
    notes,
    targets,
  };
}

function validateArtifact(target, artifact) {
  if (!artifact || typeof artifact !== "object") {
    throw new Error(`Feed target ${target} has no artifact`);
  }
  const { filename, url, sha256, size, signature } = artifact;
  if (
    typeof filename !== "string" ||
    !filename ||
    filename === "." ||
    filename === ".." ||
    basename(filename) !== filename
  ) {
    throw new Error(`Feed target ${target} has an invalid filename`);
  }
  let parsedUrl;
  try {
    parsedUrl = new URL(url);
  } catch {
    throw new Error(`Feed target ${target} has an invalid URL`);
  }
  if (
    parsedUrl.protocol !== "https:" ||
    !parsedUrl.hostname ||
    parsedUrl.username ||
    parsedUrl.password
  ) {
    throw new Error(`Feed target ${target} URL must use HTTPS without credentials`);
  }
  if (parsedUrl.pathname.split("/").at(-1) !== filename) {
    throw new Error(`Feed target ${target} URL does not match its filename`);
  }
  if (typeof sha256 !== "string" || !/^[0-9a-f]{64}$/i.test(sha256)) {
    throw new Error(`Feed target ${target} has an invalid SHA-256`);
  }
  if (!Number.isSafeInteger(size) || size <= 0 || size > 1024 * 1024 * 1024) {
    throw new Error(`Feed target ${target} has an invalid size`);
  }
  if (typeof signature !== "string" || !signature) {
    throw new Error(`Feed target ${target} has no signature`);
  }
}

/**
 * Verify a feed and its installer package with the same rules as the Rust
 * client. Throws on tampering; returns the verified update metadata.
 */
export function verifyFeed(
  feed,
  packageBytes,
  { publicKey, target = WINDOWS_TARGET, currentVersion = "0.0.0-preview.0", expectedVersion } = {},
) {
  if (!feed || typeof feed !== "object" || Array.isArray(feed)) {
    throw new Error("Invalid native update feed: expected an object");
  }
  parsePublicKeyEnv(publicKey);
  const { signature, ...payload } = feed;
  if (typeof signature !== "string" || !signature) {
    throw new Error("Invalid native update feed: missing signature");
  }
  const canonical = Buffer.from(canonicalJson(payload), "utf8");
  if (!verifyMinisign(canonical, signature, publicKey)) {
    throw new Error("Update signature verification failed: feed signature is invalid");
  }
  if (payload.schema !== FEED_SCHEMA) {
    throw new Error(`Unsupported native update feed schema: ${payload.schema}`);
  }
  if (payload.app_id !== APP_ID || payload.channel !== CHANNEL) {
    throw new Error("The update feed belongs to a different application or release channel");
  }
  parseVersion(payload.version);
  if (expectedVersion !== undefined && payload.version !== expectedVersion) {
    throw new Error(`Signed feed version ${payload.version} does not match expected ${expectedVersion}`);
  }
  if (compareVersions(payload.version, currentVersion) <= 0) {
    return { upToDate: true, version: payload.version };
  }
  const artifact = payload.targets?.[target];
  if (!artifact) {
    throw new Error(`No native update package is available for ${target}`);
  }
  validateArtifact(target, artifact);
  if (artifact.signature && typeof artifact.signature !== "string") {
    throw new Error("The update package has no signature");
  }
  const packageDigest = sha256Hex(packageBytes);
  if (packageDigest !== artifact.sha256.toLowerCase()) {
    throw new Error(
      `Update package SHA-256 mismatch: expected ${artifact.sha256.toLowerCase()}, got ${packageDigest}`,
    );
  }
  if (packageBytes.length !== artifact.size) {
    throw new Error(
      `Update package size mismatch: expected ${artifact.size} bytes, got ${packageBytes.length}`,
    );
  }
  if (!verifyMinisign(packageBytes, artifact.signature, publicKey)) {
    throw new Error("Update signature verification failed: package signature is invalid");
  }
  return {
    upToDate: false,
    version: payload.version,
    notes: payload.notes ?? "",
    target,
    artifact,
  };
}

/** Extract a Keep a Changelog section body (same rules as the Rust app parser). */
export function extractChangelogNotes(markdown, version) {
  const heading = `## [${version}]`;
  let found = false;
  const body = [];
  for (const line of markdown.split(/\r?\n/)) {
    if (!found) {
      if (!line.startsWith(heading)) continue;
      const suffix = line.slice(heading.length);
      if (suffix === "" || /^ - \d{4}-\d{2}-\d{2}$/.test(suffix)) found = true;
    } else if (line.startsWith("## ")) {
      break;
    } else {
      body.push(line);
    }
  }
  const notes = body.join("\n").trim();
  return found && notes ? notes : null;
}

export function formatSha256Sums(entries) {
  return (
    [...entries]
      .sort((a, b) => a.filename.localeCompare(b.filename))
      .map((entry) => `${entry.sha256.toLowerCase()}  ${entry.filename}`)
      .join("\n") + "\n"
  );
}

export function parseSha256Sums(text) {
  const entries = new Map();
  for (const line of text.split(/\r?\n/)) {
    if (!line.trim()) continue;
    const match = /^([0-9a-f]{64}) [ *](.+)$/i.exec(line);
    if (!match) throw new Error(`Invalid SHA256SUMS line: ${line}`);
    entries.set(match[2], match[1].toLowerCase());
  }
  return entries;
}

/** Optional Authenticode signing configuration from the environment. */
export function authenticodePlan(env = process.env) {
  const cert = (env.NATIVE_CODE_AUTHENTICODE_CERT || "").trim();
  const sha1 = (env.NATIVE_CODE_AUTHENTICODE_SHA1 || "").trim();
  if (!cert && !sha1) return null;
  if (cert && sha1) {
    throw new Error(
      "Set either NATIVE_CODE_AUTHENTICODE_CERT or NATIVE_CODE_AUTHENTICODE_SHA1, not both",
    );
  }
  const tool = (env.NATIVE_CODE_SIGNTOOL || "signtool").trim();
  const timestamp = (
    env.NATIVE_CODE_AUTHENTICODE_TIMESTAMP || "http://timestamp.digicert.com"
  ).trim();
  const args = ["sign", "/fd", "SHA256", "/td", "SHA256", "/tr", timestamp, "/d", "Native Code"];
  if (cert) {
    if (!("NATIVE_CODE_AUTHENTICODE_PASSWORD" in env)) {
      throw new Error("NATIVE_CODE_AUTHENTICODE_PASSWORD is required with NATIVE_CODE_AUTHENTICODE_CERT");
    }
    args.push("/f", cert, "/p", env.NATIVE_CODE_AUTHENTICODE_PASSWORD);
  } else {
    args.push("/sha1", sha1);
  }
  return {
    tool,
    signArgs: args,
    verifyArgs: ["verify", "/pa", "/v"],
    skipVerify: env.NATIVE_CODE_SKIP_SIGNTOOL_VERIFY === "1",
  };
}

function redactArgs(args) {
  const out = [];
  for (let i = 0; i < args.length; i++) {
    out.push(args[i]);
    if (args[i] === "/p" && i + 1 < args.length) {
      out.push("<redacted>");
      i++;
    }
  }
  return out;
}

function defaultRun(command, args, { log }) {
  // Never print the certificate password; only the redacted argv is logged.
  log(`[sign] ${command} ${redactArgs(args).join(" ")}`);
  const result = spawnSync(command, args, { stdio: "inherit" });
  if (result.error) throw new Error(`${command}: ${result.error.message}`);
  if (result.status !== 0) {
    throw new Error(`${command} failed (${result.status ?? "unknown"})`);
  }
}

/**
 * Sign a Windows PE file with Authenticode when certificate variables exist.
 * Local builds without certificate env remain unsigned and return false.
 */
export function signAuthenticode(file, { env = process.env, run = defaultRun, log = console.log } = {}) {
  const plan = authenticodePlan(env);
  if (!plan) return false;
  run(plan.tool, [...plan.signArgs, file], { log });
  if (!plan.skipVerify) run(plan.tool, [...plan.verifyArgs, file], { log });
  return true;
}
