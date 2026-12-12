import { UpperHandler } from "./handlers.js";
import { signup } from "./signup.js";
import { MemoryUserRepository } from "./users.js";

signup(new MemoryUserRepository(), "1", "Ada");
console.log(new UpperHandler().run(" hi "));
