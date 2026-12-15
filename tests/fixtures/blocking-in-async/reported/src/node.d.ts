declare module "node:fs" {
  export function readFileSync(path: string, encoding: "utf8"): string;
  export function existsSync(path: string): boolean;
  export const promises: {
    readFile(path: string, encoding: "utf8"): Promise<string>;
  };
}

declare module "node:child_process" {
  export function execSync(command: string): string;
}

declare module "node:worker_threads" {
  export const parentPort: { postMessage(msg: unknown): void } | null;
}
