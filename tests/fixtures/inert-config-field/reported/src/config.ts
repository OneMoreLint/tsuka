import { z } from "zod";

export interface AppConfig {
  host: string;
  retryBudget: number;
}

export const EnvConfigSchema = z.object({
  port: z.number(),
  idleTimeoutMs: z.number(),
});
