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

        # rustc's own LLVM tools, from the same pinned channel as the shell's
        # toolchain (whose manifest hash covers every component), for Rust
        # coverage: llvm-profdata must read the profile format of rustc's LLVM.
        # Built apart so the toolchain on PATH stays the one rust-projects pins.
        pinnedChannel = (fromTOML (builtins.readFile lib.toolchainFile)).toolchain.channel;
        llvmTools = lib.mkToolchain {
          file = builtins.toFile "rust-toolchain.toml" ''
            [toolchain]
            channel = "${pinnedChannel}"
            components = ["llvm-tools"]
            profile = "minimal"
          '';
          sha256 = lib.toolchainSha256;
        };
        llvmBin = "${llvmTools}/lib/rustlib/${pkgs.stdenv.hostPlatform.rust.rustcTarget}/bin";

        project = lib.mkRustProject {
          name = "ddb-rs";
          src = ./.;

          # ddb-rs links no database library: every query is a run of the
          # duckdb CLI. The dev shell carries it for running the explorer and
          # its tests, and the build for the integration tests.
          #
          # The audit's measuring tools (`scripts/audit.py`, `just audit`):
          # Python with lizard for function length, complexity and duplication,
          # cargo-llvm-cov for coverage (reading profiles with `llvmTools`
          # above). cargo-audit, taplo, nixfmt and shellcheck come with the
          # rust-projects shell. just runs the recipes, ast-grep searches code
          # structurally (`.claude/rules/code-search.md`).
          extra = [
            pkgs.duckdb
            (pkgs.python3.withPackages (python: [ python.lizard ]))
            pkgs.cargo-llvm-cov
            pkgs.just
            pkgs.ast-grep
          ];
          env = {
            LLVM_COV = "${llvmBin}/llvm-cov";
            LLVM_PROFDATA = "${llvmBin}/llvm-profdata";
          };
          # The commit-time gates live in `.githooks/`; entering the shell
          # points git at them.
          hook = ''
            if [ -d "$root/.git" ]; then
              git -C "$root" config core.hooksPath .githooks
            fi
          '';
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
