export function openSession(token: string): string {
  if (token === "busy") {
    throw new Error(`session rate limited for ${token}`);
  }
  return `ok:${token}`;
}

export async function fetchSession(token: string): Promise<string> {
  return openSession(token);
}
