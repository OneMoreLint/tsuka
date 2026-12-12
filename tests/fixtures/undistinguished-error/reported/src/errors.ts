export class NotFoundError extends Error {}

export class ValidationError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "ValidationError";
  }
}

class AppError extends Error {}

export class TimeoutError extends AppError {}
