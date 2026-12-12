import { GUEST } from "../users/types.js";

export function ownerOf(order: { owner?: string }): string {
  return order.owner ?? GUEST;
}
