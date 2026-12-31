#!/bin/sh
set -eu

case "$#:${1:-}" in
    0:|1:--spec|4:--pr) ;;
    *) echo "usage: $0 [--spec | --pr BASE HEAD MERGE]" >&2; exit 2 ;;
esac

root=$(CDPATH= cd "$(dirname "$0")" && pwd -P)
work=$(mktemp -d "${TMPDIR:-/tmp}/swdf-all.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
work=$(CDPATH= cd "$work" && pwd -P)

manifest() (
    cd "$1"
    export LC_ALL=C
    find src tests examples spec test .cargo -type f -print | sort | while IFS= read -r path; do
        shasum -a 256 "$path"
    done
    shasum -a 256 Cargo.toml Cargo.lock mise.toml verify.sh
)

manifest "$root" > "$work/start"
cd "$root"
cp -R src tests .cargo Cargo.toml Cargo.lock mise.toml test examples spec verify.sh "$work/"
cp "${TLA2TOOLS_JAR:-$(command -v tla2tools.jar)}" "$work/tla2tools.jar"
cd "$work"
printf '%s  tla2tools.jar\n' 936a262061c914694dfd669a543be24573c45d5aa0ff20a8b96b23d01e050e88 | shasum -a 256 -c -
manifest "$work" | cmp start -
export TLA2TOOLS_JAR="$work/tla2tools.jar"
export CARGO_TARGET_DIR="$work/target"
export TMPDIR="$work"

python3 spec/check_model.py --quick
if [ "${1:-}" != "--spec" ]; then
    cargo fmt --all -- --check
    export SWDF_MODEL_DIR="$work/models"
fi
cargo test --locked -p swdf-spec --test decisions
python3 -u spec/check_model.py
if [ "${1:-}" != "--spec" ]; then
    cargo tree --locked -p swdf --prefix none --color never > default.tree
    grep -q '^swdf v' default.tree
    if grep -E '^(oxc|rquickjs)([-_[:space:]]|$)' default.tree; then
        echo "TypeScript dependencies found in the default build" >&2
        exit 1
    fi
    cargo clippy --locked -p swdf --all-targets -- -D warnings
    cargo build --locked -p swdf
    cargo test --locked -p swdf --lib --test runtime -- --test-threads=4

    export SWDF_TRACE_DIR="$work/traces"
    mkdir "$SWDF_TRACE_DIR"
    cargo clippy --locked --workspace --all-features --all-targets -- -D warnings
    cargo build --locked --workspace --all-features
    if [ "${1:-}" = --pr ]; then
        if result=$(cd "$root" && "$work/target/debug/swdf" inspect-merge "$2" "$3" "$4" 2>&1); then
            printf 'SWDF inspect-merge %s\n' "$result"
        elif [ "$result" = PARENT ]; then
            echo "::notice::SWDF inspect-merge PARENT — head is not a single commit directly on base"
        else
            printf 'SWDF inspect-merge failed: %s\n' "$result" >&2
            exit 1
        fi
    fi
    target/debug/swdf-mutants --baseline
    if ! cargo test --locked -p swdf --all-features -- --test-threads=4 > runtime.log; then
        cat runtime.log
        exit 1
    fi
    cat runtime.log
    test "$(target/debug/swdf gate < spec/example.json)" = '"ALLOW_INTENT"'
    target/debug/swdf-mutants runtime.log target/debug/swdf
fi
manifest "$work" | cmp start -
manifest "$root" | cmp start -
shasum -a 256 start
