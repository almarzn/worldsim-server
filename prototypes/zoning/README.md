# Zone layout study

Which zone layout suits an open-world action game best? This prototype answers with 10,000 simulated players on the real map of Montpellier. It is throwaway code. It is not the load bench, and it measures no tick time.

## Decision rule

Every layout sees the same players on the same paths, with 16 servers.

1. **No cut interaction.** Two players who fight, chase or travel together are always on the same server. The user set this rule.
2. **A layout qualifies** if its busiest server carries less than 2 times the ideal share, in the median run of each mood. Above that, extra servers bring nothing.
3. **The winner** has the lowest score among those. The score is the geometric mean of three numbers, each divided by the number of the fixed grid: ghosts per player, handovers, load of the busiest server.

Load of a server = players it owns + 0.25 per ghost it receives. The 0.25 is a guess, so other values are tried too.

## Answer

**100 m cells, with groups that change server together.** Two results, independent of each other:

1. **The handover rule brings cut interactions to zero, in all five layouts.** No layout does it alone.
2. **Among the layouts, 100 m cells cost the least.**

Mean of 10 runs per layout: 2 moods, 5 seeds.

| Layout, groups together | Score | Ghosts per 100 players | Handovers per player per hour | Busiest server, 1 is ideal | Cut interactions |
| --- | --- | --- | --- | --- | --- |
| **100 m cells** | **0.824** | 24.9 | 7.9 | 1.43 | 0 |
| Weighted Voronoi | 0.940 | 31.2 | 8.9 | 1.50 | 0 |
| Quadtree | 1.070 | 37.7 | 9.9 | 1.62 | 0 |
| k-d tree | disqualified | 26.7 | 8.2 | 2.11 | 0 |
| Fixed grid | disqualified | 14.5 | 5.3 | 6.35 | 0 |

- **Cells beat Voronoi in 10 runs of 10**, by 6% to 17%. They also win under the eight sets of weights and ghost costs that `report.py score` tries.
- **Voronoi is the second choice.** Its map changes 2 times in 19 minutes, against 12 for cells.
- **The group rule is almost free.** With cells it adds 2% of ghosts and 1% of handovers.
- **The margin still matters.** Without it, 9% of the handovers of cells bounce back within 5 s. With 50 m it is 1.1%, with 75 m 0.8% and with 100 m 0.6%. The limit in `docs/architecture.md` is 1%, so 75 m is the choice. It adds 1% of ghosts and removes 5% of handovers. Cells win without a margin too, in 4 runs of 4.

## The group rule

| | Each player alone, cells | Groups together, cells |
| --- | --- | --- |
| Shots between two servers | 1.5% | 0 |
| Chases between two servers | 1.7% | 0 |
| Friends on two servers | 0.1% | 0 |

- **A group has one server.** It changes server once every member is 50 m past the line, and all members change at the same step.
- **A fight keeps its ground.** The circle of 100 m around it belongs to one server until the fight ends. Fights whose circles overlap share one server. A new zone map moves them as a whole.
- **The two sides join one group when they reach the fight**, before the first shot.

**What a real server must add.** Here the groups are known in advance. In a game, a player can shoot a stranger across a border. That first shot crosses, then both sides can join one group. The move of a whole group is checked in `proofs/group`. The circle around a fight belongs to the prototype only. A real server does not need it, because fighters stay together through their group.

## How big a group can get

**Who should join a group?** Three rules, on two recordings of 19 minutes, counting only the groups that hold a fighter:

| Who joins | Largest group, `Calm` | Largest group, `Wild` |
| --- | --- | --- |
| **Only players who interact** | 10 | 22 |
| Also the fights less than 200 m apart | 46 | 275 |
| Also everyone within 100 m of a fight | 201 | 831 |

In a city, bystanders link one fight to the next. So they must stay out of the group.

**How many players can one group have?** One giant fight in the world, 100 m cells, 75 m margin. Busiest server, 1 is ideal, mean of 4 runs:

