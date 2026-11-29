// Adapted from Tinycast (macOS) Scripts/raycast-runtime/src/api/system.js, AGPL-3.0.
// The non-visual half of @raycast/api. Storage, cache, form values, preferences and environment run
// right here in Node; clipboard, feedback, window and system calls are async host calls.

import { mkdirSync } from "node:fs";
import { join } from "node:path";
import { hostCall } from "../host.js";
import { JsonFileStore, safeFileName } from "../storage.js";
import { nestedEnums } from "./enums.generated.js";

const ToastStyle = nestedEnums.Toast.Style;

let session = { preferences: {}, dataDir: null, commandName: "" };

/// Raycast hands `environment` out as one object extensions keep references to, so it is filled in
/// place rather than replaced.
export const environment = {};

export function configureSystem({ context, command }) {
  const env = context.environment ?? {};
  session = {
    preferences: context.preferences ?? {},
    dataDir: context.dataDir,
    commandName: env.commandName ?? command.name ?? "",
  };
  for (const key of Object.keys(environment)) delete environment[key];
  Object.assign(environment, env, {
    entryPointName: env.entryPointName ?? env.commandName,
    entryPointMode: env.entryPointMode ?? env.commandMode,
    launchContext: context.launchProps?.launchContext,
    canAccess,
  });
  mkdirSync(session.dataDir, { recursive: true });
  if (environment.supportPath) mkdirSync(environment.supportPath, { recursive: true });
}

let unsupportedNamespaces = [];
export function setUnsupportedNamespaces(namespaces) {
  unsupportedNamespaces = namespaces;
}

// Like Raycast: only the paid/optional services report false; any other API is simply there.
function canAccess(api) {
  return !unsupportedNamespaces.some((namespace) => api === namespace || Object.values(namespace).includes(api));
}

export function unsupported(what) {
  return Promise.reject(new Error(`${what} is not supported in Tinycast for Windows yet.`));
}

export function dataFile(...parts) {
  return join(session.dataDir, ...parts);
}

// ─── Clipboard ──────────────────────────────────────────────────────

export const Clipboard = {
  copy: (content, options) => hostCall("clipboard", "copy", [normalizeClipboardContent(content), options ?? {}]),
  paste: (content) => hostCall("clipboard", "paste", [normalizeClipboardContent(content)]),
  clear: () => hostCall("clipboard", "clear", []),
  read: async (options) => (await hostCall("clipboard", "read", [options ?? {}])) ?? {},
  readText: (options) => hostCall("clipboard", "readText", [options ?? {}]),
};

/// Raycast rejects rather than resolving empty when there is nothing to report, and extensions lean
/// on it (`getSelectedText().catch(() => "")`), so a host's null becomes that rejection.
async function required(api, method, args, isValid, failure) {
  const value = await hostCall(api, method, args);
  if (!isValid(value)) throw new Error(failure);
  return value;
}

const isString = (value) => typeof value === "string";
const isObject = (value) => value !== null && typeof value === "object";

function normalizeClipboardContent(content) {
  if (content === null || content === undefined) return { text: "" };
  if (typeof content === "string") return { text: content };
  if (typeof content === "number") return { text: String(content) };
  return content;
}

// ─── LocalStorage ───────────────────────────────────────────────────

let localStore = null;
function localStorageStore() {
  localStore ??= new JsonFileStore(dataFile("local-storage.json"));
  return localStore;
}

function storableValue(value) {
  return typeof value === "string" || typeof value === "number" || typeof value === "boolean" ? value : String(value);
}

export const LocalStorage = {
  async getItem(key) {
    return localStorageStore().read()[String(key)];
  },
  async setItem(key, value) {
    await localStorageStore().set(String(key), storableValue(value));
  },
  async removeItem(key) {
    await localStorageStore().delete(String(key));
  },
  async clear() {
    await localStorageStore().clear();
  },
  async allItems() {
    return localStorageStore().read();
  },
};

// ─── Cache ──────────────────────────────────────────────────────────
// Raycast's Cache is synchronous: a namespace is read from disk once, on first construction, and
// shared by every instance in the process; writes go to disk behind it. Insertion order doubles as
// recency, so eviction over `capacity` drops the least recently used entry first.

const cacheNamespaces = new Map();

function cacheNamespace(namespace) {
  let shared = cacheNamespaces.get(namespace);
  if (!shared) {
    const store = new JsonFileStore(dataFile("cache", `${safeFileName(namespace)}.json`));
    const entries = new Map();
    let size = 0;
    for (const [key, value] of Object.entries(store.read())) {
      entries.set(key, String(value));
      size += entrySize(key, String(value));
    }
    shared = { store, entries, size, instances: new Set() };
    cacheNamespaces.set(namespace, shared);
  }
  return shared;
}

function entrySize(key, value) {
  return Buffer.byteLength(key) + Buffer.byteLength(value);
}

function persistInBackground(promise) {
  promise.catch((error) => console.error("Cache write failed:", error));
}

