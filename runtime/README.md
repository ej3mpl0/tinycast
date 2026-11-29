# Raycast extension runtime (Windows)

Builds `../assets/raycast-runtime.js`, one Node.js script (Node 20 or later) that runs **one Raycast
extension command per process** and streams its UI to the Rust host as JSON. It bundles React 19,
react-reconciler and an `@raycast/api` shim, adapted from the macOS runtime in
`Scripts/raycast-runtime/` (AGPL-3.0; each reused file credits its upstream source). Under real Node
the extension gets the real `fs`, `child_process`, `fetch` and so on; only `react`,
`react/jsx-runtime`, `react/jsx-dev-runtime`, `@raycast/api` and `react-dom` are redirected to the
runtime's own copies (`src/modules.js`), so the extension and the reconciler share one React.

```sh
npm install
npm run build        # → ../assets/raycast-runtime.js (committed; the app embeds it)
npm run build:dev    # unminified, development React
npm test             # build, compile test/fixtures, drive every fixture command
node test/harness.mjs <extension dir> [command] [--renders 3] [--dispatch 'Grid:onSearchTextChange=["cat"]'] [--interactive]
```

| File                   | What it is                                                                 |
| ---------------------- | -------------------------------------------------------------------------- |
| `src/index.js`         | the stdin/stdout protocol loop and the one `Session`                       |
| `src/host.js`          | framing (`\x1e` + JSON + `\n`), host calls, console capture                |
| `src/modules.js`       | the `Module._resolveFilename` hook                                         |
| `src/reconciler.js`    | React host config committing into the JSON tree (upstream)                 |
| `src/api/components.js`| every `@raycast/api` component (upstream)                                  |
| `src/api/system.js`    | Clipboard, Toast, window/system calls; LocalStorage, Cache, form values    |
| `src/storage.js`       | atomic, merge-on-write JSON files under `dataDir`                          |
| `test/harness.mjs`     | a stand-in host: spawns the runtime, answers calls, prints trees           |
| `test/run.mjs`         | `npm test`                                                                 |

## Protocol

Host → runtime: one JSON object per line on stdin. Runtime → host: one JSON object per line on stdout,
each prefixed with `\x1e`; ignore any line without it. `console.*` and direct `process.stdout` writes
from the extension arrive as `log` messages. A child process the extension spawns with
`stdio: "inherit"` still writes to the raw stdout: its lines lack the prefix.

| Host → runtime | Fields |
| --- | --- |
| `start` | `extension {dir,name,title,icon}`, `command {name,title,mode,file}`, `context {preferences, environment, launchProps, dataDir}` |
| `dispatch` | `handler` (a `$fn` id from the newest render), `args`, `completes` (send `finished` when it settles) |
| `pop` | pops navigation when depth > 1 |
| `settle` | `id`, `ok`, `value` or `error`; `null` resolves as `undefined` |
| `toastAction` | `token` from a toast's `primaryAction`/`secondaryAction` |
| `stop` | unmount, flush storage, exit 0 after ~50 ms (closing stdin does the same) |

Runtime → host: `ready`, `render {tree}`, `navDepth {depth}`, `call {id,api,method,args}`,
`failed {message}`, `finished`, `log {level,message}`, `fieldCommand {command:"focus",field}`.

A host answer of `null` keeps Raycast's contracts: `system.selectedText`, `selectedFinderItems`,
`frontmostApplication` and `defaultApplication` reject (extensions `.catch()` them),
`system.applications` becomes `[]` and `clipboard.read` becomes `{}`.

Storage lives under `context.dataDir`: `local-storage.json`, `cache/<namespace>.json` (namespace
percent-encoded; default `default`), `form-values/<command>.json`, `oauth-tokens.json`.

## The render tree

`render.tree` is `{children: [__screen…]}`. Each `__screen` has `{active}` and one child, the
command's root (`List`, `Grid`, `Detail`, `Form`, or `MenuBarExtra` in menu-bar mode); draw the
active one. Every other node is `{id, type, props, children}`, or `{type: "#text", text}` for a bare
string child.

- A function prop is `{"$fn": "<nodeId>:<propPath>"}`; dispatch the string as is. A function nested
  in an object keeps its path (`"20:pagination.onLoadMore"`).
- A `Date` is `{"$date": "<ISO>"}`, both ways.
- Element-valued props arrive as nodes inside `props` (`actions`, `detail`, `metadata`,
  `searchBarAccessory`, `alternate`); any other element prop is dropped.
- Everything else is the extension's prop, verbatim: icons are `Icon` strings (`"copy-clipboard-16"`),
  asset names, URLs, paths, `data:` URLs, `{source, tintColor, mask, fallback}`, `{source: {light,
  dark}}` or `{fileIcon}`; colours are `Color` names (`"raycast-red"`), CSS strings or
  `{light, dark, adjustContrast}`. A shortcut is `{modifiers, key}` or, from newer bundles, a
  per-platform map `{macOS: {…}, Windows: {…}}`.

