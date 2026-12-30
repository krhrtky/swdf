#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
: "${SWDF_RUNNER_IMAGE:?set SWDF_RUNNER_IMAGE to an installed image digest}"
: "${SWDF_AGENT_IMAGE:?set SWDF_AGENT_IMAGE to an installed image digest}"
exec python3 test/docker/run.py
