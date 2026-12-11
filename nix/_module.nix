{ self }:
{
  config,
  lib,
  pkgs,
  ...
}:
let
  cfg = config.services.transcriber;
  defaultPackage = self.packages.${pkgs.stdenv.hostPlatform.system}.transcriber-full-bin;
  dataDir = "/var/lib/transcriber";
in
{
  options.services.transcriber = {
    enable = lib.mkEnableOption "the self-hosted transcriber service";

    package = lib.mkOption {
      type = lib.types.package;
      default = defaultPackage;
      description = ''
        Package that provides bin/transcriber-full. The default includes the
        large-v3-turbo model set and the diarization models.
      '';
    };

    bind = lib.mkOption {
      type = lib.types.str;
      default = "127.0.0.1:8720";
      description = "Address the HTTP and WebSocket service listens on.";
    };

    environmentFile = lib.mkOption {
      type = lib.types.nullOr lib.types.path;
      default = null;
      example = "/run/secrets/transcriber.env";
      description = ''
        Optional systemd EnvironmentFile. Put TRANSCRIBER_TOKEN=... here when
        the endpoint is reachable by anything other than the local user.
      '';
    };
  };

  config = lib.mkIf cfg.enable {
    users.groups.transcriber = { };
    users.users.transcriber = {
      isSystemUser = true;
      group = "transcriber";
    };

    systemd.services.transcriber = {
      description = "Self-hosted Whisper transcription and conversation analysis";
      after = [ "network.target" ];
      wantedBy = [ "multi-user.target" ];
      serviceConfig = {
        User = "transcriber";
        Group = "transcriber";
        StateDirectory = "transcriber";
        WorkingDirectory = dataDir;
        ExecStart = "${cfg.package}/bin/transcriber-full serve --bind ${cfg.bind} --data-dir ${dataDir}";
        Restart = "on-failure";
        RestartSec = 5;
        NoNewPrivileges = true;
        PrivateTmp = true;
        ProtectSystem = "strict";
        ProtectHome = true;
      }
      // lib.optionalAttrs (cfg.environmentFile != null) {
        EnvironmentFile = cfg.environmentFile;
      };
    };
  };
}
