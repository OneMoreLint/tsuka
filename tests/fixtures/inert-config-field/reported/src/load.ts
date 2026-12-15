import { type AppConfig, EnvConfigSchema } from "./config.js";

export function start(rawJson: string, rawEnv: unknown): string {
  const cfg = JSON.parse(rawJson) as AppConfig;
  const env = EnvConfigSchema.parse(rawEnv);
  return `${cfg.host}:${env.port}`;
}
