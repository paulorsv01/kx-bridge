# Our own auto-update

Upstream's updater is replaced, not ported:
- It checks hard-coded Gitea URLs across the stable, nightly, dev and testing channels.
- Its "apply" always returns 400, but the UI shows "restarting" anyway (`bridge_endpoints.py:2404-2612`, `web/themes/default/app.js:2740-2767`).
- The 0.9.x button also broke 1.0 installs (gitea report, "Known regressions").

The fork has **one channel (stable)**, releases on **its own GitHub**, and **never replaces its own binary**.

## 1. Releases (fork side)

- Branch `main`. There are no `nightly` or `testing` branches or channels.
- A release is a GitHub Release on `paulorsv01/kx-bridge` with tag `vX.Y.Z` (semver). Drafts and prereleases (`-rc.N`) are never offered by the update check.
- `.github/workflows/release.yml` runs on the tag push:
  1. Every check of `check.yml`: Rust, UI, and `nix flake check`, which builds the packages and starts the service in a virtual machine. No real printer.
  2. The tag must be on `main`, match the version in `rust/Cargo.toml` and have a section in `CHANGELOG.md`, which becomes the release notes.
  3. Attach `kx-bridge-X.Y.Z-x86_64-linux.tar.gz` with `SHA256SUMS`. These are for `standalone` installs, since Nix builds from source.
  4. Open the server-config bump PR (section 3). This needs the secret `DEPLOY_TOKEN`: a fine-grained PAT with Contents and Pull requests write on `owner/server-config` only. It is the only write credential in this design.
- Version ordering follows semver precedence: `0.9.29 < 1.0.0-rc1 < 1.0.0-rc2 < 1.0.0 < 2.0.0`. Port upstream's ordering tests as table tests (`tests/test_update_version_parse.py:30-98`). Delete the channel tests (`tests/test_update_check.py`).
- The Rust bridge starts at **2.0.0**, so it sorts above every upstream 1.0.0-rc and the future 1.0.0. The upstream image `:latest` is currently 1.0.0-rc2 (gitea report). This is decision D9 in the README.

## 2. Update check (bridge side)

- A background task checks `GET https://api.github.com/repos/paulorsv01/kx-bridge/releases/latest` 5 minutes after startup and every 6 hours after that. `POST /api/v2/system/update/check` triggers it on demand, at most once per 60 s. The result is cached in SQLite, and `GET /api/v2/system/update` reads only the cache.
- **The repository is private, so the check needs a token.** It uses a fine-grained, read-only token scoped to `paulorsv01/kx-bridge` (Contents: read, Metadata: read), passed as a systemd credential. Without one, `check_error.code = no_token`, and the UI shows "update check not configured". It is never shown as an error toast. The token never leaves the bridge.
- The response is `UpdateStatus` (openapi): `current_version`, `install_mode`, `latest {version, tag, published_at, notes_markdown, html_url}`, `update_available`, `checked_at`, `check_error`, `apply {mode, instructions, pipeline_pr_url}`.
- `install_mode` is fixed at build time:
  - `nix` when built by the flake;
  - `standalone` for the release tarball;
  - `dev` for `cargo run`. A dev build skips the check entirely.

## 3. Applying an update on home-server (install_mode `nix`)

**The bridge never downloads or replaces a binary.** On NixOS the binary lives in the read-only Nix store. The only path that changes what runs is the existing server-config pipeline (`server-config/README.md`, "Deploy a change"; `modules/update.sh`):

```
kx-bridge tag vX.Y.Z
   └─▶ release workflow opens PR on owner/server-config: bump the kx-bridge input in flake.lock
         └─▶ server-config CI (check.yml) builds the host config with the new bridge
               └─▶ the owner lands it on main as an SSH-signed commit
                     └─▶ server-update.timer (every 5 min): verify signature → CI success for that exact commit → nixos-rebuild switch
                           └─▶ systemd restarts kx-bridge; NixOS generations give rollback
```

What this requires in server-config:

1. The fork is a **flake input**, pinned in server-config's `flake.lock`, which puts the bridge version in the repository the updater follows. Today the printer image digest lives in the host's private `/etc/nixos`, which the updater never changes (`update.sh` updates only the `server` input).

   ```nix
   inputs.kx-bridge = {
     url = "github:paulorsv01/kx-bridge";
     inputs.nixpkgs.follows = "nixpkgs";
   };
   ```

