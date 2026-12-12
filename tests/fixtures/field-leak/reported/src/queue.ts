export class Queue {
  items: string[] = [];
  limit = 10;

  next(): string | undefined {
    return this.items.length < this.limit ? this.items.shift() : undefined;
  }
}

export class Cart {
  #lines: string[] = [];

  get lines(): string[] {
    return this.#lines;
  }

  total(): number {
    return this.#lines.length;
  }
}
