import { Action, ActionPanel, Color, confirmAlert, Detail, Icon, List, useNavigation } from "@raycast/api";
import { useState } from "react";
import { helperName, useCounter } from "fixture-helper";

process.stdout.write("stray write from the extension\n");
console.log("list loaded", { helper: helperName });

const FRUITS = [
  { id: "apple", title: "Apple", color: "red" },
  { id: "banana", title: "Banana", color: "yellow" },
  { id: "cherry", title: "Cherry", color: "red" },
];

function FruitDetail({ fruit }) {
  const { pop } = useNavigation();
  return (
    <Detail
      navigationTitle={fruit.title}
      markdown={`# ${fruit.title}`}
      actions={
        <ActionPanel>
          <Action title="Back" onAction={pop} />
        </ActionPanel>
      }
    />
  );
}

export default function Command() {
  const [count, bump] = useCounter();
  const [query, setQuery] = useState("");
  const { push } = useNavigation();
  const visible = FRUITS.filter((fruit) => fruit.title.toLowerCase().includes(query.toLowerCase()));
  return (
    <List isShowingDetail navigationTitle={`Fruits (${count})`} searchBarPlaceholder="Search fruit" onSearchTextChange={setQuery}>
      <List.Section title="Fruits" subtitle={String(visible.length)}>
        {visible.map((fruit) => (
          <List.Item
            key={fruit.id}
            id={fruit.id}
            title={fruit.title}
            subtitle={fruit.color}
            keywords={[fruit.color]}
            icon={{ source: Icon.Circle, tintColor: Color.Red }}
            accessories={[{ text: fruit.color }, { tag: { value: "fresh", color: Color.Green } }, { icon: Icon.Star, tooltip: "Starred" }]}
            detail={
              <List.Item.Detail
                markdown={`**${fruit.title}**`}
                metadata={
                  <List.Item.Detail.Metadata>
                    <List.Item.Detail.Metadata.Label title="Color" text={fruit.color} />
                  </List.Item.Detail.Metadata>
                }
              />
            }
            actions={
              <ActionPanel title={fruit.title}>
                <Action.Push title="Show Details" icon={Icon.Sidebar} target={<FruitDetail fruit={fruit} />} />
                <Action title="Bump" icon={Icon.Plus} shortcut={{ modifiers: ["ctrl"], key: "b" }} onAction={bump} />
                <ActionPanel.Section title="More">
                  <Action.CopyToClipboard content={fruit.title} />
                  <Action.ShowInFinder path="C:\Windows" />
                  <Action title="Open Via Hook" onAction={() => push(<FruitDetail fruit={fruit} />)} />
                  <Action
                    title="Delete"
                    style={Action.Style.Destructive}
                    onAction={async () => console.log(`confirmed=${await confirmAlert({ title: `Delete ${fruit.title}?` })}`)}
                  />
                </ActionPanel.Section>
              </ActionPanel>
            }
          />
        ))}
      </List.Section>
      <List.EmptyView title="No fruit" icon={Icon.MagnifyingGlass} />
    </List>
  );
}
