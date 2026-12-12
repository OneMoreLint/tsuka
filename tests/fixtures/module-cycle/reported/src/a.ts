import { format } from "./b.js";

export const PREFIX = "#";

export function label(id: number): string {
  return format(id).trim();
}
