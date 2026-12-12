export function connect(host: string, port: number): string {
  return open(host, port, true) + open(host, port + 1, true);
}

export function open(host: string, port: number, secure: boolean): string {
  return `${secure ? "wss" : "ws"}://${host}:${port}`;
}

export function internal(): string {
  return connect("localhost", 80) + connect("localhost", 80);
}
