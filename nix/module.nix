self: {
  config,
  lib,
  pkgs,
  ...
}: let
  cfg = config.services.chi;
  inherit (lib) mkOption types;
in {
  options.services.chi = {
    enable = lib.mkEnableOption "chi, the self-hosted issue, error, build and agent suite";
    package = mkOption {
      type = types.package;
      default = self.packages.${pkgs.stdenv.hostPlatform.system}.default;
      defaultText = lib.literalExpression "chi.packages.\${system}.default";
    };
    url = mkOption {
      type = types.str;
      example = "https://chi.example.com";
      description = "Public url; links in mail, hooks, MCP answers and OAuth use it.";
    };
    listen = mkOption {
      type = types.str;
      default = "127.0.0.1:8080";
    };
    agentSlots = mkOption {
      type = types.ints.positive;
      default = 2;
      description = "Agent CLI runs at once.";
    };
    hooks = mkOption {
      type = types.attrsOf types.path;
      default = {};
      description = "Executables that get every event as JSON on stdin, by name.";
    };
    environmentFile = mkOption {
      type = types.nullOr types.path;
      default = null;
      example = "/run/secrets/chi.env";
      description = ''
        Secrets as environment, such as NIX_CONFIG="access-tokens = github.com=..." so private
        pipeline flakes can be fetched.
      '';
    };
    githubSecretFile = mkOption {
      type = types.nullOr types.path;
      default = null;
      description = "GitHub webhook secret; without it POST /api/github answers 404.";
    };
    credentials = mkOption {
      type = types.attrsOf types.path;
      default = {};
      example = {"acme.app.gdrive-account" = "/run/secrets/gdrive.tar";};
      description = ''
        Pipeline secrets, named <owner>.<repo>.<env>.<secret> (the GitHub owner, or the chi org
        slug), or <owner>.<repo>.<secret> for every env, handed over with systemd LoadCredential.
      '';
    };
    builders = mkOption {
      type = types.listOf (types.submodule {
        options = {
          name = mkOption {
            type = types.str;
            example = "nyx";
          };
          ssh = mkOption {
            type = types.str;
            example = "ssh://chi-builder@nyx:357";
            description = "ssh destination; nothing of chi is installed there.";
          };
          system = mkOption {
            type = types.str;
            example = "x86_64-linux";
          };
          nix = mkOption {
            type = types.str;
            example = "/run/current-system/sw/bin/nix";
            description = "Absolute path of nix on the builder; its login shell is never used.";
          };
          probe = mkOption {
            type = types.str;
            default = "";
            description = "sh script printing `chi-probe load= cores= free_mb= game=`; empty uses chi's own.";
          };
        };
      });
      default = [];
      description = "Machines that run pipelines and recipes over ssh, the first one preferred while idle.";
    };
    sshKeyFile = mkOption {
      type = types.nullOr types.path;
      default = null;
      description = "Private key chi uses to reach the builders.";
    };
    knownHosts = mkOption {
      type = types.lines;
      default = "";
      example = "[nyx]:357 ssh-ed25519 AAAA...";
      description = "known_hosts lines of the builders; chi refuses hosts not listed here when set.";
    };
    agents = mkOption {
      type = types.listOf types.package;
      default = [pkgs.claude-code pkgs.codex];
      defaultText = lib.literalExpression "[pkgs.claude-code pkgs.codex]";
      description = "Agent CLIs, logged in once with `sudo chi-agent-login claude` or `codex login`; claude-code is unfree.";
    };
    extraPackages = mkOption {
      type = types.listOf types.package;
      default = [];
      description = "More programs on the service's PATH.";
    };
  };

  config = lib.mkIf cfg.enable {
    nix.settings.allowed-users = ["chi"];

    environment.systemPackages = [
      (pkgs.writeShellApplication {
        name = "chi-agent-login";
        text = ''
          exec ${config.systemd.package}/bin/systemd-run --pty --wait --collect --quiet \
            -p DynamicUser=yes -p User=chi -p StateDirectory=chi \
            -E HOME=/var/lib/chi/home -E PATH=${lib.makeBinPath (cfg.agents ++ [pkgs.bashInteractive pkgs.coreutils])} \
            -- "''${@:-bash}"
        '';
      })
    ];

    systemd.services.chi = {
      description = "chi";
      wantedBy = ["multi-user.target"];
      after = ["network-online.target"];
      wants = ["network-online.target"];
      path = [pkgs.bubblewrap config.nix.package pkgs.git pkgs.openssh pkgs.openssl pkgs.gnutar pkgs.util-linux pkgs.procps pkgs.gawk] ++ cfg.agents ++ cfg.extraPackages;
      environment = {
        CHI_URL = cfg.url;
        CHI_LISTEN = cfg.listen;
        CHI_DATA = "/var/lib/chi";
        CHI_AGENT_SLOTS = toString cfg.agentSlots;
        HOME = "/var/lib/chi/home";
        CHI_HOOKS = lib.mkIf (cfg.hooks != {}) (toString (pkgs.linkFarm "chi-hooks" cfg.hooks));
        CHI_BUILDERS = lib.mkIf (cfg.builders != []) (builtins.toJSON cfg.builders);
        CHI_KNOWN_HOSTS = lib.mkIf (cfg.knownHosts != "") (toString (pkgs.writeText "chi-known-hosts" cfg.knownHosts));
      };
      serviceConfig = {
        ExecStartPre = "${pkgs.coreutils}/bin/mkdir -p /var/lib/chi/home";
        ExecStart = "${lib.getExe cfg.package} serve";
        EnvironmentFile = lib.mkIf (cfg.environmentFile != null) cfg.environmentFile;
        LoadCredential =
          lib.mapAttrsToList (name: path: "${name}:${path}") cfg.credentials
          ++ lib.optional (cfg.githubSecretFile != null) "github-secret:${cfg.githubSecretFile}"
          ++ lib.optional (cfg.sshKeyFile != null) "ssh-key:${cfg.sshKeyFile}";
        DynamicUser = true;
        # systemd mounts a DynamicUser state dir noexec; local runs execute repo scripts from builder.
        StateDirectory = ["chi" "chi/builder"];
        StateDirectoryMode = "0700";
        ExecPaths = ["/var/lib/chi/builder"];
        Restart = "on-failure";
        NoNewPrivileges = true;
        PrivateTmp = true;
        ProtectSystem = "strict";
        ProtectHome = true;
        ProtectKernelModules = true;
        # ProtectKernelLogs overmounts /proc/kmsg, which stops bwrap mounting a fresh /proc for agents.
        ProtectControlGroups = true;
        ProtectClock = true;
        LockPersonality = true;
        RestrictRealtime = true;
        RestrictAddressFamilies = ["AF_UNIX" "AF_INET" "AF_INET6" "AF_NETLINK"];
        SystemCallArchitectures = "native";
      };
    };
  };
}
