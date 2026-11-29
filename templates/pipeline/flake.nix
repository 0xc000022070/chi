{
  description = "What chi builds and runs for this repo";

  inputs = {
    chi.url = "github:0xc000022070/chi";
    nixpkgs.follows = "chi/nixpkgs";
  };

  outputs = {
    chi,
    nixpkgs,
    ...
  }: let
    systems = nixpkgs.lib.genAttrs ["x86_64-linux" "aarch64-linux" "aarch64-darwin"];
  in {
    pipelines.default = {
      on.push.branches = ["main"];
      env = "staging";
      systems = ["x86_64-linux" "aarch64-darwin"];
      secrets = [];
      steps = true;
    };

    packages = systems (system: let
      pkgs = nixpkgs.legacyPackages.${system};
      pipeline = chi.lib.pipeline pkgs;
    in
      {
        pipeline-default = pkgs.writeShellApplication {
          name = "build";
          runtimeInputs = [pkgs.coreutils];
          text = ''
            echo "1.0.$CHI_COMMIT_COUNT" > "$CHI_OUT/version"
            tar -czf "$CHI_OUT/source.tar.gz" --exclude=./.cache .
          '';
        };
      }
      // nixpkgs.lib.optionalAttrs (system == "aarch64-linux") {
        pipeline-default-steps = pipeline.mkPipeline {
          steps = [
            (pipeline.steps.releaseNotes {})
            {
              name = "checksums";
              runtimeInputs = [pkgs.coreutils];
              script = ''
                cd "$CHI_IN/artifacts"
                mkdir -p "$CHI_WORK/artifacts"
                sha256sum -- * > "$CHI_WORK/artifacts/SHA256SUMS"
              '';
            }
          ];
        };
      });
  };
}
