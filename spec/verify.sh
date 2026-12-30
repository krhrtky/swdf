#!/bin/sh
set -eu

spec=$(CDPATH= cd "$(dirname "$0")" && pwd -P)
work=$(mktemp -d "${TMPDIR:-/tmp}/swdf-verify.XXXXXXXX")
work=$(CDPATH= cd "$work" && pwd -P)
trap 'rm -rf "$work"' EXIT

hash_verification_inputs() (
    cd "$1"
    export LC_ALL=C
    shasum -a 256 *.json *.cjs *.md verify.sh check_model.py Factory.model/*.cfg Factory.model/*.tla
)

hash_verification_inputs "$spec" > "$work/inputs.sha256"
cp "$spec"/*.json "$spec"/*.cjs "$spec"/*.md "$spec/verify.sh" "$spec/check_model.py" "$work/"
cp -R "$spec/Factory.model" "$work/"
if [ -n "${TLA2TOOLS_JAR:-}" ]; then
    cp "$TLA2TOOLS_JAR" "$work/tla2tools.jar"
else
    curl -fsSL --proto '=https' --max-time 120 --retry 2 \
        https://github.com/tlaplus/tlaplus/releases/download/v1.7.4/tla2tools.jar \
        -o "$work/tla2tools.jar"
fi

cd "$work"
printf '%s  tla2tools.jar\n' 936a262061c914694dfd669a543be24573c45d5aa0ff20a8b96b23d01e050e88 | shasum -a 256 -c -
npm ci --ignore-scripts --no-audit --no-fund
export TMPDIR="$PWD"
export NODE_PATH="$PWD/node_modules"
export TLA2TOOLS_JAR="$PWD/tla2tools.jar"
hash_verification_inputs "$work" | cmp inputs.sha256 -
node check_mutations.cjs
python3 check_model.py
hash_verification_inputs "$work" | cmp inputs.sha256 -
hash_verification_inputs "$spec" | cmp inputs.sha256 -
shasum -a 256 inputs.sha256
