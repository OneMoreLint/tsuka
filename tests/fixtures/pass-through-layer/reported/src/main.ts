import { UserRepo } from "./repo.js";
import { UserService } from "./service.js";

export function run(a: string, b: string): boolean {
  const service = new UserService(new UserRepo());
  service.save(a, b);
  service.save(b, a);
  const first = service.get(a);
  const second = service.get(b);
  return first.length > 0 && second.length > 0 && service.remove(a) && service.remove(b);
}
