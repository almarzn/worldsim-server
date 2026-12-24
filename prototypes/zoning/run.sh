#!/usr/bin/env bash
# Reruns the whole study. Needs cargo, ffmpeg, and python3 with osmium, numpy and Pillow.
# usage: run.sh WORK_DIR
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$1" && work=$(cd "$1" && pwd)
cargo build --release --manifest-path "$here/Cargo.toml"
study="$here/target/release/zoning-study"
first="$here/results/tuned.tsv"
settings="$here/results/no-planes-tuned.tsv"
seeds=1,2,3,4,5
report() { python3 "$here/tools/report.py" "$@"; }
cd "$work"

[ -f montpellier.osm.pbf ] || curl -fsS -o montpellier.osm.pbf https://download.bbbike.org/osm/bbbike/Montpellier/Montpellier.osm.pbf
python3 "$here/tools/extract_map.py" montpellier.osm.pbf map

# First study: planes and a concert.
with_planes="RushHour,Concert,Convoy planes"
"$study" run map margin-0.tsv $seeds $with_planes 16 ground 0 "$first"
"$study" run map margin-25.tsv $seeds $with_planes 16 ground 25 "$first"
"$study" run map margin-50.tsv $seeds $with_planes 16 ground 50 "$first"
"$study" run map margin-25-air.tsv $seeds $with_planes 16 air 25 "$first"
report score margin-50.tsv

# Second study: gang wars and no planes.
"$study" run map no-planes-margin-50.tsv $seeds RushHour,GangWar,Convoy no-planes 16 ground 50 "$settings"
report score no-planes-margin-50.tsv
report video no-planes-margin-50.tsv numbers.json

for scenario in RushHour GangWar Convoy; do
  "$study" record map "recordings/$scenario" 1 "$scenario" Action no-planes 50 "$settings"
  python3 "$here/tools/check.py" "recordings/$scenario" 50
done
python3 "$here/tools/video.py" map recordings numbers.json zoning.mp4
