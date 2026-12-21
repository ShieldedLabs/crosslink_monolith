# Important Disclaimer About This Repository

This repository exists to prove ideas, not to demonstrate production engineering. It is a prototype designed to let us move quickly and validate the Crosslink design.

It is **not** production-ready code, and it is **not** what would ultimately be proposed upstream. You'll find shortcuts, rough edges, and code that's optimized for rapid iteration rather than long-term maintainability.

The implementation proposed for upstream integration will be developed to the standards expected of production software, with the appropriate architecture, testing, review, and documentation. 

## Vulnerability Reporting

In the future, we would like to receive thorough reviews by bug-hunting teams, but currently we would kindly ask that you direct your vulnerability discovery efforts to: https://github.com/zcashfoundation/zebra

# crosslink_monolith

A subtree'd monorepo for all crosslink code/dependencies

## Faster Linux development builds

Run `nix develop` at the repository root, then use Cargo as usual in
`zebra-crosslink`. Native debug builds and tests use local `ccache` for C++
dependencies such as RocksDB. The first build populates the cache. Later
builds can reuse it even after `cargo clean`.

Run `ccache -s` to check hits or `CCACHE_DISABLE=1 cargo build` to bypass
the cache. Release builds and `nix build` keep their existing compiler setup.