2. `modules/3d-printer.nix` stops running the upstream OCI image and uses the fork's NixOS module (`nix/module.nix`). The service runs as the existing `printer` user, because `/var/lib/3d-printer` is closed to others and the first start imports the upstream print history from there once (scope item 43a). The LAN firewall range 7125-7130 (`modules/access.nix`) can shrink to 7125.

   ```nix
   imports = [ kx-bridge.nixosModules.default ];
   services.kx-bridge = {
     enable = true;
     settings = {
       printer.host = "<printer address>";
       legacy_data_dir = "/var/lib/3d-printer/data";
     };
     credentials = {
       ui-token = "/etc/server-config/kx-bridge/ui-token";
       mcp-token = "/etc/server-config/kx-bridge/mcp-token";
       client-cert = "/etc/server-config/kx-bridge/client.crt";
       client-key = "/etc/server-config/kx-bridge/client.key";
       github-token = "/etc/server-config/kx-bridge/github-token";
     };
   };
   systemd.services.kx-bridge.serviceConfig = { DynamicUser = false; User = "printer"; };
   ```

3. **The fork is private, so Nix needs read access** on the host (for `nixos-rebuild`) and in server-config CI. Decision D8 in the README is the first option:
   - a fine-grained read-only token in `nix.conf` `access-tokens` via `!include` of a root-only file on the host, and as an Actions secret in server-config. This contradicts the README's "GitHub needs no login credentials for the host";
   - a public fork. The code is GPLv3 and upstream is public, so there are no secrets, but the owner chose private;
   - the discord-bot pattern: a self-hosted deployment runner builds from the private checkout (`modules/discord-bot.nix`, `modules/github-runners.nix`). It needs no host token, but the binary sits outside the Nix store and has no generation rollback.
4. **Signed commits only.** `update.sh` runs `git verify-commit` against `/etc/nixos/allowed_signers`. A bump commit authored by a bot, or merged with GitHub's web "merge" button, is not signed by the owner's key and **will not deploy**. The owner lands the bump locally with a signed commit (the PR body has the command: a signed cherry-pick, then push). This keeps "I handle merges" true.

The bridge's part:
- It shows `apply.mode = "pipeline"`, `instructions` ("Merge the server-config bump PR with a signed commit; home-server applies it within ~5 minutes after CI passes"), and `pipeline_pr_url` when the release workflow recorded one. It finds the URL through the same read-only GitHub API, looking for an open PR in server-config whose head branch is `kx-bridge/vX.Y.Z`.
- After the switch, the new process reports the new `current_version`, and `update_available` becomes false on the next check.

## 4. Standalone and dev

- `standalone`: `apply.mode = "manual"`, with a link to the release asset and `SHA256SUMS`. No self-update in v1. Windows and ARM binaries are out of scope.
- `dev`: `apply.mode = "none"` and no check.

## 5. UI

Settings → System shows:

| State | Shows |
|---|---|
| no token | "Update check not configured" (muted), plus the version |
| checking / checked | current version, last check time, "Check now" |
| update available | latest version, release date, rendered notes (Markdown without raw HTML), and the action for the mode: link to the bump PR (pipeline) or download link (manual) |
| check error | the error text, inline, with retry. Never a toast storm (ui-config report #6, #7). |

A small header dot appears when `update_available` is true. Nothing is installed from the browser.

## 6. MCP

`GET /api/v2/system/update` is tagged `mcp`, so the Worker can answer "is there a bridge update?". Nothing on the MCP side can apply an update.

## 7. Tests

| Test | Catches |
|---|---|
| Version ordering table (port of upstream) | rc vs final mis-ordering |
| `releases/latest` fixture with a draft/prerelease → not offered | offering prereleases on stable |
| No token → `no_token`, no network call | crashes or retries when unconfigured |
| GitHub 5xx/timeout → cached status kept, `check_error` set | UI hanging on GitHub (upstream took 5.8 s inline, `api/fixtures/live-0.9.29/index.json`) |
| `install_mode=nix` → `apply.mode=pipeline` and no code path that writes the binary | self-replacement regression |
