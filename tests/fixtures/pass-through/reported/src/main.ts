import { loadUser, createCache, log } from "./service.js";

loadUser("1");
createCache(10);
log("a", "b");
