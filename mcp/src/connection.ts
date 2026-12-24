import { env } from "cloudflare:workers";
import { Bridge } from "./bridge";

export const defaultBridge = () => new Bridge(env.BRIDGE, env.BRIDGE_TOKEN);

export const origin = () => new URL(env.MCP_RESOURCE).origin;
