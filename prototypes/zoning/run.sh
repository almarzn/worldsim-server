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

"$study" run map final.tsv $seeds 16 50 "$settings" Alone,Together
report score final.tsv
report video final.tsv numbers.json

grep Cells "$settings" > cells.tsv
for servers in 16 32; do
  "$study" run map "large-fight-$servers.tsv" 1,2 $servers 75 cells.tsv Together 0,100,200,300,400,600,800
  report large "large-fight-$servers.tsv"
done

for mood in Calm Wild; do
  "$study" record map "recordings/$mood" 1 "$mood" 50 "$settings"
  python3 "$here/tools/check.py" "recordings/$mood" 50
  python3 "$here/tools/group_size.py" "recordings/$mood"
done
python3 "$here/tools/video.py" map recordings numbers.json zoning.mp4
