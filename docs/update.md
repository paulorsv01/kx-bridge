# Releases and updates

How a new version is published, how the bridge finds out and how it reaches the home server. **The bridge never replaces its own binary.** There is one channel, stable, and one branch, `main`.

## 1. Releases

A release is a tag `vX.Y.Z` on `main`. [`release.yml`](../.github/workflows/release.yml) runs when it is pushed:

1. **Every check** of [`check.yml`](../.github/workflows/check.yml): Rust, the interface, and `nix flake check`, which builds the packages and starts the service in a virtual machine. No real printer.
2. **The tag** must be on `main`, match the version in `rust/Cargo.toml` and have a section `## [X.Y.Z]` in `CHANGELOG.md`, which becomes the release notes.
3. **The GitHub release** gets `kx-bridge-X.Y.Z-x86_64-linux.tar.gz` and `SHA256SUMS`. The archive has the binary, the interface, the presets, an example configuration and the license. It is for machines without Nix. The home server builds from source.
4. **A pull request on `owner/server-config`**, branch `kx-bridge/vX.Y.Z`, pins the new version (section 3).

Step 4 needs the Actions secret `DEPLOY_TOKEN`, a fine-grained token with write access to Contents and Pull requests of `owner/server-config` only. Without it that job fails, and the release itself is already out.

Versions follow semver precedence. Drafts and prereleases are never offered as an update.

## 2. Update check

- **When:** 5 minutes after the start and then every 6 hours, from the `releases/latest` endpoint of GitHub. `POST /api/v2/system/update/check` does it on demand, at most once per 60 s. Each request to GitHub has 15 s.
- **Where the answer lives:** in SQLite. `GET /api/v2/system/update` reads only that, so a slow GitHub never delays the interface. A failed check keeps the last known release and sets `check_error`.
- **Token:** the repository is private, so the check needs a fine-grained read-only token for it (Contents and Metadata). The bridge reads it from a file (`update.github_token_file`) and never returns it.
- **`check_error.code`:** `no_token`, `github_unreachable`, `github_rejected`, `rate_limited` or `no_releases`. GitHub answers 404 both when there is no release and when the token cannot read the repository, so `no_releases` covers the two.
- **`install_mode`** is set when the binary is built, by `KX_INSTALL_MODE`, and decides `apply.mode`:

  | `install_mode` | Built by | `apply.mode` |
  |---|---|---|
  | `nix` | the flake | `pipeline`: the pull request of section 3. The bridge looks for the open one and gives its address in `pipeline_pr_url`. |
  | `standalone` | the release archive | `manual`: download the new archive and check it against `SHA256SUMS` |
  | `dev` | any other build | `none`, and no check |

**In the interface**, Settings → Updates shows the version that is available, how to apply it, and links to the pull request and to the release. An error shows there, never as a popup. A dot on Settings in the menu says that an update is available. Nothing is installed from the browser.

**The MCP** can read the update status, and cannot check or apply anything.

## 3. How a version reaches the home server

The server, `home-server`, runs NixOS from the repository `owner/server-config`. This repository is one of its flake inputs, so its `flake.lock` says which commit runs:

```nix
inputs.kx-bridge = {
  url = "github:paulorsv01/kx-bridge";
  inputs.nixpkgs.follows = "nixpkgs";
};
```

```
tag vX.Y.Z
  └─▶ release.yml opens a pull request on server-config that pins the new commit
        └─▶ the owner lands it on main with a signed commit
              └─▶ the checks of server-config pass for that commit
                    └─▶ the updater on the server (every 5 min) builds it and switches
                          └─▶ systemd restarts kx-bridge
```

**Land the pull request from a clone, not with the merge button.** The server applies only commits on `main` that are signed by a key it trusts, and a commit made by GitHub is not. The body of the pull request has the command:

```sh
git fetch origin kx-bridge/vX.Y.Z && git cherry-pick --gpg-sign FETCH_HEAD && git push origin main
```

**What the updater does** (`modules/update.sh` in server-config): it fetches `main`, verifies the signature, waits for the checks of that exact commit, updates the host's lock file and runs `nixos-rebuild switch`. If that fails, it puts the previous lock file back. The previous version stays available as a NixOS generation. Going back to it does not restore the data of the bridge.

**A version without a release** gets there the same way: a signed commit on server-config that pins another commit of this repository.

**Access to this private repository.** Nix reads it with a read-only token, limited to its contents. On the server the token is in a root-only file that the Nix configuration includes (`access-tokens`). In the checks of server-config it is the secret `KX_BRIDGE_TOKEN`.

**The service** comes from [`nix/module.nix`](../nix/module.nix), which `modules/3d-printer.nix` in server-config enables. The tokens and the client certificate are files on the server, outside both repositories, and reach the bridge as systemd credentials. Data lives in `/var/lib/kx-bridge`.
