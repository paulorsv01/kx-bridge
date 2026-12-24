/** Every page this Worker serves to a browser. */
export const escape = (value: string) => value.replace(/[&<>"']/g, (char) => `&#${char.charCodeAt(0)};`);

export function page(status: number, body: string, headers = new Headers()): Response {
  headers.set("Content-Type", "text/html; charset=utf-8");
  headers.set("Cache-Control", "no-store");
  headers.set("Content-Security-Policy", "default-src 'none'; style-src 'unsafe-inline'; form-action 'self'; frame-ancestors 'none'");
  return new Response(
    `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width"><meta name="color-scheme" content="light dark">
<style>
:root{color-scheme:light dark}
body{font:15px/1.45 system-ui,sans-serif;max-width:36rem;margin:2rem auto;padding:0 1rem;color:light-dark(#141413,#faf9f5);background:light-dark(#fff,#171716)}
h1{font-size:1.25rem;margin:0 0 .75rem}
code{font-size:.875em}
.meta{color:light-dark(#555,#aaa);font-size:.875rem}
.actions{display:flex;flex-wrap:wrap;gap:8px;margin-top:1rem}
button{font:inherit;padding:8px 16px;border-radius:8px;cursor:pointer;border:1px solid light-dark(#bbb,#555);background:transparent;color:inherit}
button.primary{border:none;font-weight:600;background:light-dark(#141413,#faf9f5);color:light-dark(#fff,#141413)}
form{display:grid;gap:1rem;justify-items:start}
label{display:flex;gap:.5rem;align-items:center}
dl{display:grid;grid-template-columns:max-content 1fr;gap:.25rem 1rem}
dt{font-weight:600}dd{margin:0}
input{font:inherit}
.swatch{display:inline-block;width:.8rem;height:.8rem;margin-right:.4rem;border:1px solid #8888;border-radius:3px;vertical-align:-1px}
</style>${body}`,
    { status, headers },
  );
}
