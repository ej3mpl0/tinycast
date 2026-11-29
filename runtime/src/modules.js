// Routes the handful of packages an extension must share with the runtime (one React for the
// reconciler and the extension's hooks, our @raycast/api) to our own instances. Everything else
// resolves the normal Node way from the requiring file, so an extension's node_modules and the real
// built-ins are untouched.

import Module from "node:module";

const CACHE_PREFIX = "\0tinycast:";
const provided = new Set();

export function defineModule(id, exports) {
  const filename = `${CACHE_PREFIX}${id}`;
  const module = new Module(filename);
  module.filename = filename;
  module.exports = exports;
  module.loaded = true;
  Module._cache[filename] = module;
  provided.add(id);
}

export function installModuleHook() {
  const resolveFilename = Module._resolveFilename;
  Module._resolveFilename = function (request, parent, isMain, options) {
    if (provided.has(request)) return `${CACHE_PREFIX}${request}`;
    return resolveFilename.call(this, request, parent, isMain, options);
  };
}
