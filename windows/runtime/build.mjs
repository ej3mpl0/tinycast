// Bundles the extension runtime into ../assets/raycast-runtime.js, which the Rust app embeds.
//
//   npm install && npm run build        (npm run build:dev for unminified, development React)
//
// The output is committed so building Tinycast for Windows never needs npm.

import { build } from "esbuild";
import { mkdirSync, statSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = dirname(fileURLToPath(import.meta.url));
const outFile = resolve(root, "../assets/raycast-runtime.js");
const dev = process.argv.includes("--dev");

const result = await build({
  entryPoints: [resolve(root, "src/index.js")],
  bundle: true,
  format: "cjs",
  platform: "node",
  target: ["node20"],
  minify: !dev,
  sourcemap: false,
  legalComments: "eof",
  write: false,
  logLevel: "warning",
  define: {
    "process.env.NODE_ENV": dev ? '"development"' : '"production"',
  },
  banner: {
    js: "// Generated from windows/runtime by `npm run build`. Do not edit. AGPL-3.0; adapted from Tinycast's Scripts/raycast-runtime.",
  },
});

mkdirSync(dirname(outFile), { recursive: true });
writeFileSync(outFile, result.outputFiles[0].text);

const { size } = statSync(outFile);
console.log(`raycast-runtime.js: ${(size / 1024).toFixed(1)} KB${dev ? " (dev)" : ""}`);
