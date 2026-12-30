# Proofs

```bash
proofs/check.sh
```

It needs Java 11 or later and downloads the TLA+ checker once. The slowest model, `state-tree/`, can take more than an hour on four cores. To check one model, name it: `proofs/check.sh handover`. To check one file of it: `proofs/check.sh handover/design`. CI cuts `state-tree/` into several jobs, and does not repeat a proof that passed until its folder or `check.sh` changes. Every design must hold, and every broken variant must fail: a check that cannot fail proves nothing.

## Designs, with TLA+

| Model | In plain words | Explored |
|---|---|---|
| `handover/` | An entity moving between zones is never duplicated, never lost and never stuck, even when messages are lost, repeated or reordered. When a server crashes or gets cut off, another one brings the entity back from the store. A player who enters is not made twice | 3 zones, 2 handovers, 2 failures |
| `lease/` | Two servers never run one zone, even when messages to the store come late, never, or in another order | 2 servers, 2 questions or answers on their way for each, 6 steps of time |
| `group/` | Two servers never simulate members of one group. Nobody is duplicated, lost or stuck, while entities join and leave groups, messages arrive late or twice, and a server crashes in the middle | 3 zones, 2 entities, 2 handovers, 2 joins or leaves, 1 failure |
| `hit/` | A shot never counts twice, even when messages are lost or repeated, when two zones shoot at the target, when it changes zone, or when a server crashes. The zone of the target deals with every shot, unless a crash takes it back or the target is gone for good. No hit is sent for ever. The same for a passer-by, which the store does not know until it first changes zone | 2 shots from one zone: 2 moves, 1 crash on each side, 1 removal. From two zones: 1 move. No hit sent for ever: 1 shot with all of that, or 2 shots, 1 move, 1 crash of the target’s zone, 1 removal. For a passer-by that stays: 2 shots from two zones, 1 crash of each, 1 removal. For one that changes zone: 1 shot, 2 moves, 1 crash on each side, 1 removal, or 2 shots with no crash of the shooter’s zone |
| `state-tree/` | A transition leads where it says. Scores leave alone the states that its sequence goes through, and choose again there once it is over. A state that still runs does not start over. A finished state is replaced at the next step, unless something else leads elsewhere, a better state further up wins, or a sequence that crosses it is not over. A better state wins, unless a sequence keeps the active one. The character always does something if anything is open, and settles while nothing changes around it and no task ends | A tree with two groups that take the best score, one inside the other, and events. A tree with one group, events on two levels and two conditions. The same tree with four conditions, while nothing changes. 11 sets of closed states, one event or condition at a time |
| `reaction/` | A sequence goes to its end unless something new happens. A condition leads at once when it starts to hold, unless one before it did so or waits, and only once. A condition whose sequence was cut or failed leads again. A brief pause does not start it again, and once it has stopped, the character is not busy with it any more. After an event, a sequence never goes round for ever. A state that failed leaves room for the next best one, then comes back | 2 conditions, 1 event, a sequence of up to 3 states, a failure that lasts 3 steps, a move at any step. The states are side by side |
| `ai-save/` | A character is saved, changes server and comes back after a crash. None of its tasks starts or ends twice, and none is skipped. Its AI goes on like that of a twin who only paused since the save. When the tasks of its active states have changed, both start again from the top, which counts as a new start | 4 ticks, 2 saves, 1 move, 1 crash. With a change of AI: 3 ticks |
| `memory/` | What a character learns can arrive late, twice or in any order: it remembers the same things, and a rumor never replaces something surer | 3 subjects, 3 traces, room for 2 |
| `layout-switch/` | Two servers that run never use different maps at one tick. Every map that the store took counts in the end, and nobody waits forever, whether the coordinator dies or there are two | 3 zones, 2 new maps, 11 steps of time |
| `gateway/` | A player's connection follows its entity. No input is applied twice or out of order, an old connection never takes control back, the screen never goes back, and control returns once failures stop | Any number of zones, 2 crossings, 1 crash, 2 connections, 1 shot |
| `connection/` | A player who changes gateway is never put out by a connection of its own, even when the clock of a gateway is wrong. A connection known to have had the entity never takes it back from the device of another player | One device: 3 connections and 1 crash, or 2 connections, 1 crash, 1 departure of the entity and 1 forgotten session. Two devices: 2 connections, on one gateway or two |
| `driving/` | A player moves a ride at once, and the zone corrects it afterwards. A motion from before a correction never undoes it, even after a crash. Once the player stops, both have the ride at the same place | 3 motions, 3 decisions of the zone, crashes included |
| `crash/` | Two rides of two zones run into each other. One contact never pushes a ride twice, no ride is pushed alone, and every contact ends. A crash of either server breaks this in ways that the design accepts. The model has no clock: for it, a push that takes 1 s or more was dealt with | 2 contacts, 1 change of zone, and 1 crash of either server or rides that part by themselves |
| `pile-up/` | Several rides run into one ride of another zone. Every push counts once and none undoes another, no zone decides a crash that a push it knows of has ended, and every contact ends | 2 rides that push, in one zone or two: 2 contacts and 1 change of zone, or 2 contacts and 1 crash of the other server. In one zone: 3 contacts |
| `ride/` | A ride changes zone with its driver. It is never there twice, it is always where its driver is, and it is never lost, crashes included. One that was taken out of the world stays out. A ride that stands in its place can change zone alone | 3 zones, 2 players who take turns, 3 crossings, 2 crashes |
| `lane/` | A lane of the traffic goes from one zone to the next. Two rides are never at the same place on it, even when each zone sees the rides of the other late, and a ride that enters it leaves it at the other end unless a server that drives it dies | 2 rides that cross, 1 that a new server places, each 2 places long, 5 places on the lane, 1 crash of each server |
| `lane-switch/` | The map of the zones changes while rides drive along a lane, so its halves change hands. Two rides are never at the same place, a zone knows every ride where it drives, and each ride gets to its end, unless a server dies within seconds of the change: then they can be at one place, and still nobody gets stuck | 2 rides that cross, 1 that a new server places, each 2 places long, 4 places on the lane, 1 change of map or a change and back, 2 or 3 zones, 1 crash |
| `intention/` | A module ends up with one outcome for each intention, and nobody carries that intention out twice or after the module gave up. Whatever a zone says about it is true, even late | 3 zones, 2 moves, 1 crash, 1 restart |
| `stream-memory/` | A module without a database dies and starts again. It knows every intention that the bus held, before it sends another. It takes silence for an answer only when the bus held none | 2 intentions, 2 restarts |
| `case-level/` | How bad a case is outlives the module that decided it, even when the cause is too old to be read again | A new instance reads 4 steps back, notes every 2 steps, an outage of 2 steps, 3 restarts, 14 steps |

