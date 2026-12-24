# The MCP server

The part of KX-Bridge that lets an assistant run the printer: slice a model, print it, watch it and tell you when something goes wrong. It is a remote MCP server on Cloudflare Workers, and it controls the printer through the [bridge](../README.md) on your home server.

You ask in the chat ("print this in black PLA", "how is the print going?", "show me the bed") and the assistant calls the tools. A print starts only when you confirm that the bed is clear and the plate is in place, and the assistant cannot confirm for you.

The same address serves the bridge's web interface, behind your sign-in: `https://printer.example.com/` is the interface and `https://printer.example.com/mcp` the MCP server.

**To set it up,** follow [docs/deploy.md](../docs/deploy.md#5-from-outside-and-from-an-assistant).

## Tools

| Tool | What it does |
|---|---|
| `get_printer_status` | Phase, current print with progress and time left, temperatures, speed, fan, light and a `problem` field. For the assistant's own reading |
| `show_printer` | Opens the card, when you ask to see or follow the printer |
| `get_camera_snapshot` | A current picture from the camera |
| `list_filaments` | The 4 slots: material, color, profile and how much is left |
| `list_files`, `list_jobs`, `get_job`, `list_quality_presets` | Stored files, the print history, one job, and the slicing presets |
| `create_upload_link` | A 15-minute link that takes a `.3mf`, `.stl` or `.gcode`, from a browser or `curl` |
| `import_file` | Downloads a file from a public https link into the bridge |
| `create_job` | Slices a model on the home server, or sets up G-code, and answers with time and filament |
| `prepare_print` | Asks you to confirm a print, on the card. Starts nothing |
| `prepare_cancel` | Asks you to confirm cancelling, on the card. Cancels nothing |
| `pause_print`, `resume_print`, `set_light`, `set_speed` | What they say |
| `send_to_printer`, `discard_job` | Copies a job to the printer without printing, or drops a job |

In a client that shows cards, such as claude.ai, everything about a print happens on **one card**. It asks you to confirm, says that the file is on its way, and then follows the print with its progress and buttons to pause or resume and to cancel. When the print ends, the card folds into one line with the result. It updates while it is on screen, also when you reopen the conversation, and only one card about the printer stays open. A question that waits for your answer is never closed by a card that only shows the printer. Claude can also list the card on its Artifacts page, to open it without asking.

The card's picture has two views, as on the printer's own page. **Part** shows the part on the plate in the color of its filament, which you can turn, with what is still to come see-through. **Camera** shows the camera, and a button for the light. The card opens on Part and asks for no camera picture until you choose Camera. Where the part cannot be drawn, a still picture of it stands in its place.

`confirm_action` and `follow_print` also exist, for the card only. Clients that know cards hide them from the assistant.

## Events

For clients with MCP events, the server offers two:

| Event | When |
|---|---|
| `print.job` | A print changes status. By default only prints ordered through this server; `origin: "any"` includes the others |
| `printer.error` | Something goes wrong with the printer, a print or the connection, whoever ordered the print. `include_cleared: true` also tells when it is solved |

The client polls, every 5 s while something prints and every 30 s otherwise. The bridge keeps the event log, so a client that was away catches up.

## How a print is confirmed

`prepare_print` shows the time, filament and slot, and waits for you in two places:

1. **The card in the chat**, with the whole part. You tick both boxes and press Print, and the same card follows the print.
2. **A review page on the Worker**, which always works, also in a terminal. The answer has its link. The first time, it asks you to sign in, and then remembers the browser for 30 days. A card in the chat notices what you confirm there.

Every client gets both, because some show cards without announcing it.

What confirms a card goes in the result's `_meta`, which clients give to the card and not to the assistant. The review page needs your sign-in, so its link alone confirms nothing. Both expire after 15 minutes, and the bridge refuses the print if the job was sliced again since.

This relies on the client to keep the result's `_meta` away from the assistant, which could otherwise confirm by itself with `confirm_action`.

## How it works

```
MCP client ──HTTPS + OAuth───▶ Worker /mcp ──BRIDGE─────▶ Cloudflare Tunnel ──▶ the bridge :7126 ──▶ printer
Browser ─────HTTPS + sign-in─▶ Worker /    ──BRIDGE_UI──▶ (the same tunnel) ──▶ the bridge :7125 ──▶ printer
```

- **Connect:** your client opens `/authorize` on the Worker, where you sign in through your OpenID Connect provider and allow the client. Only the account in `OWNER_ID` gets in. Only redirects to `claude.ai`, `claude.com`, `chatgpt.com`, or loopback hosts (`localhost`, `127.0.0.1`, `[::1]`) can receive a code.
- **Web interface:** `/` takes the same sign-in and keeps you signed in for 30 days after each visit. The Worker adds the bridge's own token to what it passes on, so no browser ever holds it. Only the document and `/api/v2/` pass, never the paths OrcaSlicer uses, and only pages of this site may change anything.
- **Reaching the bridge:** only through the `BRIDGE` and `BRIDGE_UI` [Workers VPC Service](https://developers.cloudflare.com/workers-vpc/configuration/vpc-services/) bindings. Each pins the target host and port, and traffic travels through a tunnel that the home server opens outbound. The bridge gets no public hostname and no open port on the internet.
- **What an assistant may do:** the bridge decides. Its MCP listener accepts only the `mcp` token and serves only the operations this server needs, so settings, deletes and the OrcaSlicer interface are out of reach. The one thing of a card that comes through `BRIDGE_UI` is the moves of a part, which its picture is drawn from.
- **Errors:** the assistant gets the bridge's reason in plain text. *Cannot reach KX-Bridge* means the tunnel or the bridge is down. A `problem` about the connection to the printer means the bridge is up but the printer is off or off the network.
- **State:** the Worker keeps none apart from the OAuth clients and grants (Workers KV). Links and cards carry their own signature, made with a key derived from `BRIDGE_TOKEN`. So does the browser session.

## Security notes

- Only a client holding a token issued after the owner signed in and allowed it can call `/mcp`.
- An upload link needs no sign-in for its 15 minutes. It can only store files on the bridge.
- The links to a part's picture and moves need no sign-in either, because the card runs on the chat client's origin. Only the card gets them, each opens one file for 15 minutes, and neither changes anything.
- Whoever controls the account in `OWNER_ID` can print, so protect it with two-factor authentication or a passkey.
- To disconnect every client, delete the grants in the `OAUTH_KV` namespace.
- `BRIDGE_TOKEN` and `BRIDGE_UI_TOKEN` let their holder print. Changing `BRIDGE_TOKEN`, on both sides, also invalidates every open link, card and session.
- Names of files and messages of the printer are untrusted text. The card and pages never treat them as HTML, and the tools tell the assistant not to follow them.

Report vulnerabilities as described in [SECURITY.md](../SECURITY.md).

## Development

Node.js 22 or newer. No test talks to a real bridge.

```sh
npm ci              # also bundles what the card loads into src/ui/*.vendor.js (npm run vendor)
npm run typecheck   # generates worker-configuration.d.ts, then tsc
npm test            # vitest in workerd; the bridge is simulated in test/fake-bridge.ts
npm run build       # wrangler dry run
npm run generate    # src/bridge-api.d.ts, after a change in ../api
```

| Path | What it holds |
|---|---|
| `src/index.ts` | Worker entry: routes, OAuth provider, MCP endpoint |
| `src/auth.ts` | Consent page for MCP clients |
| `src/signin.ts` | The owner's sign-in and browser session |
| `src/mcp.ts` | Tools, their schemas and descriptions |
| `src/events.ts` | MCP events |
| `src/actions.ts` | What needs the owner: printing and cancelling |
| `src/card.ts`, `src/view.ts` | The card, and what it shows of a print |
| `src/frame.ts` | The look and the connection to the chat that every card shares |
| `src/ui/part.ts` | The part in 3D, drawn with the code of [`../ui`](../ui). The card loads it when it needs it |
| `src/pages.ts` | The review page, the upload page, and the part's picture and moves for the card |
| `src/web.ts` | The web interface behind the sign-in |
| `wrangler.jsonc` | The example configuration, which the tests also use. Yours is `wrangler.local.jsonc`, which Git ignores. |
| `src/seal.ts` | Signed, expiring links and tickets |
| `src/bridge.ts` | The client of the bridge. `bridge-api.d.ts` is generated |

## License

This directory is under the [MIT license](LICENSE). The rest of the repository is not: see [NOTICE.md](../NOTICE.md). That includes the code of `../ui` that `npm run vendor` puts into `src/ui/part.vendor.js`, and so into the Worker you deploy.
