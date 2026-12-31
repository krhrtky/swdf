import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import uuid


def docker(*args):
    return subprocess.check_output(["docker", *args], text=True, timeout=20).strip()


def run(path):
    # Use a private copy to keep parallel cargo builds from replacing the attested executable.
    result = subprocess.check_output(["cargo", "test", "--locked", "--offline", "--lib",
                                      "--features", "typescript",
                                      "--no-run", "--message-format=json"], text=True)
    binaries = [m["executable"] for m in map(json.loads, result.splitlines())
                if m.get("executable") and m["target"]["name"] == "swdf"]
    if len(binaries) != 1:
        raise RuntimeError("cannot identify the swdf test executable")
    test = shutil.copy(binaries[0], path / "docker-test")
    name = "demo::docker::docker_cli"
    if f"{name}: test" not in subprocess.check_output([test, "--list", "--ignored"], text=True):
        raise RuntimeError("missing Docker test")
    for key in ["SWDF_RUNNER_IMAGE", "SWDF_AGENT_IMAGE"]:
        image = os.environ[key]
        if not re.fullmatch(r"[a-z0-9][a-z0-9._:/-]*@sha256:[0-9a-f]{64}", image):
            raise RuntimeError("image digest required")
        docker("image", "inspect", "--format", "{{.Id}}", image)
    proxy = docker("image", "inspect", "--format", "{{.Id}}", os.environ.get("SWDF_PROXY_IMAGE", "python:3.11-slim"))
    if docker("ps", "-aq", "--filter", "name=^/swdf-model$"):
        raise RuntimeError("swdf-model is already in use")
    network = docker("network", "create", "--internal", "swdf-" + uuid.uuid4().hex)
    try:
        env = dict(os.environ, SWDF_TEST_NETWORK=network, SWDF_PROXY_IMAGE=proxy, SWDF_FIXTURE_CANARY="fixture-marker")
        subprocess.run([test, "--ignored", "--exact", name, "--nocapture"], env=env, check=True)
    finally:
        for cid in docker("ps", "-aq", "--filter", "label=swdf-test=" + network).splitlines():
            docker("rm", "-f", cid)
        docker("network", "rm", network)


with tempfile.TemporaryDirectory(prefix="swdf-docker-") as directory:
    run(Path(directory))