Each variant removes one precaution:

| Variant | What it removes | What goes wrong |
|---|---|---|
| `broken-no-freeze` | The sender stops simulating when it sends | Two zones simulate the entity |
| `broken-no-epoch-check` | An old handover is ignored | A repeated message creates a second copy |
| `broken-no-ack` | The sender keeps its copy until the acknowledgment | No server holds the entity any more |
| `broken-no-resend` | The handover is sent again | One lost message freezes the entity for good |
| `broken-no-store` | A new server loads the entities of the dead one | The entity vanishes |
| `broken-save-later` | A zone saves an entity before it simulates it | The replacement loads what another zone already has |
| `broken-late-snapshot` | The store refuses a save from a former owner | The entity goes back to a zone that no longer has it |
| `broken-same-epoch` | Loading an entity gives it a new epoch | A late handover creates a second copy |
| `broken-no-stop` | A server that is cut off stops by itself | The old and the new server both simulate |
| `broken-load-only-missing` | A server also loads over an older, frozen copy | One lost answer freezes the entity for good |
| `broken-no-marker` | A removed entity leaves a marker in the store | A late handover brings it back |
| `broken-enter-unasked` | The zone where players enter asks the store first | A player who is already in another zone comes twice |
| `broken-take-held` | The store gives a lease only when nobody has it | Two servers run the zone |
| `broken-no-stop`, in `lease/` | A server whose lease is not renewed stops by itself | Two servers run the zone |
| `broken-count-from-answer` | The time left counts from when the server asked | A slow answer makes the server go on too long |
| `broken-too-short` | The lease lasts longer than the server goes on without it | The old server still runs when the new one starts |
| `broken-zone-per-entity` | The zone is written once, in the record of the group | A crash splits the group between two servers |
| `broken-join-from-afar` | A server only joins groups that it simulates itself | Two zones simulate the entity |
| `broken-leave-too-early` | A group leaves once every write about its members is answered | Two zones simulate the entity |
| `broken-no-version-check` | The store refuses a write based on an old version | A repeated message creates a second copy |
| `broken-same-version` | Loading an entity gives its record a new version | A late write creates a second copy |
| `broken-leave-half-loaded` | A new server loads every member before the group leaves | The store accepts a write from a former owner |
| `broken-load-once` | A server goes on loading what the store puts in its groups | An entity is never simulated again |
| `broken-keep-old-copy` | A group that comes back replaces the old copy | Two zones simulate the entity |
| `broken-start-again` | A new server resumes the active task | What the task did when it started happens twice |
| `broken-two-ticks` | The AI, and what its tasks did to the character, are saved at the same tick | The AI does again what is already done |
| `broken-no-result` | The record holds the results not yet acted on | The character stays on a finished task |
| `broken-no-hold-saved` | The record says which state a transition chose | Scores undo the transition after a move |
| `broken-no-memory` | The record holds the short memory | The character forgets by crossing a border |
| `broken-tasks-unchecked` | A server compares the tasks of the active states with its own | It resumes a task that never started |
| `broken-no-forget` | The old tasks are dropped before the AI starts from the top | An old task never ends |
| `broken-older-save` | The store refuses a save older than the one it holds | A late copy takes the record back in time |
| `broken-no-hold`, in both models of the AI | Scores leave a state alone when a transition chose it | The transition is undone at once |
| `broken-forgets-hold`, in both | The AI notes where each sequence is | The same |
| `broken-half-held` | Scores also leave alone the groups on the way that were active before | The sequence is cut from further up |
| `broken-group-ends-first` | The end of a group waits for a sequence that crosses it | A stagger is cut because the task of the group around it finishes |
| `broken-stuck-group` | After an event, a sequence that leads to a group without a task is over when what is inside is over | The character never leaves that group for a better state |
| `broken-stuck-around` | Also when what is inside is a sequence of its own | The same |
| `broken-stays-there` | Once a sequence is over, the AI chooses again in every group it went through | The small bonus keeps the character where the sequence left it |
| `broken-choice-forgotten` | If another sequence keeps the character there, the AI chooses again after that one | A thief with two reasons to hide never comes out |
| `broken-result-ignored` | A finished state is replaced even when it has no transition | The character stays on a finished task |
| `broken-from-the-root` | A finished state is replaced under its parent | The end of a state inside a group undoes the transition to that group |
| `broken-running-restarted` | The same precaution | A group that still runs starts over |
| `broken-inner-first` | A better state above comes before the finished one | A group whose child finishes at every tick is never left |
| `broken-event-ignored`, `broken-result-not-followed` | An event, or the end of a state, leads where its transition says | The character goes elsewhere |
| `broken-empty-group` | A group with nothing open inside is closed | The character does nothing beside a state that is open |
| `broken-condition-unprotected` | Scores leave alone the states that the sequence of a condition goes through | The character leaves them, then comes back |
| `broken-condition-elsewhere` | Once that sequence leaves the state that the condition is written on, it goes on as after an event | The condition keeps the character in a place where it should not count |
| `broken-condition-too-late` | A condition leads nowhere when the state that it is written on is about to be left | A score and a condition pull the character back and forth at every tick |
| `broken-reaction-cut` | A condition that held already waits for the end of a sequence | A soldier under threat never staggers for more than a tick |
| `broken-hidden-condition` | The same, for a condition that another one hid when it started | The same, once the other one stops |
| `broken-sequence-cut` | The whole sequence, not only its first state | A citizen under threat aims, then never shoots |
| `broken-pulled-apart` | The same precaution | Two conditions that hold together cut each other for ever |
| `broken-written-after` | A new condition does not cut what one before it started | The same as `broken-reaction-cut`, for a lesser reason |
| `broken-out-of-order` | Nor does it pass one before it that waits | The first condition written comes last |
| `broken-with-event` | A condition that starts on the tick of an event leads one tick later | The character never sees the new threat |
| `broken-round-and-round` | After an event, a sequence that comes back to one of its states is over | A character on patrol never chooses again |
| `broken-rising-waits` | A condition that starts to hold does not wait | The character finishes its reaction before it sees a new threat |
| `broken-condition-stuck`, `broken-condition-holds-on` in `reaction` | The sequence of a condition is over once the condition has stopped | A thief hides for ever |
| `broken-brief-pause` | A condition stops only after a while | A fact that flickers cuts every reaction |
| `broken-cut-for-good` | A sequence that something cut starts again | A citizen who is hit on the run strolls under the threat |
| `broken-closed-for-good` | Also when a state of it closed | The same |
| `broken-failed-for-good` | A condition still counts after a failure | A guard who misses never attacks again |
| `broken-failed-condition` | Once its state has been left aside for a while | The guard attacks at every tick |
| `broken-again-and-again` | A condition has had its turn when its sequence is done | The character calls the police at every tick |
| `broken-finished-and-hit` | Even if an event leads elsewhere at that moment | The character calls the police twice |
| `broken-never-again` | A condition counts again once it has stopped holding | The next threat is ignored |
| `broken-end-ignored` | The end of the state that a condition names leads where it says | The character calls the police and never flees |
| `broken-score-before-condition` | After that state, the next condition comes before scores | The character goes elsewhere for a tick |
| `broken-failed-at-once` | A state that failed is left aside | It is tried at every tick, and the next best one never is |
| `broken-failed-alone` | Unless nothing else is open | The character does nothing |
| `broken-retry-cut` | A state that is tried again is not aside any more | A lesser state interrupts it |
| `broken-conditions-not-saved` | The record holds what is known of the conditions | A move makes the character call the police again |
| `broken-busy-not-saved` | The record holds what the character is busy with | A condition cuts the stagger after a move |
| `broken-failed-not-saved` | The record holds the states left aside | A move makes it try again at once |
| `broken-start-again-on-others` | A new server resumes the active task | Another entity receives an action twice |
| `broken-send-once` | A hit is sent again until the acknowledgment | A lost message loses the shot |
| `broken-frozen-answers` | A zone does not answer a hit on a frozen target | The hit counts on the copy that is thrown away |
| `broken-no-list` | A target remembers the shots it took | A repeated message counts twice |
| `broken-one-list` | The target keeps one list for each zone that shoots at it | The shot of one zone is taken for that of another, and is lost |
| `broken-list-left-behind` | The list goes with the target in the handover | A shot counts once in each zone |
| `broken-list-not-saved` | The list is in the record of the target | After a crash, a repeated message counts twice |
| `broken-two-records` | The list and the health are in the same record | After a crash, the target refuses a hit that its health has lost |
| `broken-forgets-too-early` | The target refuses a number older than its list | A late copy of a forgotten shot counts again |
| `broken-same-numbers` | A zone that restarts takes new numbers | A new shot is taken for an old one, and is lost |
| `broken-owner-unknown` | While nobody answers, the shooter’s zone asks the store who has the target | It sends the hit for ever to a zone that no longer has it |
| `broken-never-stops` | The shooter’s zone stops once the store does not have the target | It sends the hit for ever |
| `broken-silent-for-gone` | The last zone of a passer-by answers a hit on one that is gone | The shooter’s zone sends the hit for ever, because the store does not say that a passer-by is gone |
| `broken-forgets-who-left` | A zone says nothing about a passer-by that left it | It answers for it, and the hit is lost |
| `broken-no-record-stops` | The shooter’s zone goes on when the store has no record of a passer-by | One that never changed zone has none, and the hit is lost |
| `broken-just-left` | A zone remembers who has just left it | A shot at one that nobody else shows yet is lost |
| `broken-never-asks` | It asks the store about passers-by too | It sends the hit for ever to the zone that the passer-by left |
| `broken-latest-wins` | Of two traces about one subject, the surer stays | A rumor erases what was just seen |
| `broken-no-tie-break` | Equally sure traces are settled by time, then content | The first to arrive wins |
| `broken-drop-last` | Without room, the least sure subject goes | The last to arrive goes |
| `broken-goes-on` | A server that has not read the map for a while stops | It misses a map that counts, and two zones run different maps |
| `broken-counts-from-the-answer` | That while starts when the server asked | The same, after an answer that took long |
| `broken-coordinator-dates` | The store dates a map when it takes it | A map that arrives late counts before the servers have read it |
| `broken-two-at-once` | No new map while the last one does not count yet | A server that read the first map and then the third one does not know when the second one counts |
| `broken-too-soon` | A map counts only once every server that runs has read it | Two zones run different maps |
| `broken-no-packet-number` | The zone ignores a packet that is not newer | A repeated packet is applied twice |
| `broken-forget-input` | A handover carries the last input | The next zone applies a packet again |
| `broken-accept-old-packet` | After a crash, a packet sent before is ignored | The new server applies it again |
| `broken-forget-load` | A handover carries the tick of the last load | The same, one crossing later |
| `broken-no-connection` | The zone ignores an earlier connection | Two connections control the entity |
| `broken-old-connection` | A new server reads the connection number in the store | An old connection takes control back |
| `broken-no-shot-number` | The zone ignores a shot already fired | A shot counts twice |
| `broken-new-shot-number` | A shot keeps its number on a new connection | A shot counts twice |
| `broken-accept-old-shot` | After a crash, a shot fired before is not fired again | A shot counts twice |
| `broken-shot-sent-once` | A shot is sent until it is answered | A shot is lost without an answer |
| `broken-answer-frozen` | A frozen entity takes no input | A shot is answered but never fired |
| `broken-send-frozen` | A zone only sends what it simulates | The screen goes back |
| `broken-late-clock` | The receiver starts after the tick of the freeze | The screen goes back |
| `broken-show-last-arrived` | The client only shows a later tick | The screen goes back |
| `broken-look-once` | A gateway that hears nothing reads the store again | The player never gets control back |
| `broken-dead-gateway` | A client that hears nothing changes gateway | The player never gets control back |
| `broken-only-clocks` | A connection that the zone never had takes a higher number | The player is put out for no reason |
| `broken-raise-again` | A connection that the zone had does not | Two devices take the entity from each other |
| `broken-raise-for-late` | It only does so for an input sent after the player saw the other in control | A late packet puts the player out |
| `broken-note-at-input` | A gateway notes who has the entity as soon as the zone says so, not at the next input | The earlier device takes the entity back |
| `broken-keep-number` | A zone forgets the number of an entity that left | The player who comes back is ignored |
| `broken-no-placed` | The zone ignores a motion that starts from another decision | A late motion undoes a correction |
| `broken-count-decisions` | A decision is named by its tick | After a crash, a motion from before counts |
| `broken-start-at-once` | The client waits for a state of the ride as new as the decision | It drives on from the place that was refused |
| `broken-hear-the-past` | The client only takes a later state | The client and the zone have the ride at two places |
| `broken-send-first` | A module records an intention before it sends it | A restart forgets the intention |
| `broken-second-counts` | Only the first outcome counts | The module acts twice |
| `broken-two-transactions` | A module acts on an outcome and records it in one transaction | A restart acts twice |
| `broken-ack-first` | A module acknowledges an outcome once it is recorded | A restart loses the outcome |
| `broken-wait-forever` | Silence after the deadline counts as expired | The intention stays open for good |
| `broken-no-catch-up` | A module reads what the bus holds before it counts silence | An outcome that was there is ignored |
| `broken-no-margin` | A module waits a while after the zones have stopped | A zone carries out what the module gave up on |
| `broken-no-deadline-check` | A zone carries nothing out once its time is over | The same |
| `broken-drop-others` | A zone keeps an intention for a character that it does not have | The character arrives, and nobody carries it out |
| `broken-read-once` | A new server reads the recent intentions again | Nobody carries it out |
| `broken-no-memory` | The state of the character says how the intention ended | It is carried out twice |
| `broken-left-behind` | What a character was asked goes with it to its next zone | It is carried out twice |
| `broken-expired-at-work` | A zone says that it expired only once the character has stopped, by the clock it started with | The character finishes what the next zone called expired |
| `broken-forget-early` | It says so until the module has stopped waiting | It is carried out twice |
| `broken-forget-at-deadline` | It says so until the deadline has passed on every clock | A zone says that something done has expired |
| `broken-late-expired` | A zone ends nothing once the deadline has passed | The same |
| `broken-publish-first` | A zone saves the character before it publishes the outcome | A crash undoes what the module was told |
| `broken-send-once` | A zone publishes the outcome until the bus has it | The module counts expired for something done |
| `broken-silent-heir` | The next server publishes the outcome that it finds in the character | The same |
| `broken-send-at-once` | A new module without a database sends nothing before it has caught up | It sends a second intention to a character that already has one |
| `broken-forget-own` | It also reads its own intentions again | The same |
| `broken-read-from-now` | It reads as far back as the longest lifetime | The same |
| `broken-drop-early` | It keeps an outcome that comes before its intention | It takes an intention that ended for one that goes on |
| `broken-no-catch-up`, also in `stream-memory` | It reads what the bus holds before it takes silence for an answer | It counts as expired what was done |
| `broken-wait-for-ever` | Silence after the deadline counts as expired | The intention stays open for good |
| `broken-no-note` | A module without a database notes in the stream how bad a case is | A new instance takes it for a lesser one |
| `broken-noted-once` | It notes it again from time to time | The same, later |
| `broken-noted-too-late` | The time between two notes, plus an outage, is less than what a new instance reads again | The same |
| `broken-left-behind` | A ride leaves the world of its zone together with its driver | Two zones have the ride |
| `broken-record-says-driver` | No record says who drives | A new server puts at the wheel a player who is in another zone by now |
| `broken-driver-first` | A zone asks the store for the ride before its driver | A crash between the two loses the ride |
| `broken-ride-alone` | A zone keeps a ride whose driver the store refused | The ride is gone |
| `broken-takes-any-ride` | The store takes a ride only with a higher epoch than the one it has | A repeated message brings the ride back a second time |
| `broken-same-epoch` | A new server gives a ride that it loads a new epoch | A handover from before the crash brings it to another zone too |
| `broken-no-marker` | The store remembers a ride that was taken out of the world | A late handover brings it back |
| `broken-same-ids` | A new server gives its rides new IDs | Two zones have a ride with the same ID |
| `broken-decides-again` | Nothing else is decided between two rides before the answer | One contact pushes a ride twice |
| `broken-old-state` | After the answer, only states of the other ride from then on count | An older state shows a crash that is over, and it counts again |
| `broken-takes-any-push` | A ride ignores a push decided from a state before the last one by the same ride | A repeated push counts twice |
| `broken-forgets-push` | The tick of the last push goes with the ride to its next zone | The next zone takes the same push again |
| `broken-forgets-pending` | So does the push that waits for an answer | The next zone decides the same crash again |
| `broken-send-once` in `crash` | A push is sent again until it is answered | One of the two rides is pushed alone |
| `broken-loaded-takes-old` | A ride that a server loads ignores what was decided before | A push that is repeated counts twice |
| `broken-takes-its-place` | A push that did not see another one adds to it | The second push undoes the first one |
| `broken-one-last` | A ride compares a push with the last one by the same ride | The push of a second ride is ignored, and that ride is pushed twice |
| `broken-no-guess` | A zone goes by where its own pushes left the ride | It decides a crash that is over |
| `broken-others-go-on` | A zone without a guess waits for the next picture | It decides a crash that is over |
| `broken-keeps-guess` | A guess goes when a ride comes that pushed the same one elsewhere | The ride that comes hits it again |
| `broken-until-answer` | A zone keeps a ride that it handed over in the way until a picture shows what became of it | The next ride goes to the place where the first one still is |
| `broken-blind` | Without pictures of the next zone, it goes by the last one | The same |
| `broken-old-picture` | It ignores a picture older than the one it has | The same |
| `broken-too-near` | A new server places no ride just after the cut | A ride that crosses at that moment is at the same place |
| `broken-unheard` | A new server lets no ride cross before the next zone says that it hears it | A ride of the server before it can still arrive, at the same place |
| `broken-take-at-once` | A new server takes no ride before it hears the zone that hands it over | The same, when both servers die |
| `broken-too-early` in `lane-switch` | A zone moves nothing on a half that it got before every zone around has shown that it uses the new map | Two rides are at the same place |
| `broken-without-the-rides` | Nor before it has the rides that were sent there | The same |
| `broken-unseen` | A zone shows a ride that it handed over to everyone, until the next zone shows it | A third zone drives a ride to the place where that one is |
| `broken-out-of-order` | A picture counts only for those who also have the one that made its zone forget a ride | The same |

