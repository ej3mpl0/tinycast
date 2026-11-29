import { AI, Clipboard, environment, getPreferenceValues, OAuth, WindowManagement } from "@raycast/api";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

export default async function Command() {
  let aiError = null;
  try {
    await AI.ask("hi");
  } catch (error) {
    aiError = error.message;
  }
  console.log(
    JSON.stringify({
      extensionName: environment.extensionName,
      commandName: environment.commandName,
      commandMode: environment.commandMode,
      supportPathExists: existsSync(environment.supportPath),
      asset: readFileSync(join(environment.assetsPath, "readme.txt"), "utf8").trim(),
      cwdIsExtension: process.cwd() === join(environment.assetsPath, ".."),
      preferences: getPreferenceValues(),
      canAccessAI: environment.canAccess(AI),
      canAccessWindows: environment.canAccess(WindowManagement),
      canAccessClipboard: environment.canAccess(Clipboard),
      pkce: typeof OAuth.PKCEClient,
      aiError,
      fetch: typeof fetch,
    }),
  );
}
