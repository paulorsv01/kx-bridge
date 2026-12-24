import { env } from "cloudflare:workers";
import { Bridge } from "./bridge";

export const defaultBridge = () => new Bridge(env.BRIDGE, env.BRIDGE_TOKEN);

/** The bridge's web interface, for what its MCP listener does not serve. */
export const webBridge = () => new Bridge(env.BRIDGE_UI, env.BRIDGE_UI_TOKEN);

export const origin = () => new URL(env.MCP_RESOURCE).origin;
