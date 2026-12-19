export interface Details {
  path: string;
  code: string;
}

export interface Status {
  status: string;
  code: string;
}

export class Request {
  readonly path: string;
  readonly code: string;

  constructor(details: Details, readonly hint: string) {
    console.log(`${details.path}: ${hint}`);
    this.path = details.path;
    this.code = details.code;
  }
}

export function codeOf(status: Status): string {
  return status.status === "ok" ? status.code : "";
}

export function send(): void {
  new Request({ path: "/a", code: "404" }, "retry");
  console.log(Request);
}
