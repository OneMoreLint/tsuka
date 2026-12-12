import { Box, Clock, firstOf, type Item, type Source } from "./collections.js";

function sample(source: Source<number>): number {
  return source.read();
}

function readTwice(source: Source<number>): number {
  return source.read() + source.read();
}

const a: Item = { id: "1" };
const b: Item = { id: "2" };
const c: Item = { id: "3" };

console.log(
  firstOf([a, b]),
  firstOf([b]),
  firstOf([c]),
  new Box<string>("a").get(),
  new Box<string>("b").map((value) => value).get(),
  new Box<string>("c").get(),
);
console.log(sample(new Clock()), readTwice(new Clock()));
