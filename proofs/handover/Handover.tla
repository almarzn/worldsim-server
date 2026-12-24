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
    LoadNewer       \* ... even when it still holds an older, frozen copy

VARIABLES
    server,         \* server[z]: "up", "cut" (off from the network) or "down"
    role,           \* role[z]: "simulates", "frozen" or "none"
    epoch,          \* epoch[z]: the epoch of the copy that zone z holds
    target,         \* target[z]: where a frozen copy is going
    leftover,       \* leftover[z]: a replaced server of zone z still simulates
    store,          \* the latest snapshot: which zone owns the entity, and its epoch
    net,            \* messages in flight
    handovers, faults

vars == <<server, role, epoch, target, leftover, store, net, handovers, faults>>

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
    /\ net \subseteq (Handovers \cup Acks \cup Snapshots)
    /\ handovers \in 0..MaxHandovers
    /\ faults \in 0..MaxFaults

Init ==
    \E home \in Zones :
        /\ server = [z \in Zones |-> "up"]
        /\ role = [z \in Zones |-> IF z = home THEN "simulates" ELSE "none"]
        /\ epoch = [z \in Zones |-> IF z = home THEN 1 ELSE 0]
        /\ target = [z \in Zones |-> z]
        /\ leftover = [z \in Zones |-> FALSE]
        /\ store = [owner |-> home, epoch |-> 1]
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
    /\ UNCHANGED <<server, leftover, store, faults>>

Resend(a) ==
    /\ KeepSending
    /\ server[a] = "up" /\ role[a] = "frozen"
    /\ net' = net \cup {Handover(a, target[a], epoch[a])}
    /\ UNCHANGED <<server, role, epoch, target, leftover, store, handovers, faults>>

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
    /\ UNCHANGED <<server, target, leftover, handovers, faults>>

\* The store accepted the save, but the receiver never hears about it.
LoseSaveReply(m) ==
    /\ faults < MaxFaults /\ SaveFirst
    /\ m \in net /\ m.kind = "handover"
    /\ server[m.to] = "up" /\ IsNew(m)
    /\ store' = [owner |-> m.to, epoch |-> m.epoch]
    /\ faults' = faults + 1
    /\ UNCHANGED <<server, role, epoch, target, leftover, net, handovers>>

ReceiveAck(m) ==
    /\ m \in net /\ m.kind = "ack"
    /\ server[m.to] = "up"
    /\ role[m.to] = "frozen" /\ m.epoch = epoch[m.to]
    /\ role' = [role EXCEPT ![m.to] = "none"]
    /\ UNCHANGED <<server, epoch, target, leftover, store, net, handovers, faults>>

LoseMessage(m) ==
    /\ m \in net
    /\ net' = net \ {m}
    /\ UNCHANGED <<server, role, epoch, target, leftover, store, handovers, faults>>

-----------------------------------------------------------------------------
\* Snapshots

SendSnapshot(z) ==
    /\ server[z] = "up" /\ role[z] = "simulates"
    /\ net' = net \cup {Snapshot(z, epoch[z])}
    /\ UNCHANGED <<server, role, epoch, target, leftover, store, handovers, faults>>

\* A snapshot from the current owner changes nothing here: the model does not
\* follow the entity's position or health.
StoreSnapshot(m) ==
    /\ m \in net /\ m.kind = "snapshot"
    /\ \/ ~CheckSaves
       \/ ~SaveFirst /\ m.epoch > store.epoch
    /\ store' = [owner |-> m.from, epoch |-> m.epoch]
    /\ UNCHANGED <<server, role, epoch, target, leftover, net, handovers, faults>>

\* The store gives the entity to this zone, with a newer epoch than the copy
\* the server holds, if it holds one: the server loads it.
Load(z) ==
    /\ LoadFromStore
    /\ server[z] = "up" /\ store.owner = z /\ store.epoch > epoch[z]
    /\ role[z] = "none" \/ LoadNewer
    /\ LET e == IF NewEpoch THEN store.epoch + 1 ELSE store.epoch IN
        /\ e \in Epochs
        /\ store' = [store EXCEPT !.epoch = e]
        /\ epoch' = [epoch EXCEPT ![z] = e]
    /\ role' = [role EXCEPT ![z] = "simulates"]
    /\ UNCHANGED <<server, target, leftover, net, handovers, faults>>

-----------------------------------------------------------------------------
\* Failures

Crash(z) ==
    /\ faults < MaxFaults /\ server[z] = "up"
    /\ server' = [server EXCEPT ![z] = "down"]
    /\ role' = [role EXCEPT ![z] = "none"]
    /\ epoch' = [epoch EXCEPT ![z] = 0]
    /\ faults' = faults + 1
    /\ UNCHANGED <<target, leftover, store, net, handovers>>

\* The server runs, but reaches nobody. It cannot tell this from a dead store.
CutOff(z) ==
    /\ faults < MaxFaults /\ server[z] = "up"
    /\ server' = [server EXCEPT ![z] = "cut"]
    /\ faults' = faults + 1
    /\ UNCHANGED <<role, epoch, target, leftover, store, net, handovers>>

Reconnect(z) ==
    /\ server[z] = "cut"
    /\ server' = [server EXCEPT ![z] = "up"]
    /\ UNCHANGED <<role, epoch, target, leftover, store, net, handovers, faults>>

Stop(z) ==
    /\ StopWhenCutOff /\ server[z] = "cut"
    /\ server' = [server EXCEPT ![z] = "down"]
    /\ role' = [role EXCEPT ![z] = "none"]
    /\ epoch' = [epoch EXCEPT ![z] = 0]
    /\ UNCHANGED <<target, leftover, store, net, handovers, faults>>

\* A new, empty server takes over the zone.
Replace(z) ==
    /\ \/ server[z] = "down"
       \/ server[z] = "cut" /\ ~StopWhenCutOff
    /\ leftover' = [leftover EXCEPT ![z] = @ \/ role[z] = "simulates"]
    /\ server' = [server EXCEPT ![z] = "up"]
    /\ role' = [role EXCEPT ![z] = "none"]
    /\ epoch' = [epoch EXCEPT ![z] = 0]
    /\ UNCHANGED <<target, store, net, handovers, faults>>

-----------------------------------------------------------------------------
Next ==
    \/ \E a, b \in Zones : CrossBorder(a, b)
    \/ \E m \in net : \/ ReceiveHandover(m) \/ LoseSaveReply(m) \/ ReceiveAck(m)
                      \/ LoseMessage(m) \/ StoreSnapshot(m)
    \/ \E z \in Zones : \/ Resend(z) \/ SendSnapshot(z) \/ Load(z)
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
NeverLost == faults = 0 => \E z \in Zones : role[z] # "none"

\* Never stuck: the entity is always simulated again in the end.
NeverStuck == []<>(\E z \in Zones : role[z] = "simulates")
=============================================================================
