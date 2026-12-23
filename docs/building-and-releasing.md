# Building and releasing

## Build and test

```bash
cargo run              # debug build
cargo test             # tests
./scripts/bundle-macos.sh   # target/release/Caret.app
./scripts/package-macos.sh  # dist/*.dmg and dist/*.pkg
```

## Screenshots

The images in `docs/screenshots/` are rendered from the real UI by a test, at 1280×800 (2× scale):

```bash
cargo test capture_docs_screenshots -- --ignored --nocapture
```

It needs macOS with a Metal GPU, but no screen-recording permission. It uses a temporary home folder with demo data, so your own history and settings never appear. Run it after changing the UI and look at every image before committing. Commit hashes in the images differ between runs.

## CI

On pushes to `main` and on pull requests: a check that `src/engine/` does not import `gpui`, then `cargo check --all-targets` and `cargo test`, all on macOS.

## Releasing

1. Set the version in `Cargo.toml`. The app and installers take it from there.
2. Push a tag such as `v0.2.0`.

The release workflow builds a `.dmg` and a `.pkg` for Apple silicon (arm64) and Intel (x86_64) and publishes them with `SHA256SUMS.txt`. The app has only an ad-hoc signature, the installers are unsigned, and nothing is notarised, so Gatekeeper warns on first open.
