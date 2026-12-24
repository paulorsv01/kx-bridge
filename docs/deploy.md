# Putting it on the air

How to run KX-Bridge at home, step by step. Each part ends with a way to see that it works. Do them in order and stop where you have what you need.

| Part | What you get | |
|---|---|---|
| [1. The printer](#1-the-printer) | A printer the bridge can talk to | needed |
| [2. The server](#2-the-server) | The bridge as a service, on [NixOS](#2a-nixos) or [another Linux](#2b-another-linux) | needed |
| [3. First check](#3-first-check) | The interface in a browser on your network | needed |
| [4. OrcaSlicer](#4-orcaslicer) | Upload and print from OrcaSlicer | optional |
| [5. From outside and from an assistant](#5-from-outside-and-from-an-assistant) | The interface on the internet behind your sign-in, and the MCP server | optional |
| [6. Connect an assistant](#6-connect-an-assistant) | Claude, Claude Code or ChatGPT | optional, needs 5 |
| [7. Backups](#7-backups), [8. Updates](#8-updates), [9. Undoing it](#9-undoing-it) | | |

**You need:**
- an Anycubic Kobra X;
- an x86-64 Linux server on the same network, always on;
- a copy of Anycubic Slicer Next, for one certificate.

**Part 5 also needs** a Cloudflare account with a domain in it, an OpenID Connect provider to sign in with, and Node.js 22 or newer on the computer you deploy from.

In the examples, `192.168.1.50` is the printer, `printer.example.com` is your address on the internet, and you replace what is in `<angle brackets>`.

> **Never open the bridge's ports to the internet**, not in the router and not with a public hostname on a tunnel. Whoever has a token can move and heat the printer. Part 5 is the way in from outside.

## 1. The printer

1. **Turn on LAN mode** in the settings on the printer's screen.
2. **Give it a fixed address**: a DHCP reservation in your router. The bridge does not search for the printer.
3. **Check from the server** that it answers:

   ```sh
   curl -s http://192.168.1.50:18910/info
   ```

   It prints JSON. With no answer, the printer is off, LAN mode is off, the address is wrong, or the two are on networks that cannot see each other. The bridge needs the printer's TCP ports 9883, 18088 and 18910.

4. **Get the client certificate and its key.** The printer only accepts a client that has the ones of Anycubic's own slicer. They are the same in every installation of Anycubic Slicer Next, as PEM text inside the program. In the Windows version they are in `cloud_mqtt.dll`: search it for `BEGIN CERTIFICATE` and `PRIVATE KEY`. They belong to Anycubic, so this repository does not have them.

   Save each block with its `BEGIN` and `END` lines, as `client.crt` and `client.key`, and check them:

   ```sh
   openssl x509 -in client.crt -noout -subject          # CN=AnycubicSlicer
   openssl x509 -in client.crt -noout -pubkey | openssl sha256
   openssl pkey -in client.key -pubout | openssl sha256 # the same as the line before
   ```

**It works when** `/info` answers and the last two lines show the same value.

## 2. The server

### The secrets

The same on every Linux. Run this on the server, in the directory with the two files of part 1. The directory is only for root, and systemd hands the service private copies.

```sh
sudo install -d -m 700 /etc/kx-bridge
openssl rand -hex 32 | sudo install -m 600 /dev/stdin /etc/kx-bridge/ui-token
openssl rand -hex 32 | sudo install -m 600 /dev/stdin /etc/kx-bridge/mcp-token
sudo install -m 600 client.crt client.key /etc/kx-bridge/
rm client.crt client.key
```

- `ui-token` opens the interface and the whole API. It is also OrcaSlicer's API key.
- `mcp-token` opens only the port for the MCP server. The bridge needs it even if you skip part 5.

On NixOS, `nix-shell -p openssl` gives you `openssl`.

### 2a. NixOS

The flake has the package, the slicer and a module with a sandboxed service.

1. **Add the flake and its module** to your configuration:

   ```nix
   {
     inputs = {
       nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.11";
       kx-bridge.url = "github:<owner>/kx-bridge";
     };

     outputs = { nixpkgs, kx-bridge, ... }: {
       nixosConfigurations.<server> = nixpkgs.lib.nixosSystem {
         system = "x86_64-linux";
         modules = [ ./configuration.nix ./printer.nix kx-bridge.nixosModules.default ];
       };
     };
   }
   ```

   If the repository is private, Nix needs a read-only token for it, in `access-tokens` of `nix.conf`.

2. **Write `printer.nix`:**

   ```nix
   {
     services.kx-bridge = {
       enable = true;
       settings.printer.host = "192.168.1.50";
       credentials = {
         ui-token = "/etc/kx-bridge/ui-token";
         mcp-token = "/etc/kx-bridge/mcp-token";
         client-cert = "/etc/kx-bridge/client.crt";
         client-key = "/etc/kx-bridge/client.key";
       };
     };
     # The interface and OrcaSlicer. Port 7126 stays closed.
     networking.firewall.allowedTCPPorts = [ 7125 ];
   }
   ```

   `settings` takes every option of [`kx-bridge.example.toml`](../rust/crates/kx-server/kx-bridge.example.toml). The module sets the paths, ffmpeg and the slicer by itself.

3. **Apply it.** The first time compiles the bridge and downloads the slicer.

   ```sh
   sudo nixos-rebuild switch --flake .#<server>
   ```

Continue with [part 3](#3-first-check).

### 2b. Another Linux

These steps use Debian and Ubuntu package names. The slicer was tested on Ubuntu 24.04 with these libraries.

1. **Install ffmpeg and the libraries of the slicer:**

   ```sh
   sudo apt install ffmpeg libgtk-3-0t64 libwebkit2gtk-4.1-0 libsecret-1-0 \
     libgl1 libegl1 libglu1-mesa libglx-mesa0 libgl1-mesa-dri libopengl0 \
     libgstreamer1.0-0 libgstreamer-plugins-base1.0-0 \
     libdbus-1-3 libudev1 libfontconfig1 libxkbcommon0
   ```

2. **Install the slicer.** The presets were made for one build of OrcaSlicer, `2.4.2-kx1` of OrcaSlicer-KX. [`nix/orca-slicer-kx.nix`](../nix/orca-slicer-kx.nix) pins its address and checksum, and these are the same:

   ```sh
   curl -fLo orca.AppImage https://gitea.it-drui.de/viewit/OrcaSlicer-KX/releases/download/v2.4.2-kx1/OrcaSlicer-KX-Linux-x86_64.AppImage
   echo "2ae23f2f2fd312a1597609bc9b3e8e8f3a54156b05a4cb51bae5f6efb4d6f81d  orca.AppImage" | sha256sum -c
   chmod +x orca.AppImage
   ./orca.AppImage --appimage-extract > /dev/null
   sudo mv squashfs-root /opt/orca-slicer-kx
   sudo chown -R root:root /opt/orca-slicer-kx
   /opt/orca-slicer-kx/AppRun --help | head -3
   ```

   The last command prints the version. Otherwise it names the library that is missing.

3. **Install the bridge.** Take `kx-bridge-<version>-x86_64-linux.tar.gz` and `SHA256SUMS` from the repository's releases:

   ```sh
   sha256sum -c SHA256SUMS
   sudo tar -xzf kx-bridge-<version>-x86_64-linux.tar.gz -C /opt --no-same-owner
   sudo ln -sfn /opt/kx-bridge-<version>-x86_64-linux /opt/kx-bridge
   /opt/kx-bridge/kx-bridge --version
   ```

   The binary is built on GitHub's `ubuntu-latest`. If the last command complains about `GLIBC`, your distribution is older than that.

   In that case, or if there is no release yet, build the archive yourself on x86-64 Linux with Node.js and [rustup](https://rustup.rs). Clone the repository, run `export KX_INSTALL_MODE=standalone name=kx-bridge-<version>-x86_64-linux` in it, and then the commands of the step "Build the archive" in [`release.yml`](../.github/workflows/release.yml).

4. **Write the configuration.** It holds no secret, and the service must be able to read it:

   ```sh
   sudo install -m 644 /opt/kx-bridge/kx-bridge.example.toml /etc/kx-bridge.toml
   sudoedit /etc/kx-bridge.toml
   ```

   Change these four values and leave the rest:

   | Section | Line |
   |---|---|
   | (top) | `ui_file = "/opt/kx-bridge/index.html"` |
   | `[printer]` | `host = "192.168.1.50"` |
   | `[slicer]` | `binary = "/opt/orca-slicer-kx/AppRun"` |
   | `[slicer]` | `presets_dir = "/opt/kx-bridge/presets"` |

5. **Write the service**, `/etc/systemd/system/kx-bridge.service`. Keep the name: the paths of the secrets in the configuration contain it. The sandbox is the one of [`nix/module.nix`](../nix/module.nix).

   ```ini
   [Unit]
   Description=KX-Bridge
   Wants=network-online.target
   After=network-online.target

   [Service]
   ExecStart=/opt/kx-bridge/kx-bridge --config /etc/kx-bridge.toml
   # systemd reads the files as root and hands the service private copies.
   LoadCredential=ui-token:/etc/kx-bridge/ui-token
   LoadCredential=mcp-token:/etc/kx-bridge/mcp-token
   LoadCredential=client-cert:/etc/kx-bridge/client.crt
   LoadCredential=client-key:/etc/kx-bridge/client.key
   DynamicUser=yes
   StateDirectory=kx-bridge
   StateDirectoryMode=0700
   Restart=on-failure
   RestartSec=10s
   # Slicing uses every core for a while. The rest of the server comes first.
   CPUWeight=50
   CapabilityBoundingSet=
   LockPersonality=yes
   NoNewPrivileges=yes
   PrivateDevices=yes
   PrivateTmp=yes
   ProtectClock=yes
   ProtectControlGroups=yes
   ProtectHome=yes
   ProtectHostname=yes
   ProtectKernelLogs=yes
   ProtectKernelModules=yes
   ProtectKernelTunables=yes
   ProtectProc=invisible
   ProtectSystem=strict
   RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX
   RestrictNamespaces=yes
   RestrictRealtime=yes
   SystemCallArchitectures=native
   SystemCallFilter=@system-service
   SystemCallFilter=~@privileged
   UMask=0077

   [Install]
   WantedBy=multi-user.target
   ```

6. **Start it:**

   ```sh
   systemd-analyze verify /etc/systemd/system/kx-bridge.service
   sudo systemctl daemon-reload
   sudo systemctl enable --now kx-bridge
   ```

7. **If the server has a firewall**, let your network reach TCP port 7125. Port 7126 only listens on the server itself.

## 3. First check

1. **On the server**, ask the bridge how it is. This needs no token.

   ```sh
   curl -s http://127.0.0.1:7125/api/v2/health
   ```

   `"link":"online"` means that it talks to the printer. It can take a few seconds after the start.

2. **From another computer**, open `http://<server>:7125` and enter the token that `sudo cat /etc/kx-bridge/ui-token` prints. The browser remembers it. On your network this is plain HTTP, so use a network you trust.
3. **Look at the panel**: temperatures, filament slots and the camera.
4. **Slice something small** and stop before Print. This tests the slicer and touches nothing on the printer.

**It works when** all four do. If not, the reason is in the log: `journalctl -u kx-bridge -e`.

| What you see | What it means |
|---|---|
| The service stops at once, and the log names a file | A secret is missing, empty or too short, or the configuration has a mistake |
| `printer link down` with `unreachable` | The printer is off, LAN mode is off, or the address is wrong. Repeat step 3 of [part 1](#1-the-printer). |
| `printer link down` with `tls_failed` and `the printer certificate changed` | The bridge remembers the printer's certificate from the first connection, and this is another one. If you changed the printer or its firmware, delete `/var/lib/kx-bridge/printer-certificate.sha256` and restart the service. |
| `printer link down` with `session_dropped`, again and again | The printer closes the connection. It may refuse the client certificate, or another program may be connected to it. Run one bridge per printer, and close Anycubic Slicer Next. |
| `printer link down` with `credentials_rejected` | If the configuration sets `username` and `password_file`, remove them. The bridge then reads the current ones from the printer. |
| Health works on the server and not from another computer | The firewall of the server |
| The browser says that the token is wrong | That is the `mcp-token`, or a part of the token is missing |
| Settings → System says that the slicer was not found | `slicer.binary` in the configuration |
| Slicing fails | `slicer output` in the log. Outside NixOS, repeat the last command of step 2 in [2b](#2b-another-linux). |
| No camera picture, everything else works | `camera pipeline down` in the log. Outside NixOS, check that ffmpeg is at the path in the configuration. |

## 4. OrcaSlicer

1. **Choose the printer** Anycubic Kobra X.
2. **Open its connection settings** and enter:

   | Field | Value |
   |---|---|
   | Host type | Klipper |
   | Address | `<server>:7125`, always with the port |
   | API key | the `ui-token` |

3. **Press Test.**
4. **For filament sync**, turn on "Use printer agents" in Preferences → Developer and choose Moonraker as the printer agent. Uploading and printing work without it.

**It works when** Test succeeds and the Device tab shows the interface. Send a file with Upload to try it without printing. **Print starts the print at once**: that click is your confirmation that the bed is clear.

## 5. From outside and from an assistant

This puts a Cloudflare Worker, [`mcp/`](../mcp), at an address of yours. It serves the interface at `https://printer.example.com/` and the MCP server at `https://printer.example.com/mcp`, both only for your account.

```
browser, assistant ──▶ Worker ──▶ two VPC services ──▶ tunnel ──▶ the bridge
                       sign-in    7125 and 7126        opened by the server
```

The server opens the tunnel from the inside, so no port of yours is open to the internet. Workers VPC is in beta.

### 5a. The sign-in

Any OpenID Connect provider works if it has the authorization code flow with PKCE and is on the internet. Google's is one.

1. **Register an application** (a "web" client) with the provider. The redirect URI is `https://printer.example.com/auth/callback`.
2. **Keep three things:** the client id, the client secret if there is one, and the issuer. The issuer is the value of `issuer` in the provider's discovery document:

   ```sh
   curl -s https://auth.example.com/.well-known/openid-configuration
   ```

   Copy it exactly. The Worker adds `/.well-known/openid-configuration` to it, so an issuer that ends in `/` may not work. A provider that takes the client secret only in the `Authorization` header does not work either: the Worker sends it in the body (`client_secret_post`).

**A login that is not OpenID Connect**, such as GitHub's, does not work directly. It is plain OAuth, with no discovery document and no ID token, so the Worker cannot tell who signed in. Put an OpenID Connect provider in between that offers that login: Dex, Keycloak and Authentik can all do it with GitHub. The Worker then only knows the one in between, and `OWNER_ID` is the id you have there.

Protect the account you sign in with, with a passkey or a second factor. Whoever has it can print.

### 5b. The tunnel

On the computer you deploy from:

1. **Get the code and sign in to Cloudflare:**

   ```sh
   git clone https://github.com/<owner>/kx-bridge
   cd kx-bridge/mcp
   npm ci
   npx wrangler login
   cp wrangler.jsonc wrangler.local.jsonc
   ```

   Git ignores `wrangler.local.jsonc`. It holds your values, and `npm run deploy` reads it. With more than one Cloudflare account, also run `export CLOUDFLARE_ACCOUNT_ID=<account id>`.

2. **Create the tunnel** in the [Cloudflare dashboard](https://one.dash.cloudflare.com/), under Zero Trust → Networks: a Cloudflared tunnel with the name `kx-bridge`. Wrangler's own sign-in has no permission for tunnels. Keep two things:

   - the tunnel id, from the tunnel's page;
   - the token: the long text that begins with `eyJ`, in the command that installs a connector.

   **Add no public hostname**: it would go around the sign-in.

3. **Run the connector on the server.** It needs outbound UDP port 7844.

   On NixOS, save the token as `/etc/kx-bridge/tunnel-token`, for root only, and add this to `printer.nix`. The file then begins with `{ lib, pkgs, ... }:`.

   ```nix
   systemd.services.kx-bridge-tunnel = {
     description = "Cloudflare Tunnel to KX-Bridge";
     wantedBy = [ "multi-user.target" ];
     wants = [ "network-online.target" ];
     after = [ "network-online.target" ];
     serviceConfig = {
       ExecStart = "${lib.getExe pkgs.cloudflared} tunnel --no-autoupdate run --token-file %d/token";
       LoadCredential = "token:/etc/kx-bridge/tunnel-token";
       DynamicUser = true;
       Restart = "on-failure";
       RestartSec = "10s";
     };
   };
   ```

   On another Linux, [install `cloudflared`](https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/downloads/) and let it make its own service:

   ```sh
   sudo cloudflared service install <tunnel token>
   ```

**It works when** the dashboard shows the tunnel as healthy.

### 5c. The two VPC services

Each one lets the Worker reach one port of the server through the tunnel, and nothing else.

```sh
npx wrangler vpc service create kx-bridge --type http \
  --tunnel-id <tunnel id> --ipv4 127.0.0.1 --http-port 7126
npx wrangler vpc service create kx-bridge-ui --type http \
  --tunnel-id <tunnel id> --ipv4 127.0.0.1 --http-port 7125
```

Each prints an id for the next step.

### 5d. Configure and deploy

1. **Edit `wrangler.local.jsonc`:**

   | Key | Value |
   |---|---|
   | `routes[0].pattern` | `printer.example.com`. The domain must be in the same Cloudflare account. |
   | `vpc_services`, `BRIDGE` | the id of `kx-bridge`, port 7126 |
   | `vpc_services`, `BRIDGE_UI` | the id of `kx-bridge-ui`, port 7125 |
   | `vars.MCP_RESOURCE` | `https://printer.example.com/mcp` |
   | `vars.OIDC_ISSUER`, `vars.OIDC_CLIENT_ID` | from 5a |
   | `vars.OWNER_ID` | leave `0` for now. Nobody can sign in. |

2. **Set the secrets** before the first deploy, so the Worker never runs without them. Each command asks for the value, and the first one asks to create the Worker: answer yes.

   ```sh
   npx wrangler secret put BRIDGE_TOKEN --config wrangler.local.jsonc        # the mcp-token
   npx wrangler secret put BRIDGE_UI_TOKEN --config wrangler.local.jsonc     # the ui-token
   npx wrangler secret put OIDC_CLIENT_SECRET --config wrangler.local.jsonc  # only if the provider gives one
   ```

3. **Deploy.** The first time also creates the KV namespace for the connections of assistants, and the DNS record and certificate of your domain.

   ```sh
   npm run deploy
   ```

4. **Find your account's id.** Open `https://printer.example.com/` and sign in. The page refuses you and shows the id of your account. Put it in `OWNER_ID`, in quotes, and run `npm run deploy` again.

**It works when** the same address now shows the interface without asking for a token, and this answers `401`:

```sh
curl -s -o /dev/null -w '%{http_code}\n' https://printer.example.com/mcp
```

| What you see | What it means |
|---|---|
| The sign-in server did not answer as expected | `OIDC_ISSUER`, `OIDC_CLIENT_ID` or the client secret |
| The provider complains about the redirect | The redirect URI there is not exactly `https://printer.example.com/auth/callback` |
| Cannot reach the printer's server | The tunnel or the bridge is down, or the id of `BRIDGE_UI` is wrong |
| The interface asks for a token | `BRIDGE_UI_TOKEN` is not the `ui-token` |
| An assistant says that KX-Bridge refused the token | `BRIDGE_TOKEN` is not the `mcp-token` |
| An assistant reports `forbidden` for everything | The two tokens are swapped, or the two VPC services |

`npx wrangler tail --config wrangler.local.jsonc` shows the Worker's errors as they happen.

Cloudflare limits how large an upload may be, 100 MB on its free plan. Upload larger files from your own network.

## 6. Connect an assistant

- **Claude** (web, desktop and mobile): Settings → Connectors → Add custom connector, with the address `https://printer.example.com/mcp`. Then click Connect.
- **Claude Code:** run this, then `/mcp` inside Claude Code to sign in.

  ```sh
  claude mcp add --transport http printer https://printer.example.com/mcp
  ```

- **ChatGPT:** add a custom MCP connector with the same address. Choose OAuth, with dynamic registration.

Each one opens a page of yours, where you sign in and allow it. Other clients work only if they run on your own computer, because the Worker sends its codes only to Claude, ChatGPT and `localhost`.

**It works when** you ask "How is the printer?" and get its state and temperatures. [`mcp/README.md`](../mcp/README.md) has what an assistant can do, and how you confirm a print.

## 7. Backups

| What | Where |
|---|---|
| Jobs, history, preferences, filament profiles and stored files | `/var/lib/kx-bridge` on the server |
| Tokens and the client certificate | `/etc/kx-bridge` on the server |
| The configuration | `/etc/kx-bridge.toml`, or your NixOS configuration |
| The Worker's configuration | `mcp/wrangler.local.jsonc` where you deploy from |

`/var/lib/kx-bridge` is a link to `/var/lib/private/kx-bridge`, so archive that one. Stop the bridge first, when nothing is printing, so the database is whole.

```sh
sudo systemctl stop kx-bridge
sudo sh -c 'umask 077 && tar -czf /root/kx-bridge-backup.tar.gz -C / var/lib/private/kx-bridge etc/kx-bridge'
sudo systemctl start kx-bridge
```

The archive contains the tokens and the key, so keep it private.

**To restore**, install the bridge as in part 2, then:

```sh
sudo systemctl stop kx-bridge
sudo rm -rf /var/lib/private/kx-bridge
sudo tar -xzf /root/kx-bridge-backup.tar.gz -C /
sudo systemctl start kx-bridge
```

**It works when** the interface shows your files and history.

## 8. Updates

Update when nothing is printing, and make a backup first: an older version may not read the data of a newer one. Read the changes in [`CHANGELOG.md`](../CHANGELOG.md). When a version changes both the bridge and the Worker, update the bridge first.

**The bridge on NixOS:**

```sh
nix flake update kx-bridge
sudo nixos-rebuild switch --flake .#<server>
```

This takes the newest commit. To stay on releases, put the tag in the address of the input: `github:<owner>/kx-bridge/v<version>`. To go back, run `sudo nixos-rebuild switch --rollback`.

**The bridge from the archive:** repeat step 3 of [2b](#2b-another-linux) with the new version, then run `sudo systemctl restart kx-bridge`. To go back, point the link `/opt/kx-bridge` at the old directory and restart.

**The slicer** goes with the bridge. NixOS takes care of it. Elsewhere, compare the version in `/opt/kx-bridge/presets/manifest.json` with the one you have. If it changed, move `/opt/orca-slicer-kx` away and repeat step 2 of [2b](#2b-another-linux) with the address and checksum of the new version.

**The Worker**, in `mcp/`:

```sh
git pull
npm ci
npm run deploy
```

Compare `wrangler.jsonc` with your `wrangler.local.jsonc` when the new version changed it. To go back, run `npx wrangler rollback --config wrangler.local.jsonc`.

**It works when** Settings → System shows the new version, and the check of part 5 still answers `401`.

**To be told of new versions** in Settings → Updates, give the bridge a read-only GitHub token (Contents and Metadata of the repository) in `/etc/kx-bridge/github-token`:
- **On NixOS,** set `services.kx-bridge.credentials.github-token = "/etc/kx-bridge/github-token";`.
- **Elsewhere,** add `LoadCredential=github-token:/etc/kx-bridge/github-token` to the service, remove the `#` before `github_token_file` in `/etc/kx-bridge.toml`, and restart.

[update.md](update.md) has how that check works, and how a release can open a pull request on the repository with your server's configuration.

## 9. Undoing it

**A new token.** If one leaked, write a new one as in [part 2](#the-secrets) and restart the service. Then set it on the Worker with the `secret put` command of 5d, and in OrcaSlicer if it was the `ui-token`. A new `mcp-token` also ends every session in a browser and every open link.

**The Worker and the tunnel**, in `mcp/`:

1. Remove the connector in each assistant, and the application at your sign-in provider.
2. Delete the Worker, the services, the storage and the tunnel. The lists show the ids and names.

   ```sh
   npx wrangler delete --config wrangler.local.jsonc
   npx wrangler vpc service list
   npx wrangler vpc service delete <service id>        # both
   npx wrangler kv namespace list
   npx wrangler kv namespace delete --namespace-id <namespace id>
   ```

3. Stop the connector on the server: remove `kx-bridge-tunnel` from `printer.nix`, or run `sudo cloudflared service uninstall`. Then delete the tunnel in the dashboard.

**The bridge on NixOS:** remove `printer.nix` and the module, and rebuild.

**The bridge elsewhere:**

```sh
sudo systemctl disable --now kx-bridge
sudo rm /etc/systemd/system/kx-bridge.service /etc/kx-bridge.toml /opt/kx-bridge
sudo rm -r /opt/kx-bridge-*-x86_64-linux /opt/orca-slicer-kx
sudo systemctl daemon-reload
```

**The data**, on both. This deletes the history, the stored files, the tokens and the key:

```sh
sudo rm -rf /var/lib/private/kx-bridge /var/lib/kx-bridge /etc/kx-bridge
```

The files on the printer stay there. Turn off LAN mode on its screen if you no longer need it.