export class Cache {
  constructor(options = {}) {
    this.namespace = options.namespace ?? "default";
    this.capacity = options.capacity ?? 10 * 1024 * 1024;
    this._shared = cacheNamespace(this.namespace);
    this._subscribers = new Set();
    this._shared.instances.add(this);
    // `useCachedState` hands `cache.subscribe` straight to `useSyncExternalStore`, unbound — so every
    // method has to survive being detached from the instance.
    for (const method of ["has", "get", "set", "remove", "clear", "subscribe"]) {
      this[method] = Cache.prototype[method].bind(this);
    }
  }

  get storageDirectory() {
    return dataFile("cache");
  }

  get isEmpty() {
    return this._shared.entries.size === 0;
  }

  has(key) {
    return this._shared.entries.has(String(key));
  }

  get(key) {
    const { entries } = this._shared;
    const name = String(key);
    const value = entries.get(name);
    if (value !== undefined) {
      entries.delete(name);
      entries.set(name, value);
    }
    return value;
  }

  set(key, data) {
    const shared = this._shared;
    const name = String(key);
    const value = String(data);
    const previous = shared.entries.get(name);
    if (previous !== undefined) {
      shared.size -= entrySize(name, previous);
      shared.entries.delete(name);
    }
    shared.entries.set(name, value);
    shared.size += entrySize(name, value);
    persistInBackground(shared.store.set(name, value));
    for (const [oldest, oldValue] of shared.entries) {
      if (shared.size <= this.capacity || oldest === name) break;
      shared.entries.delete(oldest);
      shared.size -= entrySize(oldest, oldValue);
      persistInBackground(shared.store.delete(oldest));
    }
    this._notify(name, value);
  }

  remove(key) {
    const shared = this._shared;
    const name = String(key);
    const previous = shared.entries.get(name);
    if (previous === undefined) return false;
    shared.entries.delete(name);
    shared.size -= entrySize(name, previous);
    persistInBackground(shared.store.delete(name));
    this._notify(name, undefined);
    return true;
  }

  clear(options = {}) {
    const shared = this._shared;
    shared.entries.clear();
    shared.size = 0;
    persistInBackground(shared.store.clear());
    if (options.notifySubscribers !== false) this._notify(undefined, undefined);
  }

  subscribe(subscriber) {
    this._subscribers.add(subscriber);
    return () => {
      this._subscribers.delete(subscriber);
    };
  }

  /// Every instance over the namespace hears a write, so two `useCachedState` hooks on one key agree.
  _notify(key, data) {
    for (const instance of this._shared.instances) {
      for (const subscriber of instance._subscribers) {
        try {
          subscriber(key, data);
        } catch {
          // A throwing subscriber must not break the write that triggered it.
        }
      }
    }
  }
}

// ─── Form values ────────────────────────────────────────────────────

let formStore = null;
function formValuesStore() {
  formStore ??= new JsonFileStore(dataFile("form-values", `${safeFileName(session.commandName)}.json`));
  return formStore;
}

export function storedFormValue(id) {
  return formValuesStore().read()[id];
}

/// `values` maps field ids to JSON, as Form's `storedValues` encodes them.
export function storeFormValues(values) {
  const store = formValuesStore();
  for (const [id, json] of Object.entries(values)) {
    try {
      persistInBackground(store.set(id, JSON.parse(json)));
    } catch {
      // A value that doesn't round-trip through JSON isn't worth restoring.
    }
  }
}

// ─── Preferences ────────────────────────────────────────────────────

export function getPreferenceValues() {
  return { ...session.preferences };
}

/// The pre-1.0 `preferences` export: each value wrapped as `{ name, value }`.
export function legacyPreferences() {
  return Object.fromEntries(Object.entries(session.preferences).map(([name, value]) => [name, { name, value }]));
}

export function openExtensionPreferences() {
  return hostCall("window", "openPreferences", ["extension"]);
}

export function openCommandPreferences() {
  return hostCall("window", "openPreferences", ["command"]);
}

// ─── Window / navigation control ────────────────────────────────────

export function closeMainWindow(options = {}) {
  return hostCall("window", "close", [options]);
}

export function popToRoot(options = {}) {
  return hostCall("window", "popToRoot", [options]);
}

export function clearSearchBar(options = {}) {
  return hostCall("window", "clearSearchBar", [options]);
}

// ─── Applications & files ───────────────────────────────────────────

export function open(target, application) {
  const app = typeof application === "string" ? application : application?.bundleId ?? application?.path;
  return hostCall("system", "open", [String(target), app ?? null]);
}

export function openWith(path) {
  return hostCall("system", "openWith", [String(path)]);
}

export function trash(paths) {
  return hostCall("system", "trash", [(Array.isArray(paths) ? paths : [paths]).map(String)]);
}

export function showInFinder(path) {
  return hostCall("system", "showInFinder", [String(path)]);
}

export async function getApplications(path) {
  return (await hostCall("system", "applications", [path ? String(path) : null])) ?? [];
}

export function getDefaultApplication(path) {
  return required("system", "defaultApplication", [String(path)], isObject, `No default application for ${path}`);
}

