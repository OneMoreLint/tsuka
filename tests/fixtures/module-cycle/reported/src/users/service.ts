import { loadOrders } from "../orders/repo.js";

export function ordersOf(id: string): string[] {
  return loadOrders(id).sort();
}
