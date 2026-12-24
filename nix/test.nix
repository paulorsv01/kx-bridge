# The module on a machine: the service starts without a printer, keeps the two
# listeners apart, can slice inside its sandbox, and stays up when only the UI
# changes.
self: {
  name = "kx-bridge";
  nodes.machine = { pkgs, ... }: {
    imports = [ self.nixosModules.default ];
    virtualisation = { memorySize = 4096; cores = 2; diskSize = 4096; };
    environment.systemPackages = [ pkgs.curl pkgs.jq ];
    services.kx-bridge = {
      enable = true;
      # Nothing answers there.
      settings.printer.host = "127.0.0.1";
      credentials = {
        ui-token = "/etc/kx-bridge/ui-token";
        mcp-token = "/etc/kx-bridge/mcp-token";
        client-cert = "/etc/kx-bridge/client.crt";
        client-key = "/etc/kx-bridge/client.key";
      };
    };
    system.switch.enable = true;
    specialisation.new-ui.configuration.services.kx-bridge.ui =
      pkgs.writeTextDir "index.html" "<!doctype html><p>a new page";
    systemd.services.kx-bridge-credentials = {
      requiredBy = [ "kx-bridge.service" ];
      before = [ "kx-bridge.service" ];
      path = [ pkgs.openssl ];
      serviceConfig.Type = "oneshot";
      script = ''
        install -d -m700 /etc/kx-bridge
        cd /etc/kx-bridge
        umask 077
        openssl rand -hex 32 > ui-token
        openssl rand -hex 32 > mcp-token
        openssl req -x509 -newkey rsa:2048 -nodes -subj /CN=test -days 2 -keyout client.key -out client.crt
      '';
    };
  };

  testScript = ''
    machine.wait_for_unit("kx-bridge.service")
    machine.wait_for_open_port(7125)
    machine.succeed("${./smoke.sh}")

    process = "systemctl show --property=MainPID kx-bridge.service"
    before = machine.succeed(process)
    machine.succeed("/run/current-system/specialisation/new-ui/bin/switch-to-configuration test")
    machine.succeed("curl -sf http://127.0.0.1:7125/ | grep 'a new page'")
    assert machine.succeed(process) == before, "a new UI restarted the bridge"
  '';
}
