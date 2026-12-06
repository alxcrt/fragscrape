#!/usr/bin/env bash
# The whole harness in one command.
#
#   tools/e2e/run.sh old            the old service: seed, check the stand-in, record twice and
#                                   compare the two (they must be equal), measure
#   tools/e2e/run.sh new [SERVICE]  the new service (default: rust, i.e. tools/e2e/services/rust.json):
#                                   record, compare with the old recording, measure, compare the numbers
#   tools/e2e/run.sh all [SERVICE]  both, one after the other
#
# Settings (environment): PERFUMES=100000 SEED=1 DURATION=5 (seconds measured per run) JOBS=4
# (scenarios recorded at a time) OUT=tools/e2e/out ORACLE=<checkout of the old service>
# IMAGES=pixels (how images of old and new are compared: exact, pixels or shape)
# ACCEPT=<file of accepted differences for diff.cjs> (default: api-v3-differences.json).
#
# Everything is written under $OUT. Nothing leaves the machine: every step that starts a
# service runs in a network that has the loopback interface alone, and fails if anything
# tried to reach a host that is not stood in for.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
what="${1:-}"
service="${2:-rust}"
out="${OUT:-$here/out}"
perfumes="${PERFUMES:-100000}"
seed="${SEED:-1}"
duration="${DURATION:-5}"
jobs="${JOBS:-4}"
images="${IMAGES:-pixels}"
accept="${ACCEPT-$here/api-v3-differences.json}"
oracle=()
[ -n "${ORACLE:-}" ] && oracle=(--oracle "$ORACLE")
node() { mise exec node@22 -- node "$@"; }
say() { printf '\n==== %s ====\n' "$*"; }

prepare() {
  mkdir -p "$out"
  if [ ! -f "$out/seed.db" ] || [ ! -f "$out/seed.db.json" ]; then
    say "seeding $perfumes perfumes (seed $seed)"
    node "$here/seed.cjs" --perfumes "$perfumes" --seed "$seed" --out "$out/seed.db" "${oracle[@]}"
  fi
  if [ ! -f "$out/requests.json" ] || [ "$out/seed.db.json" -nt "$out/requests.json" ]; then
    say "the stand-in against the old service's parsers"
    node "$here/verify-stub.cjs" --db "$out/seed.db" "${oracle[@]}"
    say "the script of requests"
    node "$here/make-script.cjs" --db "$out/seed.db" --out "$out/requests.json"
  fi
}

old() {
  prepare
  say "recording the old service"
  node "$here/record.cjs" --db "$out/seed.db" --script "$out/requests.json" --out "$out/old.json" --jobs "$jobs" "${oracle[@]}"
  say "recording the old service once more"
  node "$here/record.cjs" --db "$out/seed.db" --script "$out/requests.json" --out "$out/old-again.json" --jobs "$jobs" "${oracle[@]}"
  say "the two recordings of the old service (must be equal)"
  node "$here/diff.cjs" "$out/old.json" "$out/old-again.json"
  say "measuring the old service, its database on disk"
  node "$here/measure.cjs" --db "$out/seed.db" --out "$out/measure-old.json" --duration "$duration" "${oracle[@]}"
  say "measuring the old service, its database in memory"
  node "$here/measure.cjs" --db "$out/seed.db" --out "$out/measure-old-ram.json" --duration "$duration" --storage ram "${oracle[@]}"
}

new() {
  prepare
  [ -f "$out/old.json" ] && [ -f "$out/measure-old.json" ] && [ -f "$out/measure-old-ram.json" ] || { echo "no recording of the old service in $out: run '$0 old' first" >&2; exit 2; }
  local status=0
  say "recording the new service ($service)"
  node "$here/record.cjs" --db "$out/seed.db" --script "$out/requests.json" --out "$out/new.json" --jobs "$jobs" --service "$service" "${oracle[@]}" || status=$?
  say "old against new"
  node "$here/diff.cjs" "$out/old.json" "$out/new.json" --images "$images" ${accept:+--accept "$accept"} | tee "$out/diff.txt" || status=$?
  say "measuring the new service, its database on disk"
  node "$here/measure.cjs" --db "$out/seed.db" --out "$out/measure-new.json" --duration "$duration" --service "$service" "${oracle[@]}" || status=$?
  say "measuring the new service, its database in memory"
  node "$here/measure.cjs" --db "$out/seed.db" --out "$out/measure-new-ram.json" --duration "$duration" --storage ram --service "$service" "${oracle[@]}" || status=$?
  say "the numbers side by side: on disk"
  node "$here/compare.cjs" "$out/measure-old.json" "$out/measure-new.json" --out "$out/compare.md"
  say "the numbers side by side: in memory"
  node "$here/compare.cjs" "$out/measure-old-ram.json" "$out/measure-new-ram.json" --out "$out/compare-ram.md"
  return "$status"
}

case "$what" in
  old) old ;;
  new) new ;;
  all) old; new ;;
  *) sed -n '2,17p' "$0" | sed 's/^# \{0,1\}//'; exit 2 ;;
esac