"Lost" has a precise meaning here. Until something fails, a server always holds the entity. After a failure, the entity always comes back, unless it is a passer-by: a new one takes its place. The model also covers one that comes back from the store, which the code does not do.

The handover design also passes with 3 handovers. That run takes about four minutes, so it is not part of the check: change `MaxHandovers` in `design.cfg` to repeat it.

In `handover/`, what moves is a whole group, seen from outside as one entity. `group/` looks inside. It takes for granted what `handover/` checks: messages are sent again until answered, and a server stops before its zone is given away. It also takes for granted that each member has its record before its group moves.

Two larger runs of `group/` also pass, but they are too slow for the check. They cover everything except "never stuck" and "free to leave":

| Change in `design.cfg` | States | Time |
|---|---|---|
| `MaxFaults = 2` | 5.6 million | 14 min |
| `Entities = {1, 2, 3}`, `Groups = {1, 2, 3, 4}`, `MaxHandovers = 1` | 1.8 million | 6 min |

`broken-leave-half-loaded` never duplicated anyone in the sizes explored. It breaks a stricter promise: the store refuses every write from a former owner.

The handover model takes two things for granted, and the code must provide them:

- The store never forgets a save it accepted. That takes three copies on three machines.
- A zone is given to one new server at a time, and only once the old one has stopped. That takes the assignment key and the lease described in the architecture.

