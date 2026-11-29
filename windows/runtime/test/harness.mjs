// Drives ../../assets/raycast-runtime.js the way the Rust host does: spawn, wait for `ready`, send
// `start`, answer every host `call` with a plausible stub, and record what comes back.
//
//   node test/harness.mjs <extension dir> [command] [options]
//
//   --data <dir>          per-extension data dir (default: a temp dir)
//   --renders <n>         stop after this many renders (default 2)
//   --timeout <ms>        stop after this long regardless (default 15000)
//   --lines <n>           outline lines printed per render (default 40)
//   --json                print each render as (truncated) JSON instead of an outline
//   --pref key=value      preference override (repeatable)
//   --arg key=value       command argument (repeatable)
//   --dispatch <handler>  after the first render, dispatch a handler (repeatable, in order): an id
//                         (`12:onAction`) or `Type:prop` / `Type[Title]:prop` found in the latest tree;
//                         `--dispatch 12:onSearchTextChange='["gif"]'` passes arguments
//   --pop                 after the dispatches, pop navigation
//   --interactive         read `dispatch <id> [json args]`, `pop`, `tree`, `stop` from stdin

import { spawn } from "node:child_process";
import { mkdtempSync, readFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
export const runtimePath = resolve(here, "../../assets/raycast-runtime.js");
const RECORD_SEPARATOR = "\x1e";

// ─── Host-call stubs ────────────────────────────────────────────────

let nextToastId = 1;

/// What a cooperative host would answer. Returning `{ error }` rejects the call instead.
export function defaultAnswer({ api, method }) {
  if (api === "clipboard") return { value: null };
  if (api === "feedback" && method === "showToast") return { value: `toast-${nextToastId++}` };
  if (api === "feedback" && method === "confirmAlert") return { value: false };
  if (api === "system" && method === "applications") return { value: [] };
  return { value: null };
}

// ─── Launch context ─────────────────────────────────────────────────

function preferenceDefaults(declared = []) {
  const values = {};
  for (const preference of declared) {
    if (preference.default !== undefined) values[preference.name] = preference.default;
    else if (preference.type === "checkbox") values[preference.name] = false;
    else if (preference.type === "dropdown") values[preference.name] = preference.data?.[0]?.value;
  }
  return values;
}

/// The `start` message the host would send for `commandName` of the extension in `extensionDir`.
export function startMessage({ extensionDir, commandName, dataDir, preferences = {}, args = {}, appearance = "dark" }) {
  const manifest = JSON.parse(readFileSync(join(extensionDir, "package.json"), "utf8"));
  const command = manifest.commands.find((entry) => entry.name === commandName) ?? manifest.commands[0];
  if (!command) throw new Error(`${extensionDir} declares no commands`);
  const owner = manifest.owner ?? manifest.author;
  return {
    t: "start",
    extension: { dir: extensionDir, name: manifest.name, title: manifest.title, icon: manifest.icon },
    command: { name: command.name, title: command.title, mode: command.mode, file: join(extensionDir, `${command.name}.js`) },
    context: {
      preferences: { ...preferenceDefaults(manifest.preferences), ...preferenceDefaults(command.preferences), ...preferences },
      environment: {
        raycastVersion: "1.100.0",
        extensionName: manifest.name,
        commandName: command.name,
        commandMode: command.mode,
        assetsPath: join(extensionDir, "assets"),
        supportPath: join(dataDir, "support"),
        isDevelopment: false,
        appearance,
        textSize: "medium",
        launchType: "userInitiated",
        ownerOrAuthorName: owner,
        theme: appearance,
      },
      launchProps: { launchType: "userInitiated", arguments: args, fallbackText: null },
      dataDir,
    },
  };
}

// ─── Session ────────────────────────────────────────────────────────

/// One runtime process. `messages` holds every protocol message in arrival order; `stray` every
/// stdout line that lacked the record separator (there should be none).
export class RuntimeSession {
  constructor({ extensionDir, command, dataDir, preferences, args, answer = defaultAnswer, onMessage } = {}) {
    this.extensionDir = resolve(extensionDir);
    this.commandName = command;
    this.dataDir = dataDir ?? mkdtempSync(join(tmpdir(), "tinycast-runtime-"));
    this.preferences = preferences;
    this.args = args;
    this.answer = answer;
    this.onMessage = onMessage;
    this.messages = [];
    this.stray = [];
    this.stderr = "";
    this.waiters = new Set();
    this.exitCode = undefined;
  }

  async start() {
    this.child = spawn(process.execPath, [runtimePath], { stdio: ["pipe", "pipe", "pipe"] });
    this.exited = new Promise((resolveExit) => {
      this.child.on("exit", (code) => {
        this.exitCode = code;
        this.wake();
        resolveExit(code);
      });
    });
    this.child.stderr.setEncoding("utf8");
    this.child.stderr.on("data", (chunk) => {
      this.stderr += chunk;
    });
    createInterface({ input: this.child.stdout, crlfDelay: Infinity }).on("line", (line) => this.receive(line));
    await this.waitFor((message) => message.t === "ready", { timeout: 10000 });
    this.startMessage = startMessage({
      extensionDir: this.extensionDir,
      commandName: this.commandName,
      dataDir: this.dataDir,
      preferences: this.preferences,
      args: this.args,
    });
    this.send(this.startMessage);
    return this;
  }

  receive(line) {
    if (!line.startsWith(RECORD_SEPARATOR)) {
      if (line.length) this.stray.push(line);
      return;
    }
    const message = JSON.parse(line.slice(1));
    message.index = this.messages.length;
    this.messages.push(message);
    if (message.t === "call") this.answerCall(message);
    this.onMessage?.(message, this);
    this.wake();
  }

  async answerCall(call) {
    let reply;
    try {
      reply = await this.answer(call, this);
    } catch (error) {
      reply = { error: error.message };
    }
    if (this.exitCode !== undefined) return;
    if (reply && "error" in reply) this.send({ t: "settle", id: call.id, ok: false, error: reply.error });
    else this.send({ t: "settle", id: call.id, ok: true, value: reply?.value ?? null });
  }

  send(message) {
    if (this.exitCode === undefined && this.child.stdin.writable) this.child.stdin.write(`${JSON.stringify(message)}\n`);
  }

  dispatch(handler, args = [], completes = false) {
    this.send({ t: "dispatch", handler, args, completes });
  }

  pop() {
    this.send({ t: "pop" });
  }

  toastAction(token) {
    this.send({ t: "toastAction", token });
  }

  async stop() {
    if (this.exitCode !== undefined) return this.exitCode;
    this.send({ t: "stop" });
    const timer = setTimeout(() => this.child.kill(), 3000);
    const code = await this.exited;
    clearTimeout(timer);
    return code;
  }

  wake() {
    for (const waiter of this.waiters) waiter();
  }

  /// Resolves with the first message (from `since` on) matching `predicate`.
  waitFor(predicate, { timeout = 5000, since = 0 } = {}) {
    return new Promise((resolveWait, rejectWait) => {
      const check = () => {
        const found = this.messages.slice(since).find(predicate);
        if (found) {
          done();
          resolveWait(found);
        } else if (this.exitCode !== undefined) {
          done();
          rejectWait(new Error(`runtime exited (${this.exitCode}) while waiting${this.stderr ? `\n${this.stderr}` : ""}`));
        }
      };
      const timer = setTimeout(() => {
        done();
        rejectWait(new Error(`timed out after ${timeout} ms waiting for a message`));
      }, timeout);
      const done = () => {
        clearTimeout(timer);
        this.waiters.delete(check);
      };
      this.waiters.add(check);
      check();
    });
  }

  /// The next render after message index `since` (default: after everything received so far).
  nextRender({ since = this.messages.length, timeout } = {}) {
    return this.waitFor((message) => message.t === "render", { since, timeout }).then((message) => message.tree);
  }

  get renders() {
    return this.messages.filter((message) => message.t === "render");
  }

  get lastTree() {
    return this.renders.at(-1)?.tree;
  }

  get calls() {
    return this.messages.filter((message) => message.t === "call");
  }

  get logs() {
    return this.messages.filter((message) => message.t === "log");
  }
}

// ─── Tree helpers ───────────────────────────────────────────────────

const isNode = (value) => value && typeof value === "object" && typeof value.type === "string" && Array.isArray(value.children);

/// Every node in a serialized tree, including the ones folded into props by `__slot`.
export function* walk(node) {
  if (!node) return;
  if (isNode(node)) yield node;
  for (const value of Object.values(node.props ?? {})) {
    if (isNode(value)) yield* walk(value);
    else if (Array.isArray(value)) for (const item of value) if (isNode(item)) yield* walk(item);
  }
  for (const child of node.children ?? []) yield* walk(child);
}

export function findAll(tree, predicate) {
  const matches = [];
  for (const child of tree?.children ?? []) for (const node of walk(child)) if (predicate(node)) matches.push(node);
  return matches;
}

export function find(tree, predicate) {
  return findAll(tree, predicate)[0];
}

/// The `__screen` the host would draw.
export function activeScreen(tree) {
  return tree?.children?.find((screen) => screen.type === "__screen" && screen.props.active);
}

function label(node) {
  if (node.type === "#text") return `#text ${JSON.stringify(node.text)}`;
  const { props } = node;
  const name = props.title ?? props.text ?? props.label ?? props.navigationTitle ?? props.id;
  const bits = [];
  if (typeof name === "string" || typeof name === "object") bits.push(JSON.stringify(typeof name === "object" ? name?.value ?? name : name));
  const scalars = Object.entries(props)
    .filter(([key, value]) => !["title", "children"].includes(key) && !isNode(value) && !(Array.isArray(value) && value.some(isNode)))
    .map(([key, value]) => `${key}=${truncate(JSON.stringify(value), 60)}`);
  return `${node.type}${bits.length ? ` ${bits.join(" ")}` : ""}${scalars.length ? `  {${scalars.join(", ")}}` : ""}`;
}

function truncate(text, max) {
  return text && text.length > max ? `${text.slice(0, max - 1)}…` : text;
}

/// `12:onAction` as is, or `Grid:onSearchTextChange` / `Action[Copy GIF]:onAction` looked up in `tree`
/// (node ids shift from run to run, so the CLI addresses handlers by what they are).
export function resolveHandler(tree, spec) {
  if (/^\d+:/.test(spec)) return spec;
  const match = /^([^[:]+)(?:\[(.*)\])?:(.+)$/.exec(spec);
  if (!match) return spec;
  const [, type, title, prop] = match;
  const node = find(tree, (n) => n.type === type && (title === undefined || n.props.title === title) && n.props[prop]?.$fn);
  return node?.props[prop].$fn ?? spec;
}

/// An indented outline of a render tree, slots shown as `@slotName`.
export function outline(tree, maxLines = 40) {
  const lines = [];
  const visit = (node, depth, slotName) => {
    if (lines.length > maxLines) return;
    lines.push(`${"  ".repeat(depth)}${slotName ? `@${slotName}: ` : ""}${truncate(label(node), 220)}`);
    for (const [key, value] of Object.entries(node.props ?? {})) {
      if (isNode(value)) visit(value, depth + 1, key);
      else if (Array.isArray(value) && value.some(isNode)) value.forEach((item) => isNode(item) && visit(item, depth + 1, key));
    }
    for (const child of node.children ?? []) visit(child, depth + 1);
  };
  for (const child of tree?.children ?? []) visit(child, 0);
  if (lines.length > maxLines) lines.length = maxLines, lines.push("…");
  return lines.join("\n");
}

// ─── CLI ────────────────────────────────────────────────────────────

function parseArgs(argv) {
  const options = { positional: [], prefs: {}, args: {}, dispatches: [], renders: 2, timeout: 15000, lines: 40 };
  for (let i = 0; i < argv.length; i++) {
    const arg = argv[i];
    const next = () => argv[++i];
    const pair = (text) => {
      const at = text.indexOf("=");
      return [text.slice(0, at), text.slice(at + 1)];
    };
    if (arg === "--data") options.data = next();
    else if (arg === "--renders") options.renders = Number(next());
    else if (arg === "--timeout") options.timeout = Number(next());
    else if (arg === "--lines") options.lines = Number(next());
    else if (arg === "--json") options.json = true;
    else if (arg === "--pop") options.pop = true;
    else if (arg === "--interactive") options.interactive = true;
    else if (arg === "--pref") {
      const [key, value] = pair(next());
      options.prefs[key] = value === "true" ? true : value === "false" ? false : value;
    } else if (arg === "--arg") {
      const [key, value] = pair(next());
      options.args[key] = value;
    } else if (arg === "--dispatch") {
      const text = next();
      const at = text.indexOf("=");
      options.dispatches.push(at < 0 ? { handler: text, args: [] } : { handler: text.slice(0, at), args: JSON.parse(text.slice(at + 1)) });
    } else options.positional.push(arg);
  }
  return options;
}

let renderCount = 0;

function printMessage(message, options) {
  switch (message.t) {
    case "render":
      renderCount++;
      console.log(`\n── render ${renderCount} (message #${message.index}) ──`);
      console.log(options.json ? truncate(JSON.stringify(message.tree), 4000) : outline(message.tree, options.lines));
      break;
    case "log":
      console.log(`[log:${message.level}] ${truncate(message.message, 2000)}`);
      break;
    case "failed":
      console.log(`[failed] ${message.message}`);
      break;
    case "call":
      console.log(`[call ${message.id}] ${message.api}.${message.method} ${truncate(JSON.stringify(message.args), 300)}`);
      break;
    default:
      console.log(`[${message.t}] ${truncate(JSON.stringify(message), 300)}`);
  }
}

async function main() {
  const options = parseArgs(process.argv.slice(2));
  const [extensionDir, command] = options.positional;
  if (!extensionDir) {
    console.error("usage: node test/harness.mjs <extension dir> [command] [--renders n] [--dispatch id] …");
    process.exit(2);
  }
  const session = new RuntimeSession({
    extensionDir,
    command,
    dataDir: options.data,
    preferences: options.prefs,
    args: options.args,
    onMessage: (message) => printMessage(message, options),
  });
  await session.start();
  const { command: started } = session.startMessage;
  console.log(`▶ ${started.name} (${started.mode}) — data in ${session.dataDir}`);

  const deadline = setTimeout(() => {
    console.log(`\n(timeout after ${options.timeout} ms)`);
    finish();
  }, options.timeout);

  let finished = false;
  async function finish() {
    if (finished) return;
    finished = true;
    clearTimeout(deadline);
    const code = await session.stop();
    for (const line of session.stray) console.log(`[stray stdout] ${line}`);
    if (session.stderr.trim()) console.log(`[stderr]\n${session.stderr.trim()}`);
    console.log(`\n(runtime exited ${code}; ${session.renders.length} renders, ${session.calls.length} host calls)`);
    process.exit(0);
  }

  session.waitFor((message) => ["failed", "finished"].includes(message.t), { timeout: options.timeout + 1000 }).then(
    () => setTimeout(finish, 300),
    () => {},
  );

  if (options.interactive) {
    console.log("commands: dispatch <handler> [json args] | pop | tree | stop");
    createInterface({ input: process.stdin }).on("line", (line) => {
      const [verb, handler, ...rest] = line.trim().split(/\s+/);
      if (verb === "dispatch") session.dispatch(handler, rest.length ? JSON.parse(rest.join(" ")) : []);
      else if (verb === "pop") session.pop();
      else if (verb === "tree") console.log(JSON.stringify(session.lastTree, null, 2));
      else if (verb === "stop") finish();
    });
    return;
  }

  await session.nextRender({ since: 0, timeout: options.timeout }).catch(() => {});
  for (const { handler, args } of [...options.dispatches, ...(options.pop ? [{ pop: true }] : [])]) {
    const since = session.messages.length;
    if (handler) session.dispatch(resolveHandler(session.lastTree, handler), args);
    else session.pop();
    await session.nextRender({ since, timeout: 2000 }).catch(() => {});
  }
  if (options.dispatches.length || options.pop) {
    // Effects a dispatch sets off render later; stop once renders go quiet.
    while (await session.nextRender({ timeout: 700 }).then(() => true, () => false));
    return finish();
  }
  const waitForRenders = async () => {
    while (session.renders.length < options.renders) await session.nextRender({ timeout: options.timeout });
  };
  await waitForRenders().catch(() => {});
  finish();
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) await main();
