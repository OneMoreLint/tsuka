import { handlers, settings } from "./config.js";
import { Cart, Queue } from "./queue.js";

export function enqueue(queue: Queue, item: string): void {
  queue.items.push(item);
  queue.limit = 20;
}

export function fill(cart: Cart): number {
  cart.lines.push("apple");
  return cart.total();
}

settings.verbose = true;
handlers.set("start", () => console.log(settings.retries));
