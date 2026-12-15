import { fetchSession, openSession } from "./session.js";

export function handleSync(token: string): string {
  try {
    return openSession(token);
  } catch (err) {
    if (err instanceof Error && err.message.includes("rate limited")) {
      return "retry";
    }
    throw err;
  }
}

export function handleAsync(token: string): Promise<string> {
  return fetchSession(token).catch((err) => {
    if (err instanceof Error && err.message.includes("rate limited")) {
      return "retry";
    }
    throw err;
  });
}
