// Adapted from Tinycast (macOS) Scripts/raycast-runtime/src/index.js, AGPL-3.0.
// Entry point of `node raycast-runtime.js`: one process runs one command for the Rust host.

import { createRequire } from "node:module";
import { createInterface } from "node:readline";
import * as React from "react";
import * as JSXRuntime from "react/jsx-runtime";
import { resolveComponent } from "./async-component.js";
import { NavigationRoot, setFieldCommandHandler } from "./api/components.js";
import { raycastApi } from "./api/index.js";
import { configureSystem, runToastAction } from "./api/system.js";
import { captureOutput, describeError, log, send, setUncaughtHandler, settle } from "./host.js";
import { defineModule, installModuleHook } from "./modules.js";
import { Surface } from "./reconciler.js";
import { flushAllStores } from "./storage.js";

const { createElement } = React;

const jsx = (type, props, key) => JSXRuntime.jsx(resolveComponent(type), props, key);
const jsxs = (type, props, key) => JSXRuntime.jsxs(resolveComponent(type), props, key);

const reactModule = {
  ...React,
  createElement: (type, ...rest) => createElement(resolveComponent(type), ...rest),
};
const jsxModule = { ...JSXRuntime, jsx, jsxs };
// A bundle built in development mode calls `jsxDEV`; production React ships no such export.
const jsxDevModule = { ...JSXRuntime, jsx, jsxs, jsxDEV: jsx };
reactModule.default = reactModule;
jsxModule.default = jsxModule;
jsxDevModule.default = jsxDevModule;

defineModule("react", reactModule);
defineModule("react/jsx-runtime", jsxModule);
defineModule("react/jsx-dev-runtime", jsxDevModule);
defineModule("@raycast/api", raycastApi);
// react-dom only appears in bundles defensively; make the import resolve and the calls explain.
defineModule("react-dom", {
  render: () => {
    throw new Error("react-dom is not available — Tinycast renders extensions natively.");
  },
  createPortal: (children) => children,
  flushSync: (fn) => fn?.(),
  version: React.version,
});
installModuleHook();
captureOutput();

/// The one running command. A view or menu-bar command mounts a React tree through `Surface`; a
/// no-view command just awaits its default export.
class Session {
  constructor() {
    this.surface = null;
    this.navigationDepth = 1;
    this.navigation = {};
    this.stopped = false;
  }

  mountView(element) {
    this.surface = new Surface(
      (tree) => {
        if (!this.stopped) send({ t: "render", tree });
      },
      (error) => this.fail(error),
    );
    this.surface.render(
      createElement(NavigationRoot, {
        initial: element,
        controls: this.navigation,
        onStackChange: (depth) => {
          this.navigationDepth = depth;
          if (!this.stopped) send({ t: "navDepth", depth });
        },
      }),
    );
  }

  fail(error) {
    if (this.stopped) return;
    flushAllStores();
    send({ t: "failed", message: describeError(error) });
  }

  finish() {
    if (this.stopped) return;
    flushAllStores();
    send({ t: "finished" });
  }
}

let session = null;

function start({ extension, command, context }) {
  if (session) {
    log("warn", "Ignoring a second `start`: one runtime process runs one command.");
    return;
  }
  session = new Session();
  try {
    if (!extension?.dir || !command?.file || !context?.dataDir) {
      throw new Error("`start` needs extension.dir, command.file and context.dataDir.");
    }
    configureSystem({ context, command });
    // Extensions that read `./assets/…` relative to the working directory find their own files.
    process.chdir(extension.dir);
    // Commands declaring `arguments` read `props.arguments.<name>` unguarded, so the bag always exists.
    const launchProps = { launchType: "userInitiated", arguments: {}, ...context.launchProps };
    launchProps.arguments ??= {};

    const exports = createRequire(command.file)(command.file);
    const entry = exports?.default ?? exports;
    if (command.mode === "no-view") {
      if (typeof entry !== "function") throw new Error("A no-view command must default-export a function.");
      Promise.resolve()
        .then(() => entry(launchProps))
        .then(
          () => session.finish(),
          (error) => session.fail(error),
        );
    } else {
      if (typeof entry !== "function") throw new Error("A view command must default-export a React component.");
      session.mountView(createElement(resolveComponent(entry), launchProps));
    }
  } catch (error) {
    session.fail(error);
  }
}

function dispatch({ handler, args, completes }) {
  if (!session?.surface) return;
  try {
    const revived = (Array.isArray(args) ? args : []).map(reviveArg);
    const dispatched = session.surface.dispatch(handler, revived, completes ? () => session.finish() : undefined);
    if (!dispatched) {
      log("debug", `No handler ${handler} in the latest render.`);
      if (completes) session.finish();
    }
  } catch (error) {
    session.fail(error);
  }
}

/// Escape / the back chevron in a pushed screen.
function pop() {
  if (session?.surface && session.navigationDepth > 1) session.navigation.pop?.();
}

let stopping = false;
function stop() {
  if (stopping) return;
  stopping = true;
  if (session) {
    session.stopped = true;
    try {
      session.surface?.unmount();
    } catch (error) {
      log("error", describeError(error));
    }
  }
  flushAllStores();
  // A moment for effect cleanups that write their last state, then go.
  setTimeout(() => process.exit(0), 50);
}

/// `{"$date": …}` is how a Form.DatePicker value crosses back from the host.
function reviveArg(value) {
  if (value && typeof value === "object") {
    if (typeof value.$date === "string") return new Date(value.$date);
    if (Array.isArray(value)) return value.map(reviveArg);
  }
  return value;
}

const handlers = {
  start,
  dispatch,
  pop,
  settle,
  toastAction: ({ token }) => runToastAction(token),
  stop,
};

function receive(line) {
  if (!line.trim()) return;
  let message;
  try {
    message = JSON.parse(line);
  } catch {
    log("warn", `Ignoring a line that isn't JSON: ${line.slice(0, 200)}`);
    return;
  }
  const handler = handlers[message?.t];
  if (!handler) {
    log("warn", `Ignoring unknown message type ${JSON.stringify(message?.t)}.`);
    return;
  }
  handler(message);
}

function handleUncaught(error) {
  log("error", `Uncaught: ${describeError(error)}`);
  session?.fail(error);
}

setUncaughtHandler(handleUncaught);
process.on("uncaughtException", handleUncaught);
process.on("unhandledRejection", handleUncaught);
process.on("exit", flushAllStores);

setFieldCommandHandler((command, fieldId) => {
  send({ t: "fieldCommand", command: String(command), field: String(fieldId ?? "") });
});

const input = createInterface({ input: process.stdin, crlfDelay: Infinity });
input.on("line", receive);
// The host went away; nothing is left to render for.
input.on("close", stop);

send({ t: "ready" });
