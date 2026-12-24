# Zone layout study

Which zone layout suits an open-world action game best? This prototype answers with 10,000 simulated players on the real map of Montpellier. It is throwaway code. It is not the load bench, and it measures no tick time.

## Decision rule, written before the first run

Every layout sees the same players on the same paths, with 16 servers.

1. **A layout qualifies** if, at rush hour, its busiest server carries less than 2 times the ideal share. Above that, extra servers bring nothing.
2. **The winner** has the lowest score among those. The score is the geometric mean of three numbers, each divided by the number of the fixed grid: ghosts per entity, handovers per minute, load of the busiest server.
3. **A win counts** only if it is larger than the spread between seeds, and if it survives other weights.

Load of a server = entities it owns + 0.25 per ghost it receives. The 0.25 is a guess, so other values are tried too.

## Answer

**Use 100 m cells handed to servers in groups, and hand an entity over only once it is 50 m past the line.**

Mean of 30 runs per layout: 3 scenarios, 2 mixes of players, 5 seeds. The score uses the rule above.

| Layout | Score | Score by seed | Ghosts per 100 players | Handovers per player per hour | Busiest server, 1 is ideal | Back within 5 s |
| --- | --- | --- | --- | --- | --- | --- |
| **100 m cells** | **0.885** | 0.878 to 0.897 | 31 | 11.2 | 1.80 | 0.7% |
| Weighted Voronoi | 0.930 | 0.917 to 0.947 | 35 | 11.9 | 1.74 | 0.04% |
| k-d tree | 0.983 | | 34 | 12.0 | 2.18 | 0.04% |
| Quadtree | 1.068 | | 42 | 12.6 | 2.12 | 0.4% |
| Fixed grid | disqualified | | 15 | 8.5 | 6.91 | 0.07% |

- **The margin decides the winner.** Without it, cells and Voronoi tie: 0.931 against 0.939, less than the spread between seeds. Cells follow streets, so 9% of their handovers bounced. The margin was added after the tuning runs showed those bounces.
- **The win holds** for the eight sets of weights and ghost costs that `report.py score` tries.
- **Voronoi stays a good second.** It balances slightly better and changes its map less often: 0 to 6 times in 19 minutes, against 1 to 16 for cells.
- **The fixed grid looks cheap because it does not share the work.** One server owns 39% to 47% of the players.
- **A concert has no good answer.** With 2,000 players on one square, the busiest server carries over 2 times the ideal share in every layout (median of the concert runs). Splitting the crowd copies it to the neighbors.
- **A separate layer for planes removes 31% of the handovers**, measured with cells and a 25 m margin. Planes are 2% to 5% of the players and cause about a third of the handovers. The layer takes one of the 16 servers.
- **Twice the servers** carry 1.8 times the players at rush hour, 1.6 with the convoy and 1.3 at the concert, with cells and a 25 m margin. The architecture asks for 1.7.

## What was simulated

- **Map:** 32 by 24 km around Montpellier, from the BBBike extract of OpenStreetMap, SHA-256 `5b45dfff...`. Real streets, one-way roads, the A9 and the airport runway.
- **Players:** half start where buildings are, half around the center. `Docs` uses the shares of `docs/architecture.md`. `Action` has 45% cars, 10% motorbikes on the motorway and 5% planes.
- **Time:** 20 minutes per run, 10 steps per second. The first minute is not measured.
- **Fairness:** every layout got its own settings on seeds 101 and 102. Results use seeds 1 to 5. Adaptive layouts see the same census and wait 30 s between two maps.
- **Updates:** 20 per second per ghost. Traffic from servers to gateways is the same for every layout, so it is left out.

## What this does not tell you

- **No tick time.** Load is a count of entities, not milliseconds. The load bench still has to confirm the choice.
- **Players only.** Characters run by the server would add ghosts and handovers.
- **The probes are approximate.** Ghosts come from 24 points around each entity. `tools/check.py` recounts them from the recording with another method and finds at most 2.3% of difference.

## Run it again

`run.sh WORK_DIR` downloads the map, repeats the final runs, recounts the recordings and draws the video. `results/` holds the numbers behind this page. The map changes every week, so a new download gives slightly different numbers.

Map data © OpenStreetMap contributors, [ODbL](https://www.openstreetmap.org/copyright).
