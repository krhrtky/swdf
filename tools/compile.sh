#!/bin/sh
set -eu

if [ "$#" -lt 2 ]; then
  echo "usage: sh tools/compile.sh OUTPUT_DIR MODEL.qnt ..." >&2
  exit 2
fi

apalache_version=0.62.4
work=$(cd "$1" && pwd)
shift
for model do
  source_dir=$(cd "$(dirname "$model")" && pwd)
  name=$(basename "$model" .qnt)
  (cd "$work" && quint compile "$source_dir/$name.qnt" --target=tlaplus --apalache-version="$apalache_version" --out="$name.tla")
done

jar=${APALACHE_JAR:-"$HOME/.quint/apalache-dist-$apalache_version/apalache/lib/apalache.jar"}
for module in Apalache Variants; do
  unzip -p "$jar" "tla2sany/StandardModules/$module.tla" > "$work/$module.tla"
done
