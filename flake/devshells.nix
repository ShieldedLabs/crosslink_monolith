# `nix develop` shell.
#
# Provides the same pinned Rust toolchain and native build inputs as the
# `nix build` packages, so that from the project root:
#
# ```
# $ nix develop --command cargo build --manifest-path ./zebra-crosslink/Cargo.toml
# ```
#
# builds against the working tree (siblings like `../crosslink-wallet` resolve in
# place, no copying needed).
{ ... }: {
  perSystem =
    {
      pkgs,
      self',
      craneLib,
      crateCommonArgs,
      ...
    }:
    let
      # cc-rs uses HOST_CC and HOST_CXX for native builds. Cargo sets PROFILE=debug
      # for both dev and test, and PROFILE=release for release builds.
      cachedCompiler =
        var: fallback:
        pkgs.writeShellScript "crosslink-${fallback}" ''
          compiler="''${${var}:-${fallback}}"
          if [[ $PROFILE == debug ]]; then
            # Nix normalizes compiler wrapper timestamps.
            export CCACHE_COMPILERCHECK=content
            export CCACHE_REMOTE_STORAGE=""
            exec ${pkgs.ccache}/bin/ccache "$compiler" "$@"
          fi
          exec "$compiler" "$@"
        '';
      cachedCc = cachedCompiler "CC" "cc";
      cachedCxx = cachedCompiler "CXX" "c++";
    in
    {
      devShells.default = craneLib.devShell {
        inputsFrom = [ self'.packages.zebrad ];

        packages =
          with pkgs;
          [
            cargo-nextest
            mdbook
            mdbook-mermaid
            nixfmt
            yamllint
          ]
          ++ lib.optional stdenv.hostPlatform.isLinux ccache;

        shellHook = pkgs.lib.optionalString pkgs.stdenv.hostPlatform.isLinux ''
          export HOST_CC="''${HOST_CC:-${cachedCc}}"
          export HOST_CXX="''${HOST_CXX:-${cachedCxx}}"
        '';

        inherit (crateCommonArgs) LIBCLANG_PATH;
      };
    };
}
