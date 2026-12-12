export const RETRIES = 3;
export enum Mode { Fast, Slow }

export function fetchUser(id: string, retries: number, verbose?: boolean): string {
  return `${id}:${retries}:${verbose}`;
}

export function format(value: number, unit: string = "ms"): string {
  return `${value}${unit}`;
}

export function run(task: string, mode: Mode, attempts: number): string {
  return `${task}:${mode}:${attempts}`;
}

export function draw(shape: string, { color }: { color?: string } = {}): string {
  return `${shape}:${color}`;
}
