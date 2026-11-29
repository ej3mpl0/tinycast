import { Cache, LocalStorage } from "@raycast/api";

export default async function Command() {
  const runs = Number((await LocalStorage.getItem("runs")) ?? 0) + 1;
  await LocalStorage.setItem("runs", runs);
  await LocalStorage.setItem("flag", true);
  const all = await LocalStorage.allItems();
  await LocalStorage.removeItem("flag");

  const cache = new Cache();
  const seen = [];
  const unsubscribe = cache.subscribe((key, data) => seen.push([key, data]));
  const cachedRuns = Number(cache.get("runs") ?? 0) + 1;
  cache.set("runs", String(cachedRuns));
  const { set, get } = cache;
  set("detached", "yes");
  unsubscribe();
  cache.set("unheard", "x");

  const small = new Cache({ namespace: "small/ns", capacity: 24 });
  small.set("a", "0123456789");
  small.set("b", "0123456789");
  small.set("c", "0123456789");

  console.log(
    JSON.stringify({
      runs,
      cachedRuns,
      all,
      flagAfterRemove: (await LocalStorage.getItem("flag")) ?? "absent",
      seen,
      detached: get("detached"),
      evicted: !small.has("a"),
      kept: small.has("b") && small.has("c"),
      isEmpty: cache.isEmpty,
    }),
  );
}
