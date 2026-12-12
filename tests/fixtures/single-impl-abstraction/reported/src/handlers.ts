export abstract class Handler {
  abstract handle(input: string): string;

  run(input: string): string {
    return this.handle(input.trim());
  }
}

export class UpperHandler extends Handler {
  handle(input: string): string {
    return input.toUpperCase();
  }
}
