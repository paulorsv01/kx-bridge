// Signed, expiring tokens, so the Worker keeps no state of its own. The key
// comes from BRIDGE_TOKEN, a secret this Worker already needs.
import { env } from "cloudflare:workers";

/** What a token is for. One made for a purpose never opens for another. */
export type Purpose = "card" | "preview" | "toolpath" | "review" | "upload" | "owner" | "signin";

const encoder = new TextEncoder();
const encode = (bytes: Uint8Array) => bytes.toBase64({ alphabet: "base64url", omitPadding: true });
const decode = (text: string) => Uint8Array.fromBase64(text, { alphabet: "base64url" });

function key(): Promise<CryptoKey> {
  // Without it, anyone could sign.
  if (!env.BRIDGE_TOKEN) throw new Error("BRIDGE_TOKEN is not set");
  // The label is part of the key: another one ends every session and link.
  return crypto.subtle.importKey("raw", encoder.encode(`printer-mcp ${env.BRIDGE_TOKEN}`), { name: "HMAC", hash: "SHA-256" }, false, ["sign", "verify"]);
}

const signed = (purpose: Purpose, payload: string) => encoder.encode(`${purpose}.${payload}`);

export async function seal(purpose: Purpose, data: unknown, ttlMs: number): Promise<string> {
  const payload = encode(encoder.encode(JSON.stringify({ data, exp: Date.now() + ttlMs })));
  const signature = await crypto.subtle.sign("HMAC", await key(), signed(purpose, payload));
  return `${payload}.${encode(new Uint8Array(signature))}`;
}

/** The sealed data, or undefined when the token is forged, expired or for something else. */
export async function unseal<T>(purpose: Purpose, token: string): Promise<T | undefined> {
  const [payload = "", signature = ""] = token.split(".");
  const secret = await key();
  try {
    if (!(await crypto.subtle.verify("HMAC", secret, decode(signature), signed(purpose, payload)))) return undefined;
    const { data, exp } = JSON.parse(new TextDecoder().decode(decode(payload))) as { data: T; exp: number };
    return exp > Date.now() ? data : undefined;
  } catch {
    return undefined;
  }
}
