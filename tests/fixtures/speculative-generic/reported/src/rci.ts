export class Rci {
  constructor(private readonly base: string) {}

  async get<T = unknown>(path: string): Promise<T> {
    const response = await fetch(`${this.base}/${path}`);
    return (await response.json()) as T;
  }
}
