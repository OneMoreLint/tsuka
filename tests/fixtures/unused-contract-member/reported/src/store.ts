export interface Store {
  get(key: string): string | undefined;
  set(key: string, value: string): void;
  clear(): void;
  size(): number;
}

export class MemoryStore implements Store {
  private data = new Map<string, string>();
  get(key: string) {
    return this.data.get(key);
  }
  set(key: string, value: string) {
    this.data.set(key, value);
  }
  clear() {
    this.data.clear();
  }
  size() {
    return this.data.size;
  }
}

export class NoStore implements Store {
  get() {
    return undefined;
  }
  set() {}
  clear() {}
  size() {
    return 0;
  }
}