The gateway model takes for granted what `handover/` and `group/` check. The code must also provide two things:

- The store gives each connection a higher number than the one before, and a new server reads the latest one, never an old copy.
- A new server starts at a later tick than the last one of the server it replaces.

After a crash, expired does not always mean that nothing happened. The design accepts it, because an intention names a goal, and carrying it out twice changes nothing. `accepted-expired-but-done` shows the case: like a broken variant, it must fail. With 3 zones, the intention model does not check that an intention always ends.

The gateway model leaves out what a zone does with the last wish of a player who went silent. Two devices are in the `connection` model, up to one change of hands: not two players who keep taking control back.

Until a gateway reads the store, its clock gives the numbers. The `connection` model covers that time. A larger run with two devices on two gateways, where the entity also leaves once, passes too: 20 million states in 15 minutes on two cores. It is not part of the check. Change `MaxLeaves` in `design-two-clients.cfg` to repeat it.

The `ai-save` model stands on the handover model: it takes for granted that one server at a time simulates the character. It adds two limits:

- After a crash, what a character did to another entity can count twice or be lost, because each has its own record. The design accepts it, and `accepted-other-entity` shows it: like a broken variant, it must fail. `accepted-crash` does the same for the hits that a crash takes back.
- When the server that decides a crash between two rides dies, its own ride can lose the push that the other one keeps, or a push that it left on its way can count during the next contact. `accepted-crash` and `accepted-late-push` in `crash` show both. When the server of the other ride dies, that ride can miss a push, and then the two are pushed once more: see `accepted-other-crash`.
- When a server dies within seconds of a new map, two rides of the traffic can be at one place for a while, and nobody gets stuck. `accepted-crash-at-the-switch` in `lane-switch` shows it.
- The universe must keep its side. `resume` repeats nothing that `enter` did, `forget_all` ends what the old tasks were doing, and a record takes the AI, the short memory and the character at the same tick. No zone server exists yet to check it on.

