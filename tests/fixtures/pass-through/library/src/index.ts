import { compute } from "./compute.js";

export function calculate(input: number): number {
  return compute(input);
}

export function now(): number {
  return Date.now();
}
