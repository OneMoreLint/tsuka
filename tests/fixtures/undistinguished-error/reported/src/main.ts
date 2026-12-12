import { NotFoundError, TimeoutError, ValidationError } from "./errors.js";

export function find(id: string): string {
  if (!id) throw new ValidationError("empty id");
  if (id === "slow") throw new TimeoutError();
  throw new NotFoundError(id);
}
