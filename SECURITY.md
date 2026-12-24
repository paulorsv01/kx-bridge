# Security policy

KX-Bridge runs a machine that heats and moves, so security reports get priority. This covers the whole repository: the bridge, its interface and the MCP server.

## Reporting a vulnerability

Please **do not open a public issue**. Report it privately through GitHub's private vulnerability reporting on this repository.

Include what an attacker needs, what they can reach, and the steps to reproduce. Never include real tokens. The best reproduction runs against the simulated printer (`cargo run -p kx-server --example demo`) or the simulated bridge (`mcp/test/fake-bridge.ts`).

## What is in scope

**The bridge and its interface**
- Using the API without a token, or doing more with the MCP token than its port allows
- Starting a print without the confirmation of a person
- Reading a token, the printer's credentials or the address of the camera through the API or the log
- A file or a printer message that runs code in the bridge or in the browser, or reaches files outside the data directory

**The MCP server**
- Getting an OAuth code or token to a redirect outside the allowed hosts
- Signing in as the owner with another account of the provider, or connecting a client without the owner's consent
- Starting or cancelling a print without the owner confirming it, including with a forged, expired or reused link or card
- Getting a card's ticket into text the assistant reads
- Reaching the bridge through the Worker without a valid session or token

**Out of scope:** the printer's own firmware, which gives its credentials to anyone on its network ([docs/protocol.md](docs/protocol.md#3-credentials-http-18910)), OrcaSlicer, Cloudflare's services, and attacks that need root on the server or the owner's Cloudflare account.

## If you run it

- Never open the bridge's ports to the internet, and never give its tunnel a public hostname. From outside, only the MCP server should reach it, through its two VPC services.
- On the home network the bridge speaks plain HTTP. Use a network you trust.
- To cut every connection of an assistant, delete the grants in the `OAUTH_KV` namespace, or delete the Worker. [docs/deploy.md](docs/deploy.md#9-undoing-it) has how to change a token.
