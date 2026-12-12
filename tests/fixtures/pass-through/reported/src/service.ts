import { findUser, Cache, type User } from "./repo.js";

export function getUser(id: string): User {
  return findUser(id);
}

export const loadUser = (id: string): User => getUser(id);

export async function fetchUser(id: string): Promise<User> {
  return await Promise.resolve(findUser(id));
}

export function createCache(size: number): Cache {
  return new Cache(size);
}

export function log(...parts: string[]): void {
  return console.log(...parts);
}
