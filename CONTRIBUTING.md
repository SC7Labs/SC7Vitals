# Contributing to SC7Vitals

Thanks for helping improve native Linux monitoring. Start with a short issue describing what you observed, the smallest reproduction and your desktop setup. For a sensitive problem, use [private reporting](SECURITY.md). Contributions are licensed under [MIT](LICENSE).

## Build and test

Follow the [build instructions](docs/DEPLOYMENT.md#build-from-source) on an isolated development machine. Fetch dependencies once with `cargo fetch --locked`. The following checks use the prepared Cargo cache.

```sh
cargo fmt --all --check
cargo clippy --offline --locked --all-targets -- -D warnings
cargo test --offline --locked
cargo test --offline --locked --lib inference:: -- --ignored
cargo build --offline --locked --release
workspace/build.sh
python3 tests/install_launcher_tests.py
tests/cosmic_files_parity_tests.sh
```

The compositor build uses pinned upstream Git objects. See the build instructions for offline mirrors. Inference adapters use local loopback fixtures. Run integration and installation tests on a disposable desktop. Keep real recordings, logs, private paths, prompts and account details out of issues and commits.

## Pull requests

- Keep the change focused and include a regression check. List the desktop, kernel, driver and hardware you tested and any limits.
- For each counter, document units, origin, sampling period, missing values, resets and derived estimates. Keep collection bounded and away from the UI thread.
- Use aggregate metrics for model servers. Exclude prompts, generated text, secrets and session identifiers.
- Check graphs and controls at small and wide sizes. Use synthetic data for visual tests and validate keyboard access.
- Test installation changes with disposable XDG directories and a path containing spaces. Verify repeat installation, removal, upgrade and recovery.
- Preserve dependency notices and the separation between embedded COSMIC Files and desktop applications.
