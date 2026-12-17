"""Run: python3 bench/scan.py OUTPUT_DIR RELEASE_BINARY [SECOND_BINARY].

Use a fresh output directory to record goldens; reuse it to check later runs.
The first binary seeds the warm cache. No external GitHub traffic or tokens.
"""

import hashlib
import json
import re
import statistics
import subprocess
import sys
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path


def encode(value):
    return json.dumps(value, separators=(",", ":")).encode()


def fixture():
    # Many inactive weeks are normal for older GitHub repositories.
    stats = encode([
        {"author": {"login": f"user{i}", "type": "User"},
         "weeks": [{"w": 1609632000 + j * 604800, "a": 4, "d": 2, "c": 1}
                   if (i + j) % 5 == 0 else
                   {"w": 1609632000 + j * 604800, "a": 0, "d": 0, "c": 0}
                   for j in range(208)]}
        for i in range(48)
    ])
    responses = {"/search/issues": encode({"items": [], "total_count": 0})}
    for owner, size in [("small", 1), ("large", 48)]:
        responses[f"/users/{owner}"] = encode({"login": owner, "type": "Organization"})
        repos = [{"name": f"repo{i}"} for i in range(size)]
        responses[f"/orgs/{owner}/repos"] = encode(repos)
        for repo in repos:
            responses[f"/repos/{owner}/{repo['name']}/stats/contributors"] = stats
    return responses


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        data = self.server.data[self.path.split("?")[0]]
        self.send_response(200)
        self.send_header("Content-Length", str(len(data)))
        self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(data)
        self.server.finished.append(time.perf_counter())

    def log_message(self, *args):
        pass


def run(binary, scenario, server, root, golden):
    owner = "small" if scenario == "small" else "large"
    cache = root / ("small" if owner == "small" else "large")
    if scenario != "warm" and cache.exists():
        for entry in cache.iterdir():
            entry.unlink()
    server.finished = []
    cmd = [binary, owner, "--api-url", "http://127.0.0.1:18973",
           "--year", "2024", "--format", "tsv", "--top", "0"]
    start = time.perf_counter()
    result = subprocess.run(cmd, capture_output=True, timeout=30,
                            env={"DEVSTATS_NO_GH": "1", "DEVSTATS_CACHE_DIR": str(cache)})
    elapsed = time.perf_counter() - start
    if result.returncode or len(result.stdout.splitlines()) != 48:
        raise RuntimeError((result.returncode, result.stderr, result.stdout[:200]))
    assert len(server.finished) == {"small": 5, "cold": 52, "warm": 0}[scenario]
    folder = golden / scenario
    recording = not folder.exists()
    folder.mkdir(parents=True, exist_ok=True)
    outputs = {"stdout": result.stdout, "stderr": result.stderr,
               "exit": str(result.returncode).encode()}
    for path in cache.iterdir():
        outputs[path.name] = re.sub(rb',"t":\d+,"url":', b',"t":0,"url":', path.read_bytes())
    if not recording:
        assert set(outputs) == {p.name for p in folder.iterdir()}
    for name, data in outputs.items():
        if recording:
            (folder / name).write_bytes(data)
        elif (folder / name).read_bytes() != data:
            raise ValueError(f"{scenario}: changed {name}")
    return elapsed * 1000, (max(server.finished, default=start) - start) * 1000


def main(golden, binaries):
    golden.mkdir(parents=True, exist_ok=True)
    (golden / "normalize.txt").write_text("Only cache envelope t (Unix write time) set to 0.\n")
    with ThreadingHTTPServer(("127.0.0.1", 18973), Handler) as server, \
            tempfile.TemporaryDirectory() as tmp:
        server.data = fixture()
        print("fixture", hashlib.sha256(b"".join(server.data.values())).hexdigest())
        threading.Thread(target=server.serve_forever, daemon=True).start()
        for scenario in ("small", "cold", "warm"):
            if scenario == "warm":
                run(binaries[0], "cold", server, Path(tmp), golden)
            samples = {b: [] for b in binaries}
            for i in range(-2, 20):
                for binary in binaries:
                    elapsed, last = run(binary, scenario, server, Path(tmp), golden)
                    print(scenario, binary, i, elapsed, last, flush=True)
                    if i >= 0:
                        samples[binary].append(elapsed)
                if i == 9 and all(max(v) - min(v) <= .1 * statistics.median(v)
                                  for v in samples.values()):
                    break
            for binary, values in samples.items():
                print("ms", scenario, binary, len(values), min(values),
                      statistics.median(values), max(values), flush=True)
        server.shutdown()


if __name__ == "__main__":
    main(Path(sys.argv[1]), sys.argv[2:])
