import { stamp } from "../src/clock.js";

declare function it(name: string, body: () => Promise<void>): void;

it("stamps the current time", async () => {
  const before = Date.now();
  await new Promise((resolve) => setTimeout(resolve, 20));
  const started = performance.now();
  if (stamp() < before || performance.now() < started) throw new Error("the clock went back");
});
