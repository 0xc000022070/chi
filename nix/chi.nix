{
  pkgs,
  src,
}: let
  inherit (pkgs) lib;

  systems = ["x86_64-linux"];
  sdk =
    (pkgs.androidenv.composeAndroidPackages {
      platformVersions = ["36"];
      buildToolsVersions = ["36.0.0"];
      includeEmulator = false;
      includeSystemImages = false;
      includeNDK = false;
    }).androidsdk;

  program = name: exe: runtimeInputs: text:
    pkgs.runCommand name {} ''
      mkdir -p $out/bin
      ln -s ${lib.getExe (pkgs.writeShellApplication {inherit name runtimeInputs text;})} $out/bin/${exe}
    '';

  android = program "pipeline-android" "build" [pkgs.bash pkgs.coreutils pkgs.jdk21 pkgs.zip] ''
    die() {
      echo "android: $*" >&2
      exit 1
    }
    for secret in keystore keystore-password; do
      [[ -s ''${CHI_SECRETS:?}/$secret ]] || die "no $secret secret; chi looks it up as ''${CHI_REPO//\//.}.$CHI_ENV.$secret"
    done
    keys=$CHI_SECRETS/keys
    mkdir -p "$keys"
    cp "$CHI_SECRETS/keystore" "$keys/android.jks"
    cp "$CHI_SECRETS/keystore-password" "$keys/android.pass"
    ANDROID_HOME=${sdk}/libexec/android-sdk CHI_KEYS=$keys bash android/build.sh
    cp android/out/chi.apk "''${CHI_OUT:?}/chi-$CHI_COMMIT_COUNT.apk"
    echo "$CHI_COMMIT_COUNT" >"$CHI_OUT/version"
  '';

  cargo = name: args:
    lib.nameValuePair "recipe-${name}" (program "recipe-${name}" "run" [pkgs.nix] ''
      export CARGO_BUILD_JOBS=''${CARGO_BUILD_JOBS:-4}
      nix --extra-experimental-features 'nix-command flakes' develop path:${src} -c cargo ${args}
    '');
in {
  pipelines.android = {
    on.push.branches = ["main"];
    env = "staging";
    inherit systems;
    secrets = ["keystore" "keystore-password"];
    apps = [
      {
        id = "app.chi";
        platform = "android";
        artifact = "*.apk";
      }
    ];
    install = "manual";
    steps = false;
  };

  routines = {
    review = {
      on.event = "push";
      skill = "review";
      agent = "claude";
      model = "";
      timeout = 1800;
      output = "note";
      recipes = ["check" "test"];
    };
    deps-update = {
      on.cron = "0 9 */2 * *";
      skill = "deps-update";
      agent = "claude";
      model = "";
      timeout = 3600;
      output = "pr";
      recipes = ["check" "test"];
    };
  };

  recipes = lib.genAttrs ["check" "test"] (_: {inherit systems;});

  packages =
    {pipeline-android = android;}
    // lib.listToAttrs [
      (cargo "check" "clippy --workspace --all-targets")
      (cargo "test" "test --workspace")
    ];

  check = pkgs.runCommand "pipeline-android-refusals" {} ''
    export CHI_SECRETS=$PWD/secrets CHI_REPO=0xc000022070/chi CHI_ENV=staging
    mkdir "$CHI_SECRETS"
    ! ${android}/bin/build 2>err
    grep -q 'no keystore secret; chi looks it up as 0xc000022070.chi.staging.keystore' err
    touch $out
  '';
}