The `hit` model takes for granted that the store says who owns an entity, through its group, and that a zone does not crash during a handover. It also passes with two zones that shoot, 2 moves, and a crash of each server: 5.1 million states in about 1 minute on four cores. Change `MaxMoves` in `design-two-zones.cfg` to repeat it.

All of them take the shared tick counter for granted: it never goes back, even when every server restarts. With several zones, the code takes the clock of the store for it, and a zone server follows that clock: a simulation of two servers checks it in `zone-server/tests/simulation.rs`, not a model. The `gateway` model also takes for granted that a gateway finds the zone of a player. The code sends the input to every zone instead, and only the one that has the player takes it.

The `state-tree` model says that the AI chooses as written here. The `ai-save` model says that a move or a crash changes nothing to those choices: the twin follows the same rules, so it does not check the rules themselves. The `reaction` model says what can interrupt a character, with states side by side. None of them covers several events in one tick, nor a group that takes the first open state. In `state-tree`, a group with nothing left to try after a failure counts as closed, and the end of a state can come back to a state of the sequence, or not, as it likes. Tests cover all of this.

Two larger runs of `ai-save` also pass, and are not part of the check: 2 moves and 2 crashes in about three minutes (11.6 million states), and a change of AI with 4 ticks in 40 seconds. Change the `.cfg` files to repeat them.

