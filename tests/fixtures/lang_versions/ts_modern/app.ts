import { Hono } from "hono";

declare function acquire(): { [Symbol.dispose](): void };

using resource = acquire();

export const identity = <T>(x: T): T => x;

const app = new Hono();

app.get("/api/ts/ping", (c) => {
  const key = process.env.API_KEY;
  const { DB_URL } = process.env;
  return c.json({ ok: true, key, db: DB_URL, resource });
});

export async function callPing() {
  return fetch("/api/ts/ping");
}
