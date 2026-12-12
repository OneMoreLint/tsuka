import { greet, requireUser, type User } from "./users.js";

const ada: User = { id: "1", name: "Ada" };
const bob: User = { id: "2", name: "Bob" };
console.log(greet(ada, "!"), greet(bob, "?"), requireUser("1"));
