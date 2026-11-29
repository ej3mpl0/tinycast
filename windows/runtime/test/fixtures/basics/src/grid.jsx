import { Action, ActionPanel, Grid } from "@raycast/api";
import { useState } from "react";

export default function Command() {
  const [palette, setPalette] = useState("warm");
  return (
    <Grid
      columns={4}
      inset={Grid.Inset.Small}
      aspectRatio="3/2"
      fit={Grid.Fit.Fill}
      navigationTitle={`Colors: ${palette}`}
      searchBarAccessory={
        <Grid.Dropdown tooltip="Palette" storeValue onChange={setPalette}>
          <Grid.Dropdown.Item title="Warm" value="warm" />
          <Grid.Dropdown.Item title="Cool" value="cool" />
        </Grid.Dropdown>
      }
    >
      <Grid.Section title="Swatches" columns={4}>
        <Grid.Item
          id="red"
          title="Red"
          subtitle="#ff0000"
          content={{ color: "#ff0000" }}
          actions={
            <ActionPanel>
              <Action.CopyToClipboard content="#ff0000" />
            </ActionPanel>
          }
        />
        <Grid.Item id="file" title="Asset" content={{ source: "icon.png" }} />
      </Grid.Section>
      <Grid.EmptyView title="Nothing" />
    </Grid>
  );
}
