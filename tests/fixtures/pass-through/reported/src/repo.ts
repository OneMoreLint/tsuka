export interface User {
  id: string;
}

export function findUser(id: string): User {
  return { id };
}

export class Cache {
  constructor(readonly size: number) {}
}
