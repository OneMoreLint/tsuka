declare module "zod" {
  export interface ZodType<T> {
    parse(input: unknown): T;
  }
  type InferShape<T extends Record<string, ZodType<unknown>>> = {
    [K in keyof T]: T[K] extends ZodType<infer V> ? V : never;
  };
  export const z: {
    string(): ZodType<string>;
    number(): ZodType<number>;
    object<T extends Record<string, ZodType<unknown>>>(shape: T): ZodType<InferShape<T>>;
  };
}
