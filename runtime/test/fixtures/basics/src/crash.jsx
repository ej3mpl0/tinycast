import { List } from "@raycast/api";

function explode() {
  throw new Error("Fixture crash in render");
}

export default function Command() {
  explode();
  return <List />;
}
