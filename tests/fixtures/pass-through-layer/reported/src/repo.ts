export class UserRepo {
  private readonly store = new Map<string, string>();

  get(id: string): string {
    return this.store.get(id) ?? "";
  }

  save(id: string, name: string): void {
    this.store.set(id, name);
  }

  remove(id: string): boolean {
    return this.store.delete(id);
  }
}
