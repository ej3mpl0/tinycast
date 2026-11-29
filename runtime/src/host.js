// The seam between the runtime and the Rust host (replaces the macOS runtime's JavaScriptCore bridge,
// Scripts/raycast-runtime/src/host.js). Newline-delimited JSON: plain lines in on stdin, and lines out
// on stdout prefixed with the ASCII record separator so stray output can never pass for protocol.

import { format, inspect } from "node:util";

const RECORD_SEPARATOR = "\x1e";
const MAX_LOG_LENGTH = 64 * 1024;

const writeProtocol = process.stdout.write.bind(process.stdout);

// serde_json rejects the lone surrogates a mid-emoji `.slice()` leaves behind, so they never leave here.
function wellFormed(_key, value) {
  return typeof value === "string" && !value.isWellFormed() ? value.toWellFormed() : value;
}

/// One protocol message, written with a single `write` so a large tree is never split by other output.
export function send(message) {
  writeProtocol(`${RECORD_SEPARATOR}${JSON.stringify(message, wellFormed)}\n`);
}

// ─── Host calls ─────────────────────────────────────────────────────

let nextCallId = 1;
const pending = new Map();

/// Every Raycast API that touches the system is an async call the host answers with `settle`.
export function hostCall(api, method, args = []) {
  return new Promise((resolve, reject) => {
    const id = nextCallId++;
    pending.set(id, { api, method, resolve, reject });
    try {
      send({ t: "call", id, api, method, args });
    } catch (error) {
      pending.delete(id);
      reject(error);
    }
  });
}

export function settle({ id, ok, value, error }) {
  const entry = pending.get(id);
  if (!entry) return;
  pending.delete(id);
  // Raycast's APIs resolve `undefined` for "nothing", which JSON can only spell as null.
  if (ok) entry.resolve(value ?? undefined);
  else entry.reject(new Error(String(error || `${entry.api}.${entry.method} failed`)));
}

// ─── Logging ────────────────────────────────────────────────────────

export function log(level, message) {
  const text = String(message);
  send({
    t: "log",
    level,
    message: text.length > MAX_LOG_LENGTH ? `${text.slice(0, MAX_LOG_LENGTH)}… [truncated]` : text,
  });
}

function logArgs(level, args) {
  let text;
  try {
    text = format(...args);
  } catch {
    text = "[unformattable log arguments]";
  }
  log(level, text);
}

/// stdout belongs to the protocol, so console output and direct writes become `log` messages.
export function captureOutput() {
  console.log = (...args) => logArgs("info", args);
  console.info = (...args) => logArgs("info", args);
  console.warn = (...args) => logArgs("warn", args);
  console.error = (...args) => logArgs("error", args);
  console.debug = (...args) => logArgs("debug", args);
  process.stdout.write = (chunk, encoding, callback) => {
    const done = typeof encoding === "function" ? encoding : callback;
    const text = typeof chunk === "string" ? chunk : Buffer.from(chunk).toString(typeof encoding === "string" ? encoding : "utf8");
    const trimmed = text.endsWith("\n") ? text.slice(0, -1) : text;
    if (trimmed) log("info", trimmed);
    if (typeof done === "function") process.nextTick(done);
    return true;
  };
}

export function describeError(error) {
  if (!(error instanceof Error)) return typeof error === "string" ? error : inspect(error);
  const headline = error.message ? `${error.name || "Error"}: ${error.message}` : error.name || "Error";
  const stack = typeof error.stack === "string" ? error.stack : "";
  if (!stack) return headline;
  return stack.includes(error.message) ? stack : `${headline}\n${stack}`;
}

// ─── Uncaught errors ────────────────────────────────────────────────

let uncaughtSink = (error) => log("error", describeError(error));

export function setUncaughtHandler(handler) {
  uncaughtSink = handler;
}

export function reportUncaught(error) {
  try {
    uncaughtSink(error);
  } catch {
    log("error", `Uncaught (and the handler threw): ${describeError(error)}`);
  }
}
