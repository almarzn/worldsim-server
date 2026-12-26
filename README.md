# worldsim-server

A multiplayer simulation server in Rust, for people who make MMO-type games.

It runs the world: characters, vehicles, sight, shots and everything that remembers what players did. The game shows it. You bring your own world and your own rules, as a universe that plugs into a neutral core.

| Read | For |
|---|---|
| [docs/architecture.md](docs/architecture.md) | How it works, and why |
| [docs/rules.md](docs/rules.md) | What no agent may deviate from |
| [proofs/README.md](proofs/README.md) | What is proven, and with which tool |
| [CLAUDE.md](CLAUDE.md) | The short version an agent loads every time |

## Set up

1. Install [mise](https://mise.jdx.dev), for instance with `npm install -g @jdxcode/mise@2026.12.16`. You also need [rustup](https://rustup.rs), and Java 11 or later for the protocols.
2. In this folder, install the tools and turn on the pre-commit hook:

   ```bash
   mise trust && mise install && mise run setup
   ```

3. Check everything, then the protocols:

   ```bash
   mise run check
   mise run proofs
   ```

4. In a terminal, in this folder, run `claude` and trust the folder.
5. In Claude Code:

   ```
   /plugin marketplace add michael-denyer/pstack-claude
   /plugin install pstack@pstack-claude
   /pstack:setup-pstack
   ```

### In the cloud

To work from [claude.ai/code](https://claude.ai/code) or the mobile app instead:

1. On [claude.ai/customize/plugins](https://claude.ai/customize/plugins), add the marketplace `michael-denyer/pstack-claude` and turn on `pstack`. A cloud session does not add the marketplace that this repository declares, so this step is needed once per account.
2. Start a new session on this repository.
3. Optional: run `/pstack:setup-pstack` to choose the models, and pick the project sheet when it asks. Once committed, it reaches every cloud session.

`CLAUDE.md`, the rules and `zone-protocols` come with the clone. Java is already installed there. mise is not: the agent runs steps 1 and 2 of the set-up above before its first check.

## Play

```bash
mise run play
```

It starts a zone server, a gateway, the police, 40 bots, 150 passers-by, 40 cars in the traffic, 20 to drive and a web page on <http://127.0.0.1:8080>. Walk with the arrow keys or WASD. Press F to draw a weapon, and see who runs, who calls and who comes for you. Click to fire at a point, or hold Space to fire where you look. Press E beside a parked car to get in, drive with the same keys, and press E again to get out. To be left alone, put it away and stay out of sight. Ctrl-C stops everything.

- `mise run play montpellier.world` plays on the real city. The next section says how to prepare it.
- `--bots 200` changes the number of bots, `--characters 500` the number of passers-by, `--traffic 100` the number of cars in the traffic, and `--rides 50` the number of cars to drive. Where players are many, passers-by make way.
- `--patrol 20` makes 20% of them officers. It is 8% unless told otherwise.
- `--listen 0.0.0.0:8080` lets a phone on the same network open the page. Anyone else on that network can too.

## The real map

Download the Montpellier extract of [BBBike](https://download.bbbike.org/osm/bbbike/Montpellier/), then turn it into the shapes and the lanes that `navigation` reads:

```bash
cargo run --release --bin map -- import Montpellier.osm.pbf montpellier.map
cargo run --release --bin map -- prepare montpellier.map montpellier.world
```

The second step builds the navigation mesh. It takes 6 to 7 minutes on 4 cores. A zone server then loads the `.world` file in a few seconds.

Never commit any of these files. The data is © OpenStreetMap contributors, under the [ODbL](https://www.openstreetmap.org/copyright), and so are the files made from it.

## Playbooks

Playbooks are step lists that the agent follows. Type `/pstack:poteto-mode` and your request, and it picks one. To force one, name it in the request.

| You want to | Playbook | Example |
|---|---|---|
| Add something | Feature | `/pstack:poteto-mode add the gateway reconnection` |
| Fix something | Bug fix | `/pstack:poteto-mode an entity freezes after two quick handovers. Reproduce it first` |
| Try an idea cheaply | Prototype | `/pstack:poteto-mode prototype two ways to give border cells to a neighbor` |
| Make something faster | Perf issue | `/pstack:poteto-mode ticks take 48 ms in the concert scenario. Find out why` |
| Push one number for hours | Hillclimb | `/pstack:poteto-mode hillclimb the tick time of the rush hour scenario to 25 ms` |
| Understand something | Investigation | `/pstack:poteto-mode how does a hit cross a border?` |
| Leave it running | Autonomous run | `/pstack:poteto-mode I am going to bed. Finish the replay bench` |

Every playbook ends with proof on the running program, then a PR.

After each push to the PR, a separate agent compares the change with the architecture on `main`. It leaves a review comment on each broken rule, changed decision or undocumented part. The steps are in [.agents/playbooks/architecture-check.md](.agents/playbooks/architecture-check.md). To run it yourself, type `/architecture-check` and the PR number. When the same comment comes back, `/pstack:correct` turns it into a check.

## First run

This prompt lets the agent split the work itself:

```
/pstack:poteto-mode Read docs/rules.md and docs/architecture.md. Build the first working version of worldsim-server.

Split the work yourself and run as much as possible in parallel, one worktree per agent.

- Start with the contracts: the traits between parts and the Protobuf messages. Merge them before
  anything else starts. Changing one later needs its own PR, seen by every agent that uses it.
- Everyone builds on ZoneLayout with a single zone, then a fixed grid. One dedicated agent looks for
  the best split on the load bench and reports the numbers. Nobody waits for it.
- Build the replay bench early. Every other agent needs it to prove its work.
- Run proofs/check.sh in CI.
- Leave the items under "To decide" open. Bring me what would settle them.

Done when the replay bench loses no saved entity and duplicates none on every failure scenario, and
the load bench reports every measurement in the architecture for 10,000 bots.

Show me your split before you launch the agents.
```
