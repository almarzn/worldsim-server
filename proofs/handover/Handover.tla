------------------------------ MODULE Handover ------------------------------
(* One entity moves between zone servers over a network that loses,         *)
(* duplicates and reorders messages. Servers crash or get cut off, and a    *)
(* new one takes over their zone from the snapshot store.                   *)
(*                                                                         *)
(* Design: docs/architecture.md, "Crossing a border" and "When a zone      *)
(* server dies". The switches below are all TRUE in the design. Each       *)
(* broken variant in this folder turns one of them off, to show that the   *)
(* checks can fail.                                                        *)
(*                                                                         *)
(* Taken for granted: the store never forgets a write it has accepted, and *)
(* a zone is given to one new server at a time.                            *)
(*                                                                         *)
(* The entity is a player, or someone tied to a player, when the store has *)
(* a record from the start. It is a passer-by when it has none: it gets    *)
(* one only when it crosses a border, and a crash before that removes it.  *)
(* A player can also start outside: it has never been in the world. Its     *)
(* input reaches every zone while no zone shows its entity, so also while   *)
(* the entity is on its way from one zone to another. One zone lets new     *)
(* players in: the door.                                                    *)
EXTENDS Naturals

CONSTANTS
    Zones,          \* the zones, each run by one server at a time
    MaxHandovers,   \* how many handovers to explore
    MaxFaults,      \* how many crashes, cut-offs and lost replies to explore
    FreezeOnSend,   \* the sender stops simulating when it sends
    CheckEpoch,     \* the receiver ignores a handover the store already knows
    KeepUntilAck,   \* the sender keeps its copy until the acknowledgment
    KeepSending,    \* the sender sends again until the acknowledgment
    SaveFirst,      \* the receiver saves the entity before it simulates it
    CheckSaves,     \* the store refuses a snapshot from a former owner
    NewEpoch,       \* loading an entity from the store gives it a new epoch
    StopWhenCutOff, \* a server cut off from the store stops before its zone is given away
    LoadFromStore,  \* a server loads the entities the store says are its own
    LoadNewer,      \* ... even when it still holds an older, frozen copy
    KeepMarker,     \* a removed entity leaves a marker in the store
    AskToEnter      \* the door lets in only a player that the store does not know

VARIABLES
    server,         \* server[z]: "up", "cut" (off from the network) or "down"
    role,           \* role[z]: "simulates", "frozen" or "none"
    epoch,          \* epoch[z]: the epoch of the copy that zone z holds
    target,         \* target[z]: where a frozen copy is going
    leftover,       \* leftover[z]: a replaced server of zone z still simulates
    store,          \* the latest snapshot: which zone owns the entity, and its epoch (0: no record)
    removed,        \* the universe took the entity out of the world
    player,         \* it is a player: its input can ask for it at any time
    outside,        \* it has not entered the world yet
    net,            \* messages in flight
    handovers, faults

vars == <<server, role, epoch, target, leftover, store, removed, player, outside, net, handovers, faults>>
who  == <<player, outside>>

\* The zone where new players appear.
Door == CHOOSE z \in Zones : TRUE

Epochs    == 0..(1 + MaxHandovers + 2 * MaxFaults)
Handovers == [kind : {"handover"}, from : Zones, to : Zones, epoch : Epochs]
Acks      == [kind : {"ack"}, from : Zones, to : Zones, epoch : Epochs]
Snapshots == [kind : {"snapshot"}, from : Zones, epoch : Epochs]

TypeOK ==
    /\ server \in [Zones -> {"up", "cut", "down"}]
    /\ role \in [Zones -> {"simulates", "frozen", "none"}]
    /\ epoch \in [Zones -> Epochs]
    /\ target \in [Zones -> Zones]
    /\ leftover \in [Zones -> BOOLEAN]
    /\ store \in [owner : Zones, epoch : Epochs]
    /\ removed \in BOOLEAN /\ player \in BOOLEAN /\ outside \in BOOLEAN
    /\ net \subseteq (Handovers \cup Acks \cup Snapshots)
    /\ handovers \in 0..MaxHandovers
    /\ faults \in 0..MaxFaults

Init ==
    \E home \in Zones, record \in {0, 1}, out \in BOOLEAN :
        /\ out => record = 0 /\ home = Door
        /\ player = (out \/ record = 1) /\ outside = out
        /\ server = [z \in Zones |-> "up"]
        /\ role = [z \in Zones |-> IF z = home /\ ~out THEN "simulates" ELSE "none"]
        /\ epoch = [z \in Zones |-> IF z = home /\ ~out THEN 1 ELSE 0]
        /\ target = [z \in Zones |-> z]
        /\ leftover = [z \in Zones |-> FALSE]
        /\ store = [owner |-> home, epoch |-> record]
        /\ removed = FALSE
        /\ net = {}
        /\ handovers = 0
        /\ faults = 0

Handover(a, b, e) == [kind |-> "handover", from |-> a, to |-> b, epoch |-> e]
Ack(b, a, e)      == [kind |-> "ack", from |-> b, to |-> a, epoch |-> e]
Snapshot(z, e)    == [kind |-> "snapshot", from |-> z, epoch |-> e]

-----------------------------------------------------------------------------
\* Crossing a border

CrossBorder(a, b) ==
    /\ a # b
    /\ server[a] = "up" /\ role[a] = "simulates"
    /\ handovers < MaxHandovers
    /\ role' = [role EXCEPT ![a] = IF ~KeepUntilAck THEN "none"
                                   ELSE IF FreezeOnSend THEN "frozen" ELSE "simulates"]
    /\ epoch' = [epoch EXCEPT ![a] = @ + 1]
    /\ target' = [target EXCEPT ![a] = b]
    /\ net' = net \cup {Handover(a, b, epoch[a] + 1)}
    /\ handovers' = handovers + 1
    /\ UNCHANGED <<server, leftover, store, faults, removed, who>>

Resend(a) ==
    /\ KeepSending
    /\ server[a] = "up" /\ role[a] = "frozen"
    /\ net' = net \cup {Handover(a, target[a], epoch[a])}
    /\ UNCHANGED <<server, role, epoch, target, leftover, store, handovers, faults, removed, who>>

IsNew(m) == \/ ~CheckEpoch
            \/ m.epoch > (IF SaveFirst THEN store.epoch ELSE epoch[m.to])

\* The message stays in the network, so it can arrive again later.
ReceiveHandover(m) ==
    /\ m \in net /\ m.kind = "handover"
    /\ server[m.to] = "up"
    /\ net' = net \cup {Ack(m.to, m.from, m.epoch)}
    /\ IF IsNew(m)
       THEN /\ role' = [role EXCEPT ![m.to] = "simulates"]
            /\ epoch' = [epoch EXCEPT ![m.to] = m.epoch]
            /\ store' = IF SaveFirst THEN [owner |-> m.to, epoch |-> m.epoch] ELSE store
       ELSE UNCHANGED <<role, epoch, store>>
    /\ UNCHANGED <<server, target, leftover, handovers, faults, removed, who>>

\* The store accepted the save, but the receiver never hears about it.
LoseSaveReply(m) ==
    /\ faults < MaxFaults /\ SaveFirst
    /\ m \in net /\ m.kind = "handover"
    /\ server[m.to] = "up" /\ IsNew(m)
    /\ store' = [owner |-> m.to, epoch |-> m.epoch]
    /\ faults' = faults + 1
    /\ UNCHANGED <<server, role, epoch, target, leftover, net, handovers, removed, who>>

ReceiveAck(m) ==
    /\ m \in net /\ m.kind = "ack"
    /\ server[m.to] = "up"
    /\ role[m.to] = "frozen" /\ m.epoch = epoch[m.to]
    /\ role' = [role EXCEPT ![m.to] = "none"]
    /\ UNCHANGED <<server, epoch, target, leftover, store, net, handovers, faults, removed, who>>

LoseMessage(m) ==
    /\ m \in net
    /\ net' = net \ {m}
    /\ UNCHANGED <<server, role, epoch, target, leftover, store, handovers, faults, removed, who>>

-----------------------------------------------------------------------------
\* Entering

\* The store writes the record only if it has none.
EnterAt(epochs, roles) ==
    /\ server[Door] = "up" /\ role[Door] = "none" /\ player
    /\ AskToEnter => store.epoch = 0
    /\ store' = IF store.epoch = 0 THEN [owner |-> Door, epoch |-> 1] ELSE store
    /\ role' = roles /\ epoch' = epochs
    /\ outside' = FALSE
    /\ UNCHANGED <<server, target, leftover, net, handovers, removed, player>>

Enter == /\ EnterAt([epoch EXCEPT ![Door] = 1], [role EXCEPT ![Door] = "simulates"])
         /\ UNCHANGED faults

LoseEnterReply == /\ faults < MaxFaults /\ faults' = faults + 1
                  /\ EnterAt(epoch, role)

-----------------------------------------------------------------------------
\* Snapshots

\* In the design a snapshot changes nothing here: the store checks it, and the
\* model does not follow the entity's position or health. So it is only sent in
\* the variants where it can do harm.
SendSnapshot(z) ==
    /\ ~CheckSaves \/ ~SaveFirst
    /\ server[z] = "up" /\ role[z] = "simulates"
    /\ net' = net \cup {Snapshot(z, epoch[z])}
    /\ UNCHANGED <<server, role, epoch, target, leftover, store, handovers, faults, removed, who>>

StoreSnapshot(m) ==
    /\ m \in net /\ m.kind = "snapshot"
    /\ \/ ~CheckSaves
       \/ ~SaveFirst /\ m.epoch > store.epoch
    /\ store' = [owner |-> m.from, epoch |-> m.epoch]
    /\ UNCHANGED <<server, role, epoch, target, leftover, net, handovers, faults, removed, who>>

\* The store gives the entity to this zone, with a newer epoch than the copy
\* the server holds, if it holds one: the server loads it.
Load(z) ==
    /\ LoadFromStore
    /\ server[z] = "up" /\ store.owner = z /\ store.epoch > epoch[z]
    /\ role[z] = "none" \/ LoadNewer
    /\ ~(removed /\ KeepMarker)
    /\ LET e == IF NewEpoch THEN store.epoch + 1 ELSE store.epoch IN
        /\ e \in Epochs
        /\ store' = [store EXCEPT !.epoch = e]
        /\ epoch' = [epoch EXCEPT ![z] = e]
    /\ role' = [role EXCEPT ![z] = "simulates"]
    /\ UNCHANGED <<server, target, leftover, net, handovers, faults, removed, who>>

\* The universe removes an entity, such as a passer-by nobody looks at. The
\* record stays for a while, marked as removed, with its epoch.
Remove(z) ==
    /\ server[z] = "up" /\ role[z] = "simulates"
    /\ removed' = TRUE
    /\ role' = [role EXCEPT ![z] = "none"]
    /\ store' = [owner |-> z, epoch |-> IF KeepMarker THEN epoch[z] ELSE 0]
    /\ UNCHANGED <<server, epoch, target, leftover, net, handovers, faults, who>>

-----------------------------------------------------------------------------
\* Failures

Crash(z) ==
    /\ faults < MaxFaults /\ server[z] = "up"
    /\ server' = [server EXCEPT ![z] = "down"]
    /\ role' = [role EXCEPT ![z] = "none"]
    /\ epoch' = [epoch EXCEPT ![z] = 0]
    /\ faults' = faults + 1
    /\ UNCHANGED <<target, leftover, store, net, handovers, removed, who>>

\* The server runs, but reaches nobody. It cannot tell this from a dead store.
CutOff(z) ==
    /\ faults < MaxFaults /\ server[z] = "up"
    /\ server' = [server EXCEPT ![z] = "cut"]
    /\ faults' = faults + 1
    /\ UNCHANGED <<role, epoch, target, leftover, store, net, handovers, removed, who>>

Reconnect(z) ==
    /\ server[z] = "cut"
    /\ server' = [server EXCEPT ![z] = "up"]
    /\ UNCHANGED <<role, epoch, target, leftover, store, net, handovers, faults, removed, who>>

Stop(z) ==
    /\ StopWhenCutOff /\ server[z] = "cut"
    /\ server' = [server EXCEPT ![z] = "down"]
    /\ role' = [role EXCEPT ![z] = "none"]
    /\ epoch' = [epoch EXCEPT ![z] = 0]
    /\ UNCHANGED <<target, leftover, store, net, handovers, faults, removed, who>>

\* A new, empty server takes over the zone.
Replace(z) ==
    /\ \/ server[z] = "down"
       \/ server[z] = "cut" /\ ~StopWhenCutOff
    /\ leftover' = [leftover EXCEPT ![z] = @ \/ role[z] = "simulates"]
    /\ server' = [server EXCEPT ![z] = "up"]
    /\ role' = [role EXCEPT ![z] = "none"]
    /\ epoch' = [epoch EXCEPT ![z] = 0]
    /\ UNCHANGED <<target, store, net, handovers, faults, removed, who>>

-----------------------------------------------------------------------------
Next ==
    \/ Enter \/ LoseEnterReply
    \/ \E a, b \in Zones : CrossBorder(a, b)
    \/ \E m \in net : \/ ReceiveHandover(m) \/ LoseSaveReply(m) \/ ReceiveAck(m)
                      \/ LoseMessage(m) \/ StoreSnapshot(m)
    \/ \E z \in Zones : \/ Resend(z) \/ SendSnapshot(z) \/ Load(z) \/ Remove(z)
                        \/ Crash(z) \/ CutOff(z) \/ Reconnect(z) \/ Stop(z) \/ Replace(z)

\* The handover that frozen zone a is waiting on gets through.
GetsThrough(a) ==
    /\ role[a] = "frozen"
    /\ ReceiveHandover(Handover(a, target[a], epoch[a]))

\* Fairness: a sender keeps resending, a message sent again and again arrives
\* in the end, and a zone without a server gets a new one.
Spec ==
    /\ Init /\ [][Next]_vars
    /\ \A z \in Zones : /\ WF_vars(Resend(z)) /\ SF_vars(GetsThrough(z))
                        /\ WF_vars(Load(z)) /\ WF_vars(Stop(z)) /\ WF_vars(Replace(z))

-----------------------------------------------------------------------------
\* Never duplicated: at most one server simulates the entity.
NeverDuplicated ==
    /\ \A a, b \in Zones : role[a] = "simulates" /\ role[b] = "simulates" => a = b
    /\ \A a, b \in Zones : ~(leftover[a] /\ role[b] = "simulates")

\* Never lost: until something fails, a server always holds the entity,
\* simulated or frozen. After a failure, NeverStuck says that it comes back.
NeverLost == faults = 0 /\ ~removed /\ ~outside => \E z \in Zones : role[z] # "none"

\* Gone for good: nothing brings a removed entity back.
GoneForGood == removed => \A z \in Zones : role[z] # "simulates"

\* Never stuck: the entity is always simulated again in the end. The one
\* exception is a passer-by without a record, which a crash may remove.
NeverStuck ==
    []<>(\/ \E z \in Zones : role[z] = "simulates"
         \/ removed \/ outside
         \/ store.epoch = 0 /\ faults > 0)
=============================================================================
