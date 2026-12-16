{
  description = "tsuka — whole-program TypeScript linter against AI slop";

  nixConfig = {
    extra-substituters = [ "https://pfaulabs.cachix.org" ];
    extra-trusted-public-keys = [
      "pfaulabs.cachix.org-1:hvoz5TibQUn3DroaF54+aqVVPEJTLpgsQpzAb5niPQo="
    ];
  };

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
    flake-parts.url = "github:hercules-ci/flake-parts";
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
  };

  outputs = inputs@{ flake-parts, nixpkgs, rust-overlay, ... }:
    let
      cargoToml = builtins.fromTOML (builtins.readFile ./Cargo.toml);
      version = cargoToml.workspace.package.version;

      mkTsuka = pkgs:
        let
          rustToolchain = pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
          rustPlatform = pkgs.makeRustPlatform {
            cargo = rustToolchain;
            rustc = rustToolchain;
          };
        in
        rustPlatform.buildRustPackage {
          pname = "tsuka";
          inherit version;

          src = pkgs.lib.cleanSourceWith {
            src = ./.;
            filter = path: type:
              let
                base = baseNameOf path;
              in
              !(base == "target" || base == "dist" || base == ".git" || base == "node_modules")
              && pkgs.lib.cleanSourceFilter path type;
          };

          cargoLock.lockFile = ./Cargo.lock;
          cargoBuildFlags = [ "-p" "tsuka" "--bin" "tsuka" ];

          # Preserve release symbols for readable backtraces while tsrs is on RC releases.
          dontStrip = true;

          # Full test suite runs in CI; verify the built binary offline via `checks.smoke`.
          doCheck = false;

          meta = {
            description = "Whole-program TypeScript linter for the structural bloat coding agents leave behind";
            homepage = "https://github.com/PfauLabs/tsuka";
            license = pkgs.lib.licenses.mit;
            mainProgram = "tsuka";
            platforms = pkgs.lib.platforms.unix;
          };
        };
    in
    flake-parts.lib.mkFlake { inherit inputs; } {
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "x86_64-darwin"
        "aarch64-darwin"
      ];

      flake.overlays.default = final: prev:
        let
          pkgsWithRust = import nixpkgs {
            system = final.stdenv.hostPlatform.system;
            overlays = [ (import rust-overlay) ];
          };
        in
        {
          tsuka = mkTsuka pkgsWithRust;
        };

      perSystem = { system, ... }:
        let
          pkgs = import nixpkgs {
            inherit system;
            overlays = [ (import rust-overlay) ];
          };
          rustToolchain = pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
          tsuka = mkTsuka pkgs;
        in
        {
          packages = {
            inherit tsuka;
            default = tsuka;
          };

          apps = {
            tsuka = {
              type = "app";
              program = "${tsuka}/bin/tsuka";
            };
            default = {
              type = "app";
              program = "${tsuka}/bin/tsuka";
            };
          };

          devShells.default = pkgs.mkShell {
            packages = [
              rustToolchain
              pkgs.just
            ];
          };

          checks.smoke = pkgs.runCommand "tsuka-nix-smoke" {
            nativeBuildInputs = [ tsuka ];
          } ''
            set -euo pipefail

            actual="$(tsuka --version)"
            test "$actual" = "tsuka ${version}"

            mkdir -p "$TMPDIR/demo/src"
            cat > "$TMPDIR/demo/tsconfig.json" <<'EOF'
            {
              "compilerOptions": {
                "strict": true,
                "target": "es2022",
                "module": "nodenext",
                "noEmit": true
              },
              "include": ["src"]
            }
            EOF
            cat > "$TMPDIR/demo/src/index.ts" <<'EOF'
            export function add(a: number, b: number): number {
              return a + b;
            }

            export const total = add(1, 2) + add(3, 4);
            EOF

            tsuka check "$TMPDIR/demo"
            touch "$out"
          '';
        };
    };
}
