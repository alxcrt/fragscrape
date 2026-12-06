#!/usr/bin/env bash
# Requests per second and memory of the two servers under the same load: the kit's example
# server (examples/http_server.rs, a release build) and the minimal Express application of
# tools/bench/http.cjs, each asked GET /api/perfumes/:id?limit=5 over 64 connections for
# 10 seconds by examples/http_load.rs. Everything stays on this machine.
#
#   cargo build --release --example http_server --example http_load
#   tools/bench/http-load.sh
#
# Prints, for each: the load's own line, and the server's memory (resident now and at its
# highest, from /proc) before and after the load.
set -euo pipefail
cd "$(dirname "$0")/../.."

KEY=bench-key-0123456789abcdef
ASK='/api/perfumes/9828?limit=5'
LOAD=target/release/examples/http_load

memory() { grep -E 'VmRSS|VmHWM' "/proc/$1/status" | tr -s '\t ' ' ' | tr '\n' ';'; echo; }

measure() {
  local name=$1 port=$2 pid=$3
  for _ in $(seq 1 100); do curl -s -o /dev/null "http://127.0.0.1:$port/" && break; sleep 0.1; done
  echo "== $name"
  echo "idle:  $(memory "$pid")"
  "$LOAD" "127.0.0.1:$port" "$ASK" 64 10 "X-API-Key: $KEY"
  echo "after: $(memory "$pid")"
  kill "$pid"
  wait "$pid" 2>/dev/null || true
}

API_KEYS=$KEY target/release/examples/http_server 3900 >/dev/null &
measure "Rust (examples/http_server.rs, release)" 3900 $!

mise exec node@22 -- node tools/bench/http.cjs --listen 3901 >/dev/null &
node_wrapper=$!
sleep 1
node_pid=$(pgrep -f 'tools/bench/http.cjs --listen 3901' | tail -1)
measure "Express (tools/bench/http.cjs)" 3901 "${node_pid:-$node_wrapper}"
