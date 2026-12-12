export interface Item {
  id: string;
}

export function firstOf<T extends Item>(items: T[]): T | undefined {
  return items[0];
}

export class Box<T> {
  constructor(private value: T) {}

  map(change: (value: T) => T): Box<T> {
    return new Box(change(this.value));
  }

  get(): T {
    return this.value;
  }
}

export interface Source<T> {
  read(): T;
}

export class Clock implements Source<number> {
  read(): number {
    return Date.now();
  }
}
