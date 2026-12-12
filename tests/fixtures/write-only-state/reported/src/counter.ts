export class Counter {
  count = 0;
  label: string;
  total = 0;

  constructor(label: string) {
    this.label = label;
  }

  increment(): number {
    this.count++;
    this.total += 1;
    return this.total;
  }
}

export let lastRun = 0;

export function run(): number {
  lastRun = Date.now();
  return new Counter("runs").increment();
}
