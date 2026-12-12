export interface Plugin {
  setup(): void;
}

export class Analytics implements Plugin {
  setup() {}
}

export class Telemetry implements Plugin {
  setup() {}
}