| Type | Props the host reads | Slots / children |
| --- | --- | --- |
| `List` | `isLoading`, `filtering` (always set: false when the extension takes the search text), `throttle`, `searchText`, `searchBarPlaceholder`, `navigationTitle`, `isShowingDetail`, `selectedItemId`, `pagination {pageSize, hasMore, onLoadMore}`, `onSearchTextChange [text]`, `onSelectionChange [id\|null]` | `actions`, `searchBarAccessory`; `List.Section`, `List.Item`, `List.EmptyView` |
| `List.Section` | `title`, `subtitle` | `List.Item` |
| `List.Item` | `id`, `title`, `subtitle` (string or `{value, tooltip}`), `icon`, `keywords`, `accessories [{text\|tag\|date\|icon, tooltip}]` | `actions`, `detail` (`List.Item.Detail`) |
| `List.Item.Detail` | `markdown`, `isLoading` | `metadata` (a `Detail.Metadata`) |
| `List.EmptyView`, `Grid.EmptyView` | `title`, `description`, `icon` | `actions` |
| `List.Dropdown`, `Grid.Dropdown` | `tooltip`, `placeholder`, `value` (controlled), `defaultValue`, `storeValue`, `filtering`, `throttle`, `isLoading`, `onChange [value]`, `onSearchTextChange [text]` | `*.Dropdown.Section {title}`, `*.Dropdown.Item {title, value, icon, keywords}` |
| `Grid` | `columns`, `inset` (`zero\|sm\|md\|lg`), `aspectRatio` (`1`, `3/2`, `2/3`, `4/3`, `3/4`, `16/9`, `9/16`), `fit` (`contain\|fill`), plus `List`'s search props | `actions`, `searchBarAccessory`; `Grid.Section {title, subtitle, columns, aspectRatio, fit, inset}`, `Grid.Item`, `Grid.EmptyView` |
| `Grid.Item` | `id`, `title`, `subtitle`, `content` (an image, `{color}`, or `{value, tooltip}`), `keywords`, `accessory {icon, tooltip}` | `actions` |
| `Detail` | `markdown`, `isLoading`, `navigationTitle` | `actions`, `metadata` |
| `Detail.Metadata` | | `Detail.Metadata.Label {title, text (string or {value, color}), icon}`, `.Link {title, target, text}`, `.Separator`, `.TagList {title}` → `.TagList.Item {text, color, icon, onAction}` |
| `Form` | `isLoading`, `navigationTitle`, `enableDrafts` | `actions`, `searchBarAccessory` (`Form.LinkAccessory {target, text}`); the fields |
| `Form.TextField`, `.PasswordField`, `.TextArea` | `id`, `title`, `placeholder`, `info`, `error`, `autoFocus`, `enableMarkdown`, `value` | |
| `Form.Checkbox` | `id`, `title`, `label`, `value` (bool) | |
| `Form.DatePicker` | `id`, `title`, `type` (`date\|date_time`), `min`, `max`, `value` (`{$date}` or null) | |
| `Form.Dropdown` | `id`, `title`, `value`, `placeholder`, `filtering`, `isLoading`, `onSearchTextChange` | `Form.Dropdown.Section {title}`, `Form.Dropdown.Item {value, title, icon, keywords}` |
| `Form.TagPicker` | `id`, `title`, `value` (array) | `Form.TagPicker.Item {value, title, icon}` |
| `Form.FilePicker` | `id`, `title`, `value` (paths), `allowMultipleSelection`, `canChooseDirectories`, `canChooseFiles`, `showHiddenFiles` | |
| `Form.Separator`, `Form.Description {title, text}` | | |
| `ActionPanel` | `title` | `Action`, `ActionPanel.Section {title}`, `ActionPanel.Submenu {title, icon, shortcut}` |
| `Action` | `title`, `icon`, `shortcut`, `style` (`regular\|destructive`), `autoFocus`, `onAction []`; `Action.PickDate` sends `pickDate {type, min, max}` and `onTinycastChange [{$date}\|null]` instead | |
| `MenuBarExtra` | `icon`, `title`, `tooltip`, `isLoading` | `MenuBarExtra.Item {title, subtitle, icon, tooltip, shortcut, onAction}` (slot `alternate`), `.Section {title}`, `.Submenu {title, icon}`, `.Separator` |

Every convenience action (`CopyToClipboard`, `OpenInBrowser`, `Push`, `SubmitForm`, …) arrives as a
plain `Action` whose `onAction` runs the effect in the runtime. Form fields hold their value in React:
they carry `value` and three handlers, `onTinycastChange [value]`, `onTinycastBlur []` and
`onTinycastFocus []`, never the extension's own `onChange`.

**The host owns a search-bar dropdown's selection.** Unless the node carries a controlled `value`, it
must dispatch `onChange` with the opening choice (`defaultValue`, the stored pick, or the first item)
after the first render, as Raycast does: commands that filter by it render nothing until then.
