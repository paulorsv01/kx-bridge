// What the confirmation card and the review page share: the same review in the
// same clothes, one in the chat and one in the browser.
export const PRINTER_ICON = `<svg aria-hidden="true" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4 20.5V5a1.5 1.5 0 0 1 1.5-1.5h13A1.5 1.5 0 0 1 20 5v15.5M2.5 20.5h19M4 8h16M10 8v2.5l2 2 2-2V8M8.5 17h7"/></svg>`;
export const BRAND = `<div class="brand">${PRINTER_ICON}<span>Kobra <span class="x">X</span></span></div>`;

export const REVIEW_STYLE = `
.review {
  --ink:var(--color-text-primary,light-dark(#151b28,#eef1f8));
  --soft:var(--color-text-secondary,light-dark(#535b6e,#a9b4cb));
  --line:var(--color-border-tertiary,light-dark(#dfe2ea,#3b465e));
  --paper:var(--color-background-primary,light-dark(#fff,#1f2839));
  --wash:var(--color-background-secondary,light-dark(#f3f5fa,#27324a));
  --brand:light-dark(#2a55e5,#8faaff);
  --tint:light-dark(#e6ecfd,#2e3c62);
  --stage:light-dark(#c3d0f3,#8c9fd4);
  --fault:light-dark(#b3202c,#ff8d86);
  display:flex; flex-direction:column; gap:16px; container-type:inline-size;
  padding:clamp(14px,4vw,22px); border:1px solid var(--line); border-radius:18px;
  background:var(--paper); color:var(--ink); overflow-wrap:anywhere;
  font:14px/1.5 var(--font-sans,system-ui,sans-serif);
}
.review * { box-sizing:border-box }
.review :is(p,h1,dl,dd,ul) { margin:0 }
.review header,.review .brand,.review .actions { display:flex; align-items:center; gap:10px }
.review header { justify-content:space-between; flex-wrap:wrap }
.review .brand { font-weight:650; letter-spacing:-.01em }
.review .brand svg { width:34px; height:34px; padding:6px; border-radius:10px; background:var(--tint); color:var(--brand) }
.review .x { color:light-dark(#e5372b,#ff6a5c) }
.review .expiry { font-size:12px; padding:4px 9px; background:var(--wash); border-radius:20px; color:var(--soft); font-variant-numeric:tabular-nums }
.review .expiry[data-soon="true"] { color:light-dark(#854400,#ffd7a6); background:light-dark(#fff1d9,#48341f) }
.review .part { display:flex; gap:20px; align-items:center }
.review .part > div { flex:1; min-width:0; display:grid; gap:12px }
.review .part img { width:176px; height:176px; padding:12px; object-fit:contain; border-radius:14px; background:var(--stage) }
.review h1 { font-size:20px; line-height:1.28; letter-spacing:-.03em; font-weight:650 }
.review dl { display:grid; grid-template-columns:max-content minmax(0,1fr); gap:7px 16px; align-items:baseline }
.review dt { font-size:13px; font-weight:500; color:var(--soft) }
.review dd { font-variant-numeric:tabular-nums }
.review .swatch { display:inline-block; width:14px; height:14px; margin-right:7px; border:1px solid light-dark(#0003,#fff5); border-radius:50%; vertical-align:-2px }
.review ul { list-style:none; padding:0; border:1px solid var(--line); border-radius:12px }
.review li + li { border-top:1px solid var(--line) }
.review li label { display:grid; grid-template-columns:auto minmax(0,1fr); gap:0 12px; align-items:center; padding:10px 12px; cursor:pointer }
.review li input { grid-row:1/3; width:20px; height:20px; margin:0; accent-color:var(--brand) }
.review li b { font-weight:600 }
.review li small { font-size:13px; color:var(--soft) }
.review form { display:grid; gap:16px; justify-items:stretch }
.review .actions { flex-wrap:wrap; justify-content:flex-end; padding-top:14px; margin:0; border-top:1px solid var(--line) }
.review button { cursor:pointer; min-height:44px; border:1px solid transparent; background:transparent; color:var(--soft); padding:8px 18px; font:inherit; font-weight:550; border-radius:10px }
.review button.primary { background:var(--brand); color:light-dark(#fff,#101725); border-color:transparent }
.review button.danger { background:var(--fault) }
.review button.decline { margin-right:auto }
.review button.decline:hover:enabled { background:var(--tint) }
.review button.primary:hover:enabled { filter:brightness(.92) }
.review button:disabled { opacity:.5; cursor:default }
.review :focus-visible { outline:2px solid var(--brand); outline-offset:3px }
.review .notice { border-radius:12px; padding:12px 14px; background:var(--wash) }
.review [data-tone="success"] { color:light-dark(#146c43,#95efd1); background:light-dark(#e4f7ec,#143d33) }
.review [data-tone="danger"] { color:light-dark(#972138,#ffb6c1); background:light-dark(#ffeef1,#49212e) }
.review [data-tone="warning"] { color:light-dark(#854400,#ffd7a6); background:light-dark(#fff1d9,#48341f) }
.review :is(dl,ul,.expiry):empty,.review [hidden] { display:none }
@container (max-width:430px) {
  .review .part { flex-direction:column; align-items:stretch; gap:14px }
  .review .part img { width:100%; height:160px }
  .review .actions button { flex:1; margin:0 }
}
`;
