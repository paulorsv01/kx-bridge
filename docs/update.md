# Releases and updates

How a new version is published, how the bridge finds out and how it reaches a server. **The bridge never replaces its own binary.** There is one channel, stable, and one branch, `main`. The commands for updating your own server are in [deploy.md](deploy.md#8-updates).

## 1. Releases

A release is a tag `vX.Y.Z` on `main`. [`release.yml`](../.github/workflows/release.yml) runs when it is pushed:

1. **Every check** of [`check.yml`](../.github/workflows/check.yml), without a real printer.
2. **The tag** must be on `main`, match the version in `rust/Cargo.toml` and have a section `## [X.Y.Z]` in `CHANGELOG.md`, which becomes the release notes.
3. **The GitHub release** gets `kx-bridge-X.Y.Z-x86_64-linux.tar.gz` and `SHA256SUMS`. The archive has the binary, the interface, the presets, an example configuration and the license. It is for machines without Nix. The flake builds from source.
4. **A pull request that brings the version to a server**, if the repository names one (section 3).

The MCP server has no archive. It is deployed from `mcp/` of the same tag.

Versions follow semver precedence. Drafts and prereleases are never offered as an update.

## 2. Update check

- **When:** 5 minutes after the start and then every 6 hours, from the `releases/latest` endpoint of GitHub. `POST /api/v2/system/update/check` does it on demand, at most once per 60 s. Each request to GitHub has 15 s.
- **Where the answer lives:** in SQLite. `GET /api/v2/system/update` reads only that, so a slow GitHub never delays the interface. A failed check keeps the last known release and sets `check_error`.
- **Token:** the check needs a fine-grained, read-only GitHub token (Contents and Metadata of this repository). The bridge reads it from a file and never returns it. The file is `github_token_file` in `[update]` of the configuration, or `services.kx-bridge.credentials.github-token` in the NixOS module. Without it nothing is checked, and everything else works.
- **`check_error.code`:** `no_token`, `github_unreachable`, `github_rejected`, `rate_limited` or `no_releases`. GitHub answers 404 both when there is no release and when the token cannot read the repository, so `no_releases` covers the two.
- **`install_mode`** is set when the binary is built, by `KX_INSTALL_MODE`, and decides `apply.mode`:

  | `install_mode` | Built by | `apply.mode` |
  |---|---|---|
  | `nix` | the flake | `pipeline`: the owner's configuration pins the new version (section 3) |
  | `standalone` | the release archive | `manual`: download the new archive and check it against `SHA256SUMS` |
  | `dev` | any other build | `none`, and no check |

**In the interface**, Settings → Updates shows the version that is available, how to apply it, and links to the release and to the pull request of section 3 if there is one. An error shows there, never as a popup. A dot on Settings in the menu says that an update is available. Nothing is installed from the browser.

**The MCP listener** can read the update status, and cannot check or apply anything.

## 3. How a version reaches a server

**With the archive,** by hand: [deploy.md](deploy.md#8-updates).

**With NixOS,** this repository is an input of the flake that has the server's configuration, so the `flake.lock` there says which commit runs. A new version is a new commit in that file, and it reaches the server when that configuration is applied. This works with any commit, not only a release.

### A pull request for each release

If the server's configuration is in a GitHub repository, a release can open the pull request that pins it. This is optional.

1. **Name the input `kx-bridge`** in the flake of that repository. The flake must be at its root.
2. **Set two things in this repository**, under Settings → Secrets and variables → Actions:

   | | Name | Value |
   |---|---|---|
   | Variable | `DEPLOY_REPOSITORY` | `<owner>/<repository>`, the one with the configuration |
   | Secret | `DEPLOY_TOKEN` | A fine-grained token with write access to Contents and Pull requests of that repository only |

   Without the variable, the release skips this step. With the variable and no secret, the step fails. The release itself is already out when this step runs, so a mistake here does not hold it back.
3. **Tell the bridge where to look**, so that it can link to the open pull request. Its GitHub token then also needs read access to Pull requests of that repository.

   ```toml
   [update]
   deploy_repository = "<owner>/<repository>"
   ```

   In the NixOS module this is `services.kx-bridge.settings.update.deploy_repository`.

The pull request comes from the branch `kx-bridge/vX.Y.Z` and changes only `flake.lock`. Merging it changes nothing on the server by itself: apply the configuration as you always do.

**If your server applies only signed commits**, land the pull request from a clone. A commit made by GitHub's merge button is not signed with your key.

```sh
git fetch origin kx-bridge/vX.Y.Z && git cherry-pick --gpg-sign FETCH_HEAD && git push origin main
```

**Going back:** NixOS keeps the previous version as a generation. Going back to it does not bring back the old data of the bridge, so make a [backup](deploy.md#7-backups) first.
