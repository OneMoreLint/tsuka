import { readFileSync } from "node:fs";

export function loadTemplate(name: string): string {
  return readFileSync(name, "utf8");
}
