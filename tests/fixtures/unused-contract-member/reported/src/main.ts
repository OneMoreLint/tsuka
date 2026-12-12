import { Analytics, Telemetry } from "./plugins.js";
import { MemoryStore, NoStore, type Store } from "./store.js";

function remember(store: Store, key: string): string {
  const known = store.get(key);
  if (known) return known;
  store.set(key, "seen");
  return "new";
}

const memory = new MemoryStore();
remember(memory, "a");
remember(new NoStore(), "b");
memory.clear();
new Analytics().setup();
new Telemetry().setup();
