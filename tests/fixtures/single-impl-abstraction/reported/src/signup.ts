import type { UserRepository } from "./users.js";

export function signup(users: UserRepository, id: string, name: string): void {
  if (!users.find(id)) users.save({ id, name });
}
