import { execSync } from "node:child_process";
import { loadTemplate } from "./templates.js";

export async function handleRequest(id: string): Promise<string> {
  return loadTemplate(id).trim();
}

export async function runDiagnostic(cmd: string): Promise<string> {
  return execSync(cmd);
}
