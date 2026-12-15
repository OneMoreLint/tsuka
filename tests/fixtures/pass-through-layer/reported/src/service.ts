import { UserRepo } from "./repo.js";

export class UserService {
  constructor(private readonly repo: UserRepo) {}

  get(id: string): string {
    return this.repo.get(id);
  }

  save(id: string, name: string): void {
    this.repo.save(id, name);
  }

  remove(id: string): boolean {
    return this.repo.remove(id);
  }
}
