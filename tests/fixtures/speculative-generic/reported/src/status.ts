import { Rci } from "./rci.js";

export async function status(): Promise<unknown[]> {
  const rci = new Rci("http://router");
  return [await rci.get("version"), await rci.get("system"), await rci.get("interfaces")];
}
