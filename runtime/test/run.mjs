// `npm test`: compiles the fixture extensions the way `ray build` does (CJS, automatic JSX, every
// package left to resolve at run time), then drives each command through the built runtime.

import { build } from "esbuild";
import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { basename, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { activeScreen, find, findAll, RuntimeSession, runtimePath } from "./harness.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const fixtures = join(here, "fixtures");
const scratch = join(here, ".scratch");

let passes = 0;
let failures = 0;

function check(label, condition, detail) {
  if (condition) {
    passes++;
    console.log(`  ✓ ${label}`);
  } else {
    failures++;
    console.log(`  ✗ ${label}${detail === undefined ? "" : `\n      ${typeof detail === "string" ? detail : JSON.stringify(detail)}`}`);
  }
}

async function compileFixtures() {
  for (const extension of readdirSync(fixtures)) {
    const source = join(fixtures, extension, "src");
    if (!existsSync(source)) continue;
    await build({
      entryPoints: readdirSync(source).map((file) => join(source, file)),
      outdir: join(fixtures, extension),
      bundle: true,
      platform: "node",
      format: "cjs",
      target: "node20",
      jsx: "automatic",
      packages: "external",
      logLevel: "warning",
    });
  }
}

const basics = join(fixtures, "basics");
const dataDir = join(scratch, "basics-data");

async function scenario(name, command, body) {
  console.log(`\n▶ ${name}`);
  const session = new RuntimeSession({ extensionDir: basics, command, dataDir, preferences: { apiKey: "override" } });
  try {
    await session.start();
    await body(session);
  } catch (error) {
    check(`${name} ran to completion`, false, error.stack);
  } finally {
    await session.stop();
    check("no stray stdout", session.stray.length === 0, session.stray);
    if (session.stderr.trim()) console.log(`    stderr: ${session.stderr.trim()}`);
  }
}

const hasType = (type) => (node) => node.type === type;
const byTitle = (type, title) => (node) => node.type === type && node.props.title === title;
const handler = (node, prop) => node?.props?.[prop]?.$fn;

function logged(session, pattern) {
  return session.logs.some((message) => pattern.test(message.message));
}

async function jsonLog(session, since = 0) {
  const message = await session.waitFor((m) => m.t === "log" && m.message.startsWith("{"), { since });
  return JSON.parse(message.message);
}

// ─── Scenarios ──────────────────────────────────────────────────────

async function list(session) {
  const tree = await session.nextRender({ since: 0 });
  check("root is one active __screen", tree.children.length === 1 && tree.children[0].type === "__screen" && tree.children[0].props.active === true, tree.children.map((c) => c.type));
  const listNode = find(tree, hasType("List"));
  check("List carries its props, filtering off when onSearchTextChange is set", listNode?.props.isShowingDetail === true && listNode.props.filtering === false && listNode.props.searchBarPlaceholder === "Search fruit");
  check("onSearchTextChange is a handler", typeof handler(listNode, "onSearchTextChange") === "string");
  const section = find(tree, byTitle("List.Section", "Fruits"));
  check("List.Section with three items", section?.children.filter(hasType("List.Item")).length === 3);
  const apple = find(tree, byTitle("List.Item", "Apple"));
  check("item accessories survive as plain JSON", apple?.props.accessories?.length === 3 && apple.props.accessories[1].tag.value === "fresh");
  check("item icon keeps its tint", apple?.props.icon?.tintColor === "red" || typeof apple?.props.icon?.tintColor === "string", apple?.props.icon);
  check("actions slot folds into an ActionPanel prop", apple?.props.actions?.type === "ActionPanel");
  check("detail slot folds into a List.Item.Detail whose metadata is a Detail.Metadata", apple?.props.detail?.type === "List.Item.Detail" && apple.props.detail.props.metadata?.type === "Detail.Metadata", apple?.props.detail);
  const actions = findAll({ children: [apple.props.actions] }, hasType("Action"));
  check("every convenience action renders as Action", actions.map((a) => a.props.title).join("|") === "Show Details|Bump|Copy to Clipboard|Show in File Explorer|Open Via Hook|Delete", actions.map((a) => a.props.title));
  check("ActionPanel.Section nests its actions", find({ children: [apple.props.actions] }, byTitle("ActionPanel.Section", "More"))?.children.length === 4);
  check("module-level console.log became a log message", logged(session, /list loaded \{ helper: 'fixture-helper' \}/));
  check("a direct stdout write became a log message", logged(session, /stray write from the extension/));

  let since = session.messages.length;
  session.dispatch(handler(actions[1], "onAction"));
  let next = await session.nextRender({ since });
  check("dispatching Bump re-renders through the helper's hook", find(next, hasType("List"))?.props.navigationTitle === "Fruits (1)");

  since = session.messages.length;
  session.dispatch(handler(listNode, "onSearchTextChange"), ["an"]);
  next = await session.nextRender({ since });
  check("onSearchTextChange filters on the extension side", findAll(next, hasType("List.Item")).map((i) => i.props.title).join() === "Banana");

  since = session.messages.length;
  const banana = find(next, byTitle("List.Item", "Banana"));
  const push = find({ children: [banana.props.actions] }, byTitle("Action", "Show Details"));
  session.dispatch(handler(push, "onAction"));
  const depth = await session.waitFor((m) => m.t === "navDepth", { since });
  next = await session.nextRender({ since });
  check("Action.Push reports navDepth 2", depth.depth === 2);
  check("pushed screen is the active second __screen", next.children.length === 2 && !next.children[0].props.active && next.children[1].props.active);
  check("pushed screen renders the Detail", activeScreen(next)?.children[0]?.type === "Detail" && activeScreen(next).children[0].props.markdown === "# Banana");

  since = session.messages.length;
  session.pop();
  await session.waitFor((m) => m.t === "navDepth" && m.depth === 1, { since });
  next = await session.nextRender({ since });
  check("pop returns to one screen with state intact", next.children.length === 1 && findAll(next, hasType("List.Item")).length === 1);

  since = session.messages.length;
  const viaHook = find(next, byTitle("Action", "Open Via Hook"));
  session.dispatch(handler(viaHook, "onAction"));
  await session.waitFor((m) => m.t === "navDepth" && m.depth === 2, { since });
  next = await session.nextRender({ since });
  const back = find({ children: [activeScreen(next)] }, byTitle("Action", "Back"));
  since = session.messages.length;
  session.dispatch(handler(back, "onAction"));
  await session.waitFor((m) => m.t === "navDepth" && m.depth === 1, { since });
  check("useNavigation push and pop from inside the pushed screen", true);

  next = session.lastTree;
  since = session.messages.length;
  const copy = find(next, byTitle("Action", "Copy to Clipboard"));
  session.dispatch(handler(copy, "onAction"), [], true);
  await session.waitFor((m) => m.t === "finished", { since });
  const calls = session.messages.slice(since).filter((m) => m.t === "call").map((m) => [m.api, m.method, m.args]);
  check(
    "CopyToClipboard copies, closes and shows the HUD, then a completing dispatch finishes",
    JSON.stringify(calls) === JSON.stringify([["clipboard", "copy", [{ text: "Banana" }, {}]], ["window", "close", [{}]], ["feedback", "showHUD", ["Copied to Clipboard", {}]]]),
    calls,
  );

  since = session.messages.length;
  session.dispatch(handler(find(session.lastTree, byTitle("Action", "Show in File Explorer")), "onAction"));
  const reveal = await session.waitFor((m) => m.t === "call" && m.api === "system", { since });
  check("ShowInFinder calls system.showInFinder", reveal.method === "showInFinder" && reveal.args[0] === "C:\\Windows");

  since = session.messages.length;
  session.dispatch(handler(find(session.lastTree, byTitle("Action", "Delete")), "onAction"));
  await session.waitFor((m) => m.t === "log" && /confirmed=/.test(m.message), { since });
  check("confirmAlert resolves the host's false", logged(session, /confirmed=false/));
}

async function grid(session) {
  const tree = await session.nextRender({ since: 0 });
  const gridNode = find(tree, hasType("Grid"));
  check("Grid props", gridNode?.props.columns === 4 && gridNode.props.inset === "sm" && gridNode.props.aspectRatio === "3/2" && gridNode.props.fit === "fill", gridNode?.props);
  check("searchBarAccessory folds into a Grid.Dropdown", gridNode?.props.searchBarAccessory?.type === "Grid.Dropdown" && gridNode.props.searchBarAccessory.children.length === 2);
  const red = find(tree, byTitle("Grid.Item", "Red"));
  check("Grid.Item colour content and actions", red?.props.content?.color === "#ff0000" && red.props.actions?.type === "ActionPanel");
  check("Grid.Section and Grid.EmptyView render", !!find(tree, byTitle("Grid.Section", "Swatches")) && !!find(tree, hasType("Grid.EmptyView")));
  const since = session.messages.length;
  session.dispatch(handler(gridNode.props.searchBarAccessory, "onChange"), ["cool"]);
  const next = await session.nextRender({ since });
  check("dropdown onChange re-renders", find(next, hasType("Grid"))?.props.navigationTitle === "Colors: cool");
}

async function detail(session) {
  const tree = await session.nextRender({ since: 0 });
  const node = find(tree, hasType("Detail"));
  check("Detail markdown", node?.props.markdown?.startsWith("# Pikachu"));
  const metadata = node?.props.metadata;
  check("metadata slot", metadata?.type === "Detail.Metadata");
  check(
    "metadata children in order",
    metadata?.children.map((c) => c.type).join() === "Detail.Metadata.Label,Detail.Metadata.Separator,Detail.Metadata.TagList,Detail.Metadata.Link",
    metadata?.children.map((c) => c.type),
  );
  check("TagList item", metadata?.children[2]?.children[0]?.type === "Detail.Metadata.TagList.Item" && metadata.children[2].children[0].props.text === "Electric");
  check("OpenInBrowser action", find(tree, byTitle("Action", "Open in Browser"))?.props.onAction?.$fn !== undefined);
}

async function form(session, { secondRun }) {
  const tree = await session.nextRender({ since: 0 });
  const formNode = find(tree, hasType("Form"));
  const field = (id) => find(session.lastTree, (n) => n.props.id === id);
  check("Form renders four fields", ["Form.TextField", "Form.Dropdown", "Form.Checkbox", "Form.DatePicker"].every((type) => find(tree, hasType(type))));
  check("Form actions slot holds the SubmitForm action", find({ children: [formNode.props.actions] }, byTitle("Action", "Save")) !== undefined);
  check("Dropdown starts at defaultValue with its items", field("language").props.value === "en" && field("language").children.length === 2);
  if (secondRun) {
    check("storeValue restores the last submitted name", field("name").props.value === "Ada", field("name").props);
    return;
  }
  const focus = await session.waitFor((m) => m.t === "fieldCommand", { timeout: 2000 });
  check("ref.focus() sends fieldCommand", focus.command === "focus" && focus.field === "name");
  check("TextField starts empty", field("name").props.value === "");

  for (const [id, value] of [["name", "Ada"], ["language", "es"], ["subscribe", true], ["when", { $date: "2026-01-02T03:04:05.000Z" }]]) {
    const since = session.messages.length;
    session.dispatch(handler(field(id), "onTinycastChange"), [value]);
    await session.nextRender({ since });
  }
  check("edits echo back as values", field("name").props.value === "Ada" && field("language").props.value === "es" && field("subscribe").props.value === true);
  check("a DatePicker value round-trips as $date", field("when").props.value?.$date === "2026-01-02T03:04:05.000Z", field("when").props.value);

  let since = session.messages.length;
  session.dispatch(handler(find(session.lastTree, byTitle("Action", "Save")), "onAction"));
  const toast = await session.waitFor((m) => m.t === "call" && m.method === "showToast", { since });
  const values = JSON.parse(toast.args[0].message);
  check("onSubmit receives every field value", values.name === "Ada" && values.language === "es" && values.subscribe === true && values.when === "2026-01-02T03:04:05.000Z", values);
  check("toast actions travel as a token", toast.args[0].primaryAction?.token === "toast-1:primary" && toast.args[0].style === "SUCCESS");

  since = session.messages.length;
  session.toastAction("toast-1:primary");
  await session.waitFor((m) => m.t === "log" && /toast action ran: Submitted/.test(m.message), { since });
  check("toastAction runs the callback with the live toast", true);
}

async function copy(session) {
  await session.waitFor((m) => m.t === "finished");
  const calls = session.calls.map((m) => [m.api, m.method, m.args]);
  check(
    "no-view command calls clipboard.copy then feedback.showHUD, then finishes",
    JSON.stringify(calls) === JSON.stringify([["clipboard", "copy", [{ text: "hello from tinycast" }, {}]], ["feedback", "showHUD", ["Copied", {}]]]),
    calls,
  );
  check("no-view command never renders", session.renders.length === 0);
}

async function storage(session, { run }) {
  const result = await jsonLog(session);
  await session.waitFor((m) => m.t === "finished");
  check(`LocalStorage persists across processes (run ${run})`, result.runs === run, result);
  check(`Cache persists across processes (run ${run})`, result.cachedRuns === run, result);
  check("allItems returns typed values", result.all.runs === run && result.all.flag === true, result.all);
  check("removeItem removes", result.flagAfterRemove === "absent");
  check("subscribers hear sets until unsubscribed, detached methods work", JSON.stringify(result.seen) === JSON.stringify([["runs", String(run)], ["detached", "yes"]]) && result.detached === "yes", result.seen);
  check("capacity evicts the least recently used entry", result.evicted && result.kept, result);
  const onDisk = JSON.parse(readFileSync(join(dataDir, "local-storage.json"), "utf8"));
  check("local-storage.json is written", onDisk.runs === run && !("flag" in onDisk), onDisk);
  const cacheFile = JSON.parse(readFileSync(join(dataDir, "cache", "default.json"), "utf8"));
  check("cache/default.json is written", cacheFile.runs === String(run) && cacheFile.unheard === "x", cacheFile);
  check("a namespace with a separator gets a safe file name", existsSync(join(dataDir, "cache", "small%2Fns.json")));
}

async function environment(session) {
  const result = await jsonLog(session);
  await session.waitFor((m) => m.t === "finished");
  check("environment comes from the start context", result.extensionName === "tinycast-fixtures" && result.commandName === "environment" && result.commandMode === "no-view", result);
  check("supportPath is created, assetsPath readable, cwd is the extension", result.supportPathExists && result.asset === "fixture asset" && result.cwdIsExtension, result);
  check("preferences merge defaults, command prefs and overrides", JSON.stringify(result.preferences) === JSON.stringify({ apiKey: "override", units: "metric", verbose: false }), result.preferences);
  check("canAccess is false only for the unsupported services", !result.canAccessAI && !result.canAccessWindows && result.canAccessClipboard, result);
  check("OAuth.PKCEClient exists; AI rejects clearly", result.pkce === "function" && /not supported in Tinycast for Windows yet/.test(result.aiError), result.aiError);
  check("real Node globals", result.fetch === "function");
}

async function crash(session) {
  const failed = await session.waitFor((m) => m.t === "failed");
  check("a render error arrives as failed with its stack", /Fixture crash in render/.test(failed.message) && /crash\.js/.test(failed.message), failed.message);
}

async function unhandled(session) {
  const failed = await session.waitFor((m) => m.t === "failed");
  check("an unhandled rejection arrives as failed", /Fixture unhandled rejection/.test(failed.message), failed.message);
  check("and is logged as an error", session.logs.some((m) => m.level === "error" && /Fixture unhandled rejection/.test(m.message)));
}

async function boundary(session) {
  const tree = await session.waitFor((m) => m.t === "render" && find(m.tree, hasType("Detail")));
  check("an error boundary's fallback renders", find(tree.tree, hasType("Detail"))?.props.markdown === "Recovered: Fixture error caught by a boundary");
  await session.waitFor((m) => m.t === "log" && /caught by a boundary/.test(m.message));
  check("the caught error is logged, not reported as failed", !session.messages.some((m) => m.t === "failed"));
}

async function protocolEdges() {
  console.log("\n▶ protocol edges");
  const session = new RuntimeSession({ extensionDir: basics, command: "list", dataDir });
  await session.start();
  await session.nextRender({ since: 0 });
  let since = session.messages.length;
  session.send({ t: "dispatch", handler: "999999:onAction", args: [], completes: true });
  await session.waitFor((m) => m.t === "finished", { since });
  check("a completing dispatch of a vanished handler still finishes", true);
  session.child.stdin.write("not json\n");
  session.send({ t: "nope" });
  since = session.messages.length;
  await session.waitFor((m) => m.t === "log" && /unknown message type/.test(m.message), { since: 0 });
  check("garbage and unknown messages are logged, not fatal", session.exitCode === undefined);
  await session.stop();

  const form = new RuntimeSession({ extensionDir: basics, command: "form", dataDir: join(scratch, "edge-data") });
  await form.start();
  await form.nextRender({ since: 0 });
  since = form.messages.length;
  form.dispatch(handler(find(form.lastTree, (n) => n.props.id === "name"), "onTinycastChange"), ["A\ud83d"]);
  const echoed = await form.nextRender({ since });
  check("a lone surrogate reaches the wire as U+FFFD", find(echoed, (n) => n.props.id === "name")?.props.value === "A�");
  form.child.stdin.end();
  const code = await form.exited;
  check("closing stdin exits cleanly", code === 0, code);
}

// ─── Main ───────────────────────────────────────────────────────────

if (!existsSync(runtimePath)) {
  console.error(`${runtimePath} is missing; run \`npm run build\` first.`);
  process.exit(1);
}
rmSync(scratch, { recursive: true, force: true });
mkdirSync(scratch, { recursive: true });
await compileFixtures();
console.log(`runtime: ${runtimePath}\nfixtures: ${basename(basics)} → data in ${resolve(dataDir)}`);

await scenario("List: sections, accessories, detail, actions, navigation", "list", list);
await scenario("Grid", "grid", grid);
await scenario("Detail with metadata", "detail", detail);
await scenario("Form: fields, SubmitForm, toast action", "form", (s) => form(s, { secondRun: false }));
await scenario("Form again: storeValue restores", "form", (s) => form(s, { secondRun: true }));
await scenario("No-view: Clipboard + showHUD", "copy", copy);
await scenario("LocalStorage + Cache, first run", "storage", (s) => storage(s, { run: 1 }));
await scenario("LocalStorage + Cache, second run", "storage", (s) => storage(s, { run: 2 }));
await scenario("environment, preferences, unsupported APIs", "environment", environment);
await scenario("Throwing command", "crash", crash);
await scenario("Unhandled rejection", "unhandled", unhandled);
await scenario("Error boundary", "boundary", boundary);
await protocolEdges();

console.log(`\n${passes} passed, ${failures} failed`);
process.exit(failures ? 1 : 0);