A pass covers the design within these sizes. It says nothing about the code: the replay bench does that.

To see a failure step by step, or a chart of the states, use `/pstack:statechart`.

## Code

These tests play the models on the real code:

- `core/tests/ai/choices.rs` plays `state-tree` with the same tree and inputs. It works out what each step must do by itself, and must reach as many situations as the first line of `design.cfg` says. It leaves out the conditions that lead somewhere.
- `core/tests/ai/reaction.rs` plays the stories of `reaction`: a soldier under fire, a citizen who calls the police, a thief who hides, a guard who misses, a beast that cannot reach its prey.
- `core/tests/ai/oracle.rs` holds the rules of the architecture, written a second time, and compares every step with them on 5,000 random trees. States there have several conditions, transitions of every kind and weights, up to 8 levels deep. It does not cover the curves of a score.
- `core/tests/ai/settles.rs` checks that a character settles on 20,000 random trees where no task ends, with conditions on any state.
- `core/tests/ai/progress.rs` checks on random trees that a character goes back to what a new one does once every condition has stopped, and that conditions that hold for ever all have their turn without any endless loop. 6,000 trees each.
- `core/tests/ai/traps.rs` checks the two kinds of trees that are refused at start-up. On 6,000 random trees, none that was accepted forgets the best state of a group inside the state that its condition is on. On 3,000, each one that was refused can really forget the state it names. A larger run of the first one, with 150,000 trees, also passes. In a larger run of the second one, with 60,000 trees, 1 of the 13,415 refused was not seen to forget it in 30,000 draws, so it may be refused for nothing.
- `core/tests/ai/exhaustive.rs` plays `ai-save` in every sequence of 4 ticks, with a save, a move, a crash or nothing before each one. The AI is a flat tree of two states, or a list of tasks.
- `core/tests/ai/random_trees.rs` plays it on 2,000 random trees, with groups, conditions, events, failures and changes of AI. The second version of a tree has one more condition, before the others.
- `core/tests/ai/memory.rs` learns a fixed set of traces in every order.

Shuttle checks the threads of `zone-server/src/crew.rs`: see the skill `shared-threads`. None of the other tools below is set up yet. `/pstack:create-formal-verification-skill` does it when a crate needs one.

| Question | Tool | Command |
|---|---|---|
| Can threads interleave in a bad order? Small, lock-free pieces | [Loom](https://docs.rs/loom) | `RUSTFLAGS="--cfg loom" cargo test --release --lib` |
| The same, for something too large for Loom | [Shuttle](https://docs.rs/shuttle) | `cargo test`, with `shuttle::check_random` in the test |
| Does this function hold for every input? | [Kani](https://model-checking.github.io/kani/) | `cargo kani` |
| Does it hold for any number of zones, with no bound? | [Lean 4](https://lean-lang.org) | Only if a bounded check is not enough |

- Loom and Shuttle only see their own types. Import atomics, locks and threads through one module that switches between them and `std`.
- Loom tries every order, so keep a test to two or three threads. Shuttle picks orders at random: a pass is evidence, not proof.
- Kani does not check threads.
