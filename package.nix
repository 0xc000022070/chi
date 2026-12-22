{
  lib,
  git,
  rustPlatform,
  procps,
  sqlite,
  util-linux,
}:
rustPlatform.buildRustPackage {
  pname = "chi";
  version = "0.1.0";
  src = lib.fileset.toSource {
    root = ./.;
    fileset = lib.fileset.unions [./Cargo.toml ./Cargo.lock ./crates];
  };
  cargoLock.lockFile = ./Cargo.lock;
  buildInputs = [sqlite];
  nativeCheckInputs = [git procps util-linux];
  meta.mainProgram = "chi";
}
