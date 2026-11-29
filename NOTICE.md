# Third-party notices

Tinycast for Windows is licensed under the GNU Affero General Public License v3 (see
[LICENSE](LICENSE)). It is a port of [Tinycast](https://github.com/abue-ammar/tinycast) by Abu Ammar,
also AGPL-3.0; the extension runtime in `runtime/` is adapted from its `Scripts/raycast-runtime`.

The executable also includes:

- **egui / eframe** and their default fonts (MIT or Apache-2.0; Ubuntu Font Licence, SIL OFL 1.1,
  Apache-2.0 for the bundled typefaces).
- **React** and **react-reconciler** (MIT), bundled into `assets/raycast-runtime.js`.
- **Unicode CLDR emoji data** via the `emojis` crate (MIT or Apache-2.0; data under the Unicode
  License).
- Other Rust crates listed in `Cargo.lock`, each under its own licence (MIT and/or Apache-2.0).

Raycast and the Raycast API are trademarks of Raycast Technologies Ltd. Tinycast is not affiliated
with Raycast; it runs extensions that users installed with Raycast.
