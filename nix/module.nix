# The bridge as a systemd service:
#
#   services.kx-bridge = {
#     enable = true;
#     settings.printer.host = "192.168.1.50";
#     credentials = {
#       ui-token = "/etc/kx-bridge/ui-token";
#       mcp-token = "/etc/kx-bridge/mcp-token";
#       client-cert = "/etc/kx-bridge/client.crt";
#       client-key = "/etc/kx-bridge/client.key";
#     };
#   };
self:
{ config, lib, pkgs, ... }:
let
  cfg = config.services.kx-bridge;
  packages = self.packages.x86_64-linux;
  toml = pkgs.formats.toml { };
  credential = name: "/run/credentials/kx-bridge.service/${name}";
  share = "${cfg.package}/share/kx-bridge";
  page = "kx-bridge-ui/index.html";
in
{
  options.services.kx-bridge = {
    enable = lib.mkEnableOption "KX-Bridge";
    package = lib.mkOption {
      type = lib.types.package;
      default = packages.default;
      defaultText = "the bridge of this flake";
      description = "The bridge, with its presets.";
    };
    ui = lib.mkOption {
      type = lib.types.package;
      default = packages.ui;
      defaultText = "the UI of this flake";
      description = "The web interface, an index.html. A new one takes effect without a restart.";
    };
    settings = lib.mkOption {
      type = toml.type;
      default = { };
      description = "kx-bridge.toml. It goes to the Nix store, so it holds no secret. See rust/crates/kx-server/kx-bridge.example.toml.";
    };
    credentials = {
      ui-token = lib.mkOption {
        type = lib.types.str;
        description = "File with the token of the UI and OrcaSlicer, 32 characters or more.";
      };
      mcp-token = lib.mkOption {
        type = lib.types.str;
        description = "File with the token of the MCP listener, different from the other.";
      };
      client-cert = lib.mkOption {
        type = lib.types.str;
        description = "File with the client certificate the printer asks for, in PEM.";
      };
      client-key = lib.mkOption {
        type = lib.types.str;
        description = "File with the key of the client certificate, in PEM.";
      };
      github-token = lib.mkOption {
        type = lib.types.nullOr lib.types.str;
        default = null;
        description = "File with a read-only token for the pull requests of settings.update.deploy_repository, if that repository is private.";
      };
    };
  };

  config = lib.mkIf cfg.enable {
    services.kx-bridge.settings = {
      data_dir = lib.mkDefault "/var/lib/kx-bridge";
      # The same path for every version, so a new UI leaves the service alone.
      ui_file = lib.mkDefault "/etc/${page}";
      listen = {
        ui = lib.mkDefault "0.0.0.0:7125";
        mcp = lib.mkDefault "127.0.0.1:7126";
      };
      auth = {
        ui_token_file = credential "ui-token";
        mcp_token_file = credential "mcp-token";
      };
      printer = {
        client_cert_file = credential "client-cert";
        client_key_file = credential "client-key";
      };
      camera.ffmpeg = lib.mkDefault (lib.getExe pkgs.ffmpeg-headless);
      slicer = {
        binary = lib.mkDefault (lib.getExe packages.orca-slicer-kx);
        presets_dir = lib.mkDefault "${share}/presets";
      };
      update = lib.mkIf (cfg.credentials.github-token != null) { github_token_file = credential "github-token"; };
    };

    environment.etc.${page}.source = "${cfg.ui}/index.html";

    systemd.services.kx-bridge = {
      description = "KX-Bridge";
      wantedBy = [ "multi-user.target" ];
      wants = [ "network-online.target" ];
      after = [ "network-online.target" ];
      serviceConfig = {
        ExecStart = "${lib.getExe cfg.package} --config ${toml.generate "kx-bridge.toml" cfg.settings}";
        # systemd reads the files as root and hands the service private copies.
        LoadCredential = lib.mapAttrsToList (name: file: "${name}:${file}") (lib.filterAttrs (_: file: file != null) cfg.credentials);
        DynamicUser = lib.mkDefault true;
        StateDirectory = "kx-bridge";
        StateDirectoryMode = "0700";
        Restart = "on-failure";
        RestartSec = "10s";
        # Slicing uses every core for a while. The rest of the server comes first.
        CPUWeight = 50;
        CapabilityBoundingSet = "";
        LockPersonality = true;
        NoNewPrivileges = true;
        PrivateDevices = true;
        PrivateTmp = true;
        ProtectClock = true;
        ProtectControlGroups = true;
        ProtectHome = true;
        ProtectHostname = true;
        ProtectKernelLogs = true;
        ProtectKernelModules = true;
        ProtectKernelTunables = true;
        ProtectProc = "invisible";
        ProtectSystem = "strict";
        RestrictAddressFamilies = [ "AF_INET" "AF_INET6" "AF_UNIX" ];
        RestrictNamespaces = true;
        RestrictRealtime = true;
        SystemCallArchitectures = "native";
        SystemCallFilter = [ "@system-service" "~@privileged" ];
        UMask = "0077";
      };
    };
  };
}
