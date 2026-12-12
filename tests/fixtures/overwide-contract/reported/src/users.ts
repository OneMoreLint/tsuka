export interface User {
  id: string;
  name: string;
}

const users = new Map<string, User>();

export function requireUser(id: string): User | undefined {
  const user = users.get(id);
  if (!user) throw new Error(`no user ${id}`);
  return user;
}

export function greet(user: User | null, punctuation?: string): string {
  if (user == null) return "hi";
  return `hi ${user?.name}${punctuation ?? "!"}`;
}
