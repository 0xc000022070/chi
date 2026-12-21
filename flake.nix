{
  description = "chi: self-hosted issue tracker, error tracking, builds and agents";

  inputs.nixpkgs.url = "github:nixos/nixpkgs?ref=nixos-unstable";

  outputs = {
    self,
    nixpkgs,
  }: let
    systems = nixpkgs.lib.genAttrs ["aarch64-linux" "x86_64-linux"];
    pkgsFor = system: nixpkgs.legacyPackages.${system};
    chi = import ./nix/chi.nix {
      pkgs = import nixpkgs {
        system = "x86_64-linux";
        config = {
          allowUnfree = true;
          android_sdk.accept_license = true;
        };
      };
      src = self;
    };
  in {
    inherit (chi) pipelines routines recipes;

    packages = nixpkgs.lib.recursiveUpdate (systems (system: {
      default = (pkgsFor system).callPackage ./package.nix {};
    })) {
      x86_64-linux = chi.packages;
      aarch64-linux.pipeline-android-steps = let
        pipeline = self.lib.pipeline (pkgsFor "aarch64-linux");
      in
        pipeline.mkPipeline {
          name = "pipeline-android-steps";
          steps = [(pipeline.steps.releaseNotes {})];
        };
    };

    lib.pipeline = import ./nix/pipeline.nix;

    nixosModules.default = import ./nix/module.nix self;

    templates.pipeline = {
      path = ./templates/pipeline;
      description = "A repo flake exporting pipelines.default, its build program and its steps";
    };

    devShells = systems (system: let
      pkgs = pkgsFor system;
    in {
      default = pkgs.mkShell {
        inputsFrom = [self.packages.${system}.default];
        packages = [pkgs.clippy pkgs.rustfmt pkgs.rust-analyzer pkgs.sqlite pkgs.bubblewrap pkgs.jq pkgs.gdrive3 pkgs.alejandra];
      };
    });

    formatter = systems (system: (pkgsFor system).alejandra);

    checks = nixpkgs.lib.recursiveUpdate {x86_64-linux.pipeline-android = chi.check;} (systems (system: let
      pkgs = pkgsFor system;
      pipeline = self.lib.pipeline pkgs;
      notes = pipeline.mkPipeline {steps = [(pipeline.steps.notesFormat {})];};
      pushed = fork:
        pkgs.writeText "push.json" (builtins.toJSON {
          ref = "refs/heads/main";
          after = "0123456789abcdef0123456789abcdef01234567";
          deleted = false;
          commits = [];
          repository = {
            html_url = "https://github.com/acme/app";
            inherit fork;
          };
        });
    in {
      package = self.packages.${system}.default;

      pipeline = pipeline.mkPipeline {
        steps = [
          (pipeline.steps.releaseNotes {})
          (pipeline.steps.driveUpload {tags = ["release"];})
          (pipeline.steps.apkVariants {
            variants = [
              {
                suffix = "qa-b";
                package = "com.example.qab";
                label = "Example QA B";
                patch = pkgs.writeShellScriptBin "qa-b-patch" "test -f AndroidManifest.xml";
              }
            ];
          })
        ];
      };

      notes-format = pkgs.runCommand "chi-notes-format" {} ''
        export CHI_WORK=$PWD
        ${notes}/bin/notes-format
        test ! -e notes.md
        printf '%s\n' '- uno' '===KNOWN_BUGS===' 'nada' '===TECHNICAL===' '- detalle' > notes-raw.txt
        ${notes}/bin/notes-format
        diff notes.md - <<'EOF'
        ## Cambios
        - uno

        ## Errores conocidos
        nada

        ## Técnico
        - detalle
        EOF
        touch $out
      '';

      service = pkgs.testers.runNixOSTest {
        name = "chi";
        nodes.machine = {
          imports = [self.nixosModules.default];
          services.chi = {
            enable = true;
            url = "http://machine:8080";
            agents = [];
            githubSecretFile = pkgs.writeText "github-secret" "hush";
            builders = [
              {
                name = "nyx";
                ssh = "ssh://chi-builder@nyx:357";
                system = "x86_64-linux";
                nix = "/run/current-system/sw/bin/nix";
              }
            ];
            knownHosts = "[nyx]:357 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIHbuWzSc7tUlWfhyZgE3lHHNvdUwMyPE7OO6Q3R2Tm9P";
          };
          environment.systemPackages = [pkgs.sqlite pkgs.openssl];
        };
        testScript = ''
          machine.wait_for_unit("chi.service")
          machine.wait_for_open_port(8080)
          machine.succeed("curl -sf http://127.0.0.1:8080/login")
          machine.wait_until_succeeds("journalctl -u chi | grep -q 'create one at'")
          assert machine.succeed("chi-agent-login id -un").strip() == "chi"
          code = machine.succeed("curl -s -o /dev/null -w '%{http_code}' -X POST -d '{}' http://127.0.0.1:8080/api/github")
          assert code == "401", f"unsigned webhook answered {code}"

          machine.succeed(
            "sqlite3 /var/lib/chi/chi.db \"INSERT INTO orgs (id, slug, name) VALUES (7, 'acme', 'Acme');"
            " INSERT INTO repos (org_id, name, url, token_hash) VALUES (7, 'app', 'https://github.com/acme/app', 'x');\""
          )
          def push(body):
              sign = f"openssl dgst -sha256 -hmac hush {body} | sed 's/.* //'"
              return machine.succeed(
                  f"curl -sf -H 'X-GitHub-Event: push' -H \"X-Hub-Signature-256: sha256=$({sign})\""
                  f" --data-binary @{body} http://127.0.0.1:8080/api/github"
              )
          answer = push("${pushed false}")
          assert '"runs":1' in answer, answer
          answer = push("${pushed true}")
          assert '"runs":0' in answer, answer
          rows = machine.succeed("sqlite3 /var/lib/chi/runs.db \"SELECT kind || ' ' || branch || ' ' || trigger FROM runs\"")
          assert rows.strip() == "build main push", rows
        '';
      };
    }));
  };
}