| Players in the giant fight | 16 servers, 625 players each | 32 servers, 312 players each |
| --- | --- | --- |
| None | 1.56 | 1.89 |
| 100 | 1.49 | 1.94 |
| 200 | 1.58 | 2.12 |
| 300 | 1.59 | 2.09 |
| 400 | 1.60 | 2.37 |
| 600 | 1.75 | 2.68 |
| 800 | 1.94 | 3.24 |

- **Up to a third of the average server, a giant fight changes nothing** beyond the spread between runs. That is 200 players with 16 servers, and 100 with 32.
- **Runs differ a lot**, from 1.39 to 1.68 with 16 servers and no giant fight. So the exact point where it starts to hurt is not known. A third is on the safe side.
- **No interaction is cut**, whatever the size.
- **With 32 servers, one run out of four is already above 2 with no giant fight.** For 10,000 players on this map, zones are getting small.

## What was simulated

- **Map:** 32 by 24 km around Montpellier, from the BBBike extract of OpenStreetMap, SHA-256 `5b45dfff...`. Real streets, one-way roads, the A9 and the airport runway.
- **Group sizes:** a bell curve around 1.5. Measured on 20,000 draws: 32% of 1, 32% of 2, 21% of 3, 9% of 4, 3% of 5, and 2% from 6 to 12. The sides of a fight follow the same curve, and one fight in four is uneven by one.
- **Where:** 200 spots attract players unevenly. 96% of the 100 m squares are empty at any moment, and the fullest 1% hold 55% of the players.
- **Moving:** alone or in groups, standing, on foot, by car with 4 seats, by motorbike with 2. A large group takes several cars that follow each other. Planes are 1% of the players and use the same zones as the ground.
- **Chases:** a car with 1 or 2 fugitives, then 2 or 3 cars of 2 hunters, 1.5 to 5 s behind.
- **Fights:** two sides drive to a spot, shoot from two buildings 60 m apart, once per second each, then go to a spot nearby. A duel lasts about one minute, a large fight up to five.
- **`Calm`:** about 20 fights and 30 chases at any moment. **`Wild`:** about 80 fights and 100 chases.
- **Time:** 20 minutes per run, 10 steps per second. The first minute is not measured.
- **Fairness:** every layout got its own settings on seeds 101 and 102, from `results/candidates.tsv`. Results use seeds 1 to 5. Adaptive layouts see the same census and wait 30 s between two maps.
- **Updates:** 20 per second per ghost. Traffic from servers to gateways is the same for every layout, so it is left out.

## What this does not tell you

- **No tick time.** Load is a count of players, not milliseconds. The load bench still has to confirm the choice.
- **Players only.** Characters run by the server would add ghosts and handovers.
- **The shares are guesses.** How many people walk, drive or fight comes from the user's description, not from a real game.
- **The probes are approximate.** Ghosts come from 24 points around each player. `tools/check.py` recounts two recordings with another method. It finds at most 1% of difference on ghosts, and exactly the same cut interactions.

## Earlier studies

| Players | Best | Second | Commit |
| --- | --- | --- | --- |
| Planes and a concert of 2,000 | Cells 0.885 | Voronoi 0.930 | `5843726` |
| Large gang wars, no planes | Cells 0.861 | Voronoi 0.891, within the spread | `0d7459e` |

A separate layer for planes removed 31% of the handovers in the first study, where planes were 2% to 5% of the players. At 1% it is left out for now, at the user's request.

## Run it again

`run.sh WORK_DIR` downloads the map, repeats the final runs, recounts the recordings and draws the video. `results/` holds the numbers behind this page. `wider-margins.tsv` has the runs with 75 m and 100 m, which `run.sh` does not repeat. `large-fight-*.tsv` have the runs with a giant fight. The map changes every week, so a new download gives slightly different numbers.

Map data © OpenStreetMap contributors, [ODbL](https://www.openstreetmap.org/copyright).
