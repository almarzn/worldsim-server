#!/usr/bin/env bash
# Reruns the whole study. Needs cargo, ffmpeg, and python3 with osmium, numpy and Pillow.
# usage: run.sh WORK_DIR
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$1" && work=$(cd "$1" && pwd)
cargo build --release --manifest-path "$here/Cargo.toml"
study="$here/target/release/zoning-study"
settings="$here/results/tuned.tsv"
seeds=1,2,3,4,5
report() { python3 "$here/tools/report.py" "$@"; }
cd "$work"

[ -f montpellier.osm.pbf ] || curl -fsS -o montpellier.osm.pbf https://download.bbbike.org/osm/bbbike/Montpellier/Montpellier.osm.pbf
python3 "$here/tools/extract_map.py" montpellier.osm.pbf map

"$study" run map margin-0.tsv $seeds 16 ground 0 "$settings"
"$study" run map margin-25.tsv $seeds 16 ground 25 "$settings"
"$study" run map margin-50.tsv $seeds 16 ground 50 "$settings"
"$study" run map margin-25-air.tsv $seeds 16 air 25 "$settings"
report score margin-50.tsv

for scenario in RushHour Concert Convoy; do
  "$study" record map "recordings/$scenario" 1 "$scenario" Action 50 "$settings"
  python3 "$here/tools/check.py" "recordings/$scenario" 50
done
report video margin-50.tsv best.json
report video margin-25-air.tsv air.json margin-25.tsv
report video margin-0.tsv no-margin.json
python3 "$here/tools/video.py" map recordings best.json air.json no-margin.json zoning.mp4
