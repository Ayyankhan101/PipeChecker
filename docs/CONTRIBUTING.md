# Contributing to PipeChecker

Thank you for your interest in contributing! 🎉

## Quick Start

1. Fork the repository
2. Clone your fork: `git clone https://github.com/Ayyankhan101/PipeChecker.git`
3. Create a branch: `git checkout -b feature/my-feature`
4. Make your changes
5. Run tests: `cargo test`
6. Format code: `cargo fmt`
7. Submit a pull request

## Development Setup

```bash
# Install Rust
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh

# Build
cargo build

# Run tests
cargo test

# Run locally
cargo run -- tests/fixtures/github/valid.yml
```

## Adding New Features

### Adding a New CI Platform

1. Create parser in `src/parsers/yourplatform.rs`
2. Implement `parse()` function returning `Pipeline`
3. Add to `src/parsers/mod.rs`
4. Add test fixtures in `tests/fixtures/yourplatform/`

### Adding a New Auditor

1. Create auditor in `src/auditors/yourauditor.rs`
2. Implement `audit(&Pipeline) -> Result<Vec<Issue>>`
3. Add to `src/lib.rs` audit pipeline
4. Add tests

## Code Style

- Run `cargo fmt` before committing
- Run `cargo clippy` and fix warnings
- Write tests for new features
- Update documentation

## Testing

```bash
# Run all tests
cargo test

# Run specific test
cargo test test_name

# Run with output
cargo test -- --nocapture
```

The dashboard (`pipechecker gui`) also has browser and API tests in `tests/ui`. They start the real server on a
throwaway `HOME` with five small workflows, so they never touch your files or `~/.pipechecker`. The page is compiled
into the binary, so build first:

```bash
cargo build
cd tests/ui
npm ci
npx playwright install chromium   # once
npm test
```

CI runs them as the "Dashboard" job. Only the macOS system window (`/pick`) is not covered, since it opens a real
window.

## Commit Messages

Use conventional commits:
- `feat: add GitLab CI support`
- `fix: handle missing job dependencies`
- `docs: update README examples`
- `test: add circular dependency tests`

## Questions?

Open an issue or discussion on GitHub!