export function getFrontmostApplication() {
  return required("system", "frontmostApplication", [], isObject, "Unable to get the frontmost application");
}

export function getSelectedText() {
  return required("system", "selectedText", [], isString, "Unable to get selected text from frontmost application");
}

export function getSelectedFinderItems() {
  return required("system", "selectedFinderItems", [], Array.isArray, "File Explorer isn't the frontmost application");
}

export function captureException(error) {
  console.error(error);
}

export function launchCommand(options) {
  return hostCall("system", "launchCommand", [options]);
}

export function updateCommandMetadata(metadata) {
  return hostCall("system", "updateCommandMetadata", [metadata]);
}

export function getFrontmostBrowserTab() {
  return unsupported("getFrontmostBrowserTab");
}

// ─── Feedback ───────────────────────────────────────────────────────

export class Toast {
  constructor(options = {}) {
    this._id = null;
    this._options = {
      style: options.style ?? ToastStyle.Success,
      title: options.title ?? "",
      message: options.message,
      primaryAction: options.primaryAction,
      secondaryAction: options.secondaryAction,
    };
  }

  get style() {
    return this._options.style;
  }
  set style(value) {
    this._options.style = value;
    this._sync();
  }
  get title() {
    return this._options.title;
  }
  set title(value) {
    this._options.title = value;
    this._sync();
  }
  get message() {
    return this._options.message;
  }
  set message(value) {
    this._options.message = value;
    this._sync();
  }
  get primaryAction() {
    return this._options.primaryAction;
  }
  set primaryAction(value) {
    this._options.primaryAction = value;
    this._sync();
  }
  get secondaryAction() {
    return this._options.secondaryAction;
  }
  set secondaryAction(value) {
    this._options.secondaryAction = value;
    this._sync();
  }

  async show() {
    this._id = await hostCall("feedback", "showToast", [this._serialize()]);
    return this;
  }

  async hide() {
    if (this._id === null || this._id === undefined) return;
    await hostCall("feedback", "hideToast", [this._id]);
    this._id = null;
  }

  _sync() {
    if (this._id === null || this._id === undefined) return;
    hostCall("feedback", "updateToast", [this._id, this._serialize()]).catch(() => {});
  }

  /// Toast actions carry callbacks, which can't cross the pipe. Register them locally and send only
  /// the titles plus a token the host echoes back as `toastAction`.
  _serialize() {
    const encode = (action, slotName) => {
      if (!action) return null;
      const token = `${this._token()}:${slotName}`;
      toastActions.set(token, { toast: this, onAction: action.onAction });
      return { title: action.title, shortcut: action.shortcut, token };
    };
    return {
      style: this._options.style,
      title: this._options.title,
      message: this._options.message,
      primaryAction: encode(this._options.primaryAction, "primary"),
      secondaryAction: encode(this._options.secondaryAction, "secondary"),
    };
  }

  _token() {
    this._tokenBase ??= `toast-${nextToastToken++}`;
    return this._tokenBase;
  }
}

Toast.Style = ToastStyle;

let nextToastToken = 1;
const toastActions = new Map();

/// Raycast hands the live Toast to the callback; a rejection surfaces like any other uncaught one.
export function runToastAction(token) {
  const entry = toastActions.get(token);
  if (!entry?.onAction) return;
  Promise.resolve().then(() => entry.onAction(entry.toast));
}

export async function showToast(optionsOrStyle, title, message) {
  const options =
    typeof optionsOrStyle === "object" && optionsOrStyle !== null
      ? optionsOrStyle
      : { style: optionsOrStyle, title, message };
  const toast = new Toast(options);
  await toast.show();
  return toast;
}

export function showHUD(title, options = {}) {
  return hostCall("feedback", "showHUD", [String(title), options]);
}

export function confirmAlert(options = {}) {
  return hostCall("feedback", "confirmAlert", [
    {
      title: options.title,
      message: options.message,
      icon: options.icon,
      primaryAction: options.primaryAction ? { title: options.primaryAction.title, style: options.primaryAction.style } : null,
      dismissAction: options.dismissAction ? { title: options.dismissAction.title, style: options.dismissAction.style } : null,
      rememberUserChoice: !!options.rememberUserChoice,
    },
  ]).then((confirmed) => {
    if (confirmed) options.primaryAction?.onAction?.();
    else options.dismissAction?.onAction?.();
    return !!confirmed;
  });
}

// ─── Deprecated aliases still used by older extensions ──────────────

export const copyTextToClipboard = Clipboard.copy;
export const pasteText = Clipboard.paste;
export const clearClipboard = Clipboard.clear;
export const getLocalStorageItem = LocalStorage.getItem;
export const setLocalStorageItem = LocalStorage.setItem;
export const removeLocalStorageItem = LocalStorage.removeItem;
export const allLocalStorageItems = LocalStorage.allItems;
export const clearLocalStorage = LocalStorage.clear;
export const randomId = () => `${Date.now().toString(36)}${Math.floor(Math.random() * 1e9).toString(36)}`;
