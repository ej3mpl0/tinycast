import { Clipboard, showHUD } from "@raycast/api";

export default async function Command() {
  await Clipboard.copy("hello from tinycast");
  await showHUD("Copied");
}
