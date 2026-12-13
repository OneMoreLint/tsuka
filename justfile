# Show available recipes
default:
    @just --list

# Run all CI checks locally (fmt, clippy, test, korsai)
check: fmt-check clippy test korsai

# Format Rust code
fmt:
    cargo fmt

# Check formatting without modifying files
fmt-check:
    cargo fmt --check

# Run Clippy with warnings denied
clippy:
    cargo clippy --all-targets --locked -- -D warnings

# Run unit and fixture tests
test:
    cargo test --locked

# Run whole-workspace architecture lints via korsai
korsai:
    korsai check .

# Update fixture snapshots after intentional diagnostic changes
bless:
    TSUKA_BLESS=1 cargo test --locked
