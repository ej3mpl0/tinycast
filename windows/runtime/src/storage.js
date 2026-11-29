// Small JSON documents under the extension's data directory. A write re-reads the file and replays
// only this process's own mutations onto it, so two commands of one extension running side by side
// (a menu-bar command and a view) don't overwrite each other's keys.

import { mkdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";

const stores = new Set();

export class JsonFileStore {
  constructor(file) {
    this.file = file;
    this.ops = [];
    this.disk = null;
    this.flushing = null;
    stores.add(this);
  }

  /// The document as on disk, with this process's not-yet-written mutations applied.
  read() {
    const data = { ...this.readDisk() };
    applyOps(data, this.ops);
    return data;
  }

  set(key, value) {
    this.ops.push(["set", key, value]);
    return this.scheduleFlush();
  }

  delete(key) {
    this.ops.push(["delete", key]);
    return this.scheduleFlush();
  }

  clear() {
    this.ops.push(["clear"]);
    return this.scheduleFlush();
  }

  /// Mutations in the same tick share one write; the promise settles once it is on disk.
  scheduleFlush() {
    this.flushing ??= new Promise((resolve, reject) => {
      setImmediate(() => {
        this.flushing = null;
        try {
          this.flush();
          resolve();
        } catch (error) {
          reject(error);
        }
      });
    });
    return this.flushing;
  }

  flush() {
    if (this.ops.length === 0) return;
    const ops = this.ops;
    this.ops = [];
    try {
      const data = { ...this.readDisk() };
      applyOps(data, ops);
      writeAtomically(this.file, JSON.stringify(data));
      const stat = statSync(this.file);
      this.disk = { mtimeMs: stat.mtimeMs, size: stat.size, data };
    } catch (error) {
      this.ops = ops.concat(this.ops);
      throw error;
    }
  }

  readDisk() {
    let stat;
    try {
      stat = statSync(this.file);
    } catch {
      return {};
    }
    if (this.disk && this.disk.mtimeMs === stat.mtimeMs && this.disk.size === stat.size) return this.disk.data;
    let data = {};
    try {
      const parsed = JSON.parse(readFileSync(this.file, "utf8"));
      if (parsed && typeof parsed === "object" && !Array.isArray(parsed)) data = parsed;
    } catch {
      // A torn or hand-edited file reads as empty rather than taking the command down.
    }
    this.disk = { mtimeMs: stat.mtimeMs, size: stat.size, data };
    return data;
  }
}

function applyOps(data, ops) {
  for (const [kind, key, value] of ops) {
    if (kind === "set") data[key] = value;
    else if (kind === "delete") delete data[key];
    else for (const name of Object.keys(data)) delete data[name];
  }
}

/// Synchronous so it can run from `process.on("exit")`, after which nothing asynchronous happens.
export function flushAllStores() {
  for (const store of stores) {
    try {
      store.flush();
    } catch (error) {
      console.error(`Could not write ${store.file}:`, error);
    }
  }
}

function writeAtomically(file, text) {
  mkdirSync(dirname(file), { recursive: true });
  const temp = `${file}.${process.pid}.tmp`;
  writeFileSync(temp, text);
  for (let attempt = 1; ; attempt++) {
    try {
      renameSync(temp, file);
      return;
    } catch (error) {
      // Windows refuses to replace a file an indexer or antivirus scanner holds open for a moment.
      if (attempt >= 5 || !["EPERM", "EACCES", "EBUSY"].includes(error.code)) {
        rmSync(temp, { force: true });
        throw error;
      }
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 20 * attempt);
    }
  }
}

const RESERVED_NAMES = /^(con|prn|aux|nul|com[0-9]|lpt[0-9])$/i;

/// A Cache namespace or command name as a Windows file name: no separators, no reserved device names.
export function safeFileName(name) {
  const escaped = encodeURIComponent(String(name))
    .replace(/\*/g, "%2A")
    .replace(/\.+$/, (dots) => "%2E".repeat(dots.length));
  return escaped === "" || RESERVED_NAMES.test(escaped) ? `_${escaped}` : escaped;
}
