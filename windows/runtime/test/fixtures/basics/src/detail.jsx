import { Action, ActionPanel, Color, Detail, Icon } from "@raycast/api";

export default function Command() {
  return (
    <Detail
      navigationTitle="Pikachu"
      markdown={"# Pikachu\n\nAn *electric* mouse. ![](https://example.com/p.png?raycast-width=96)"}
      metadata={
        <Detail.Metadata>
          <Detail.Metadata.Label title="Height" text="0.4 m" icon={Icon.Ruler} />
          <Detail.Metadata.Separator />
          <Detail.Metadata.TagList title="Type">
            <Detail.Metadata.TagList.Item text="Electric" color={Color.Yellow} />
          </Detail.Metadata.TagList>
          <Detail.Metadata.Link title="Pokédex" target="https://example.com/pikachu" text="example.com" />
        </Detail.Metadata>
      }
      actions={
        <ActionPanel>
          <Action.OpenInBrowser url="https://example.com/pikachu" />
        </ActionPanel>
      }
    />
  );
}
