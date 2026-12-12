import { draw, fetchUser, format, run, Mode, RETRIES } from "./api.js";

export function page(n: number): string {
  fetchUser("a", 3, undefined);
  fetchUser("b", 3);
  run("x", Mode.Fast, RETRIES);
  run("y", Mode.Fast, RETRIES);
  return format(n, "s") + format(n + 1, "m") + draw("box") + draw("circle");
}
