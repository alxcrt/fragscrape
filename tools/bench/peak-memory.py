#!/usr/bin/env python3
"""Peak memory of a command: its largest resident set, what `/usr/bin/time -v` calls
"Maximum resident set size" (this machine has no /usr/bin/time).

  python3 tools/bench/peak-memory.py target/release/examples/pixels cutout tools/bench/pixels/photo-1500.jpg tools/bench/pixels/matte-1024.png /tmp/cut
  python3 tools/bench/peak-memory.py mise exec node@22 -- node tools/bench/pixels.cjs --once cutout_refine_matte
"""
import resource
import subprocess
import sys
import time

start = time.monotonic()
status = subprocess.run(sys.argv[1:]).returncode
seconds = time.monotonic() - start
print(f"{resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss / 1024:.1f} MB peak, {seconds:.2f} s", file=sys.stderr)
sys.exit(status)
