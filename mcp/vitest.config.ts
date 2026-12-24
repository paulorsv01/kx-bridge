import { cloudflareTest } from "@cloudflare/vitest-plugin";
import { defineConfig } from "vitest/config";

export default defineConfig({
  // A file's first request also compiles the whole Worker.
  test: { testTimeout: 30_000 },
  // The BRIDGE VPC Service is remote-only; tests use a simulated bridge instead.
  plugins: [
    cloudflareTest({
      wrangler: { configPath: "./wrangler.jsonc" },
      remoteBindings: false,
      miniflare: {
        bindings: {
          BRIDGE_TOKEN: "test-bridge-token",
          BRIDGE_UI_TOKEN: "test-ui-token",
          OIDC_ISSUER: "https://auth.example.com",
          OIDC_CLIENT_ID: "printer",
          OWNER_ID: "42",
        },
      },
    }),
  ],
});
