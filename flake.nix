{
  description = "Bring your own memory for AI";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    utils.url = "github:numtide/flake-utils";
  };

  outputs = { nixpkgs, utils, ... }:
    utils.lib.eachDefaultSystem (system:
      let
        pkgs = import nixpkgs { inherit system; };
        toolchain = pkgs.rustPlatform;
        cfg = builtins.fromTOML (builtins.readFile ./Cargo.toml);
      in rec {
        packages.default = toolchain.buildRustPackage {
          pname = cfg.package.name;
          version = cfg.package.version;
          src = ./.;
          cargoLock.lockFile = ./Cargo.lock;
          nativeBuildInputs = with pkgs; [ pkg-config ];
          buildInputs = [ pkgs.sqlite ];
        };
        apps.default = utils.lib.mkApp { drv = packages.default; };

        devShells.default = pkgs.mkShell {
          buildInputs = with pkgs;
            [ clippy rustfmt pkg-config ]
            ++ (with toolchain; [ cargo rustc rustLibSrc ]);
          RUST_SRC_PATH = "${toolchain.rustLibSrc}";
        };
      });
}
