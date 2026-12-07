{
  description = "ddb-rs — a read-only DuckDB explorer for the terminal, driving the duckdb CLI";

  # The toolchain pin lives in rust-projects, not here. Do not add a
  # rust-toolchain.toml: the dev shell materializes the shared one at the
  # project root so rustup and Nix agree, and there is only ever one pin to bump.
  inputs.rust-projects.url = "github:obazin/rust-projects";

  outputs =
    { rust-projects, ... }:
    rust-projects.forEachSystem (
      lib:
      let
        pkgs = lib.pkgs;
        project = lib.mkRustProject {
          name = "ddb-rs";
          src = ./.;

          # ddb-rs links no database library: every query is a run of the
          # duckdb CLI. The dev shell carries it for running the explorer and
          # its tests, and the build for the integration tests.
          extra = [ pkgs.duckdb ];
          nativeCheckInputs = [ pkgs.duckdb ];

          meta = {
            description = "Browse the tables, schema and data of a DuckDB file, read-only, in the terminal";
            license = pkgs.lib.licenses.mit;
            mainProgram = "ddb-rs";
          };
        };
        unwrapped = project.packages.default;

        # The package finds the same CLI on its PATH, so an installed ddb-rs
        # works without a duckdb of its own (`--duckdb` still picks another).
        # Wrapped apart from the build, which the clippy check reuses.
        wrapped = pkgs.symlinkJoin {
          name = "ddb-rs-${unwrapped.version}";
          paths = [ unwrapped ];
          nativeBuildInputs = [ pkgs.makeWrapper ];
          postBuild = ''
            wrapProgram $out/bin/ddb-rs --prefix PATH : ${pkgs.lib.makeBinPath [ pkgs.duckdb ]}
          '';
          inherit (unwrapped) meta;
        };
      in
      project
      // {
        packages = project.packages // {
          default = wrapped;
        };
      }
    );
}
