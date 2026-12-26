#!/usr/bin/env bash
# Check every protocol model. Each design must hold, and each broken variant must fail.
#
#   proofs/check.sh            all models
#   proofs/check.sh handover   one model
#   proofs/check.sh handover/design        one file of a model
#   proofs/check.sh 'handover/broken-*'    several
#
# Needs Java 11 or later. Downloads the TLA+ checker once, pinned by checksum.
set -euo pipefail

VERSION=v1.7.4
SHA256=936a262061c914694dfd669a543be24573c45d5aa0ff20a8b96b23d01e050e88
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
jar=${TLA2TOOLS_JAR:-${XDG_CACHE_HOME:-$HOME/.cache}/worldsim-server/tla2tools-$VERSION.jar}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

sha256() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1; }

if [ ! -f "$jar" ]; then
  mkdir -p "$(dirname "$jar")"
  curl -fsSL -o "$jar.part" "https://github.com/tlaplus/tlaplus/releases/download/$VERSION/tla2tools.jar"
  mv "$jar.part" "$jar"
fi
[ "$(sha256 "$jar")" = "$SHA256" ] || { echo "Wrong checksum for $jar. Delete it and run again." >&2; exit 1; }

# Runs one configuration, and writes the verdict to a file of its own.
check() {
  cfg=$1
  dir=$(dirname "$cfg"); area=$(basename "$dir"); variant=$(basename "$cfg" .cfg)
  run=$work/$area-$variant
  mkdir "$run"
  cp "$dir"/*.tla "$cfg" "$run"
  module=$(basename "$dir"/*.tla .tla)
  # TLC unpacks its own modules in the temporary folder, so runs side by side cannot share one.
  mkdir "$run/tmp"
  (cd "$run" && java $memory -XX:+UseParallelGC -Djava.io.tmpdir="$run/tmp" -cp "$jar" tlc2.TLC -workers "$workers" $liveness -metadir "$run/states" \
    -config "$variant.cfg" "$module.tla") >"$run/log" 2>&1 || true

  # A broken variant names the check it must violate on its first line: \* expect: NeverLost
  # An "open" variant is a gap in the design that nobody has closed yet.
  expected=$(sed -n '1s/^\\\* expect: //p' "$cfg")
  if [ -z "$expected" ]; then
    grep -q 'No error has been found' "$run/log" && verdict=ok || verdict=FAILED
    detail=$(grep -Eo '[0-9,]+ distinct states found' "$run/log" | tail -1 || true)
    # A test of the code compares its own count with this line.
    count=$(sed -n '1s/^\\\* situations: //p' "$cfg")
    if [ -n "$count" ] && [ "$detail" != "$count distinct states found" ]; then
      verdict=FAILED; detail="$detail, but the first line of $variant.cfg says $count"
    fi
  else
    grep -Eq "Invariant $expected is violated|Temporal properties were violated" "$run/log" && verdict=ok || verdict=FAILED
    detail="breaks $expected in $(grep -c '^State [0-9]*:' "$run/log" || true) states, as it should"
    if [[ $variant == open-* ]]; then
      if [ "$verdict" = ok ]; then
        verdict=OPEN; detail="breaks $expected: known gap, see \"To decide\" in docs/architecture.md"
      else
        detail="no longer breaks $expected. The gap may be closed: make it part of the design"
      fi
    fi
  fi
  printf '%-7s %-14s %-28s %s\n' "$verdict" "$area" "$variant" "$detail" >"$run/verdict"
  if [ "$verdict" = FAILED ]; then sed 's/^/    /' "$run/log" | tail -60 >>"$run/verdict"; fi
}
export -f check
export work jar workers memory liveness

# The broken variants stop early, so they run side by side. The others need every core.
cores=$(getconf _NPROCESSORS_ONLN)
list() {
  if [ -d "$here/${1:-}" ] || [[ $1 != */* ]]; then
    find "$here"/${1:-*} -name '*.cfg'
  else
    find "$here/${1%/*}" -name "${1##*/}.cfg"
  fi | sort
}
workers=1; memory=; liveness=
list "${1:-}" | sed '\,/design[^/]*$,d' | xargs -P "$cores" -I{} bash -euo pipefail -c 'check "$1"' _ {}
# A design runs alone, so it can use most of the memory. It checks what must happen in the end only once, when it has
# every state: to check it along the way finds a mistake sooner, but there should be none.
workers=$cores; memory=-XX:MaxRAMPercentage=70; liveness='-lncheck final'
list "${1:-}" | sed -n '\,/design[^/]*$,p' | xargs -I{} bash -euo pipefail -c 'check "$1"' _ {}

cat "$work"/*/verdict
! grep -q '^FAILED' "$work"/*/verdict
