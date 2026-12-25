----------------------------- MODULE Connection -----------------------------
(* Which connection controls an entity. The snapshot store gives and keeps  *)
(* the number of each connection. ../gateway takes for granted that a later *)
(* connection has a higher number: this model shows how it gets one.        *)
(*                                                                          *)
(* Design: docs/architecture.md, "Gateways". With the first input of a new  *)
(* session, its gateway reads the number of the last connection. Then it    *)
(* writes one more, only if the number has not changed, and only once an    *)
(* input shows that the client was still there after the read. So a session *)
(* that its client has left never takes a number above the next one.        *)
(* A gateway that hears of a higher number than its own tells the client    *)
(* that another connection replaced it. A zone server that loads an entity  *)
(* reads the number in the store.                                           *)
(*                                                                          *)
(* What must hold:                                                          *)
(*  - OnlyForAnother: a client is only put out by another client that       *)
(*    plays, never by a connection of its own.                              *)
(*  - NeverBack: a connection that had the entity never takes it back from  *)
(*    another client, even after a crash.                                   *)
(*  - InControl: a client alone ends up in control.                         *)
(*                                                                          *)
(* The network never drops a message here. It delivers it late, several     *)
(* times, out of order or never, which covers a loss. That includes the     *)
(* packets of a connection that the client has left.                        *)
(*                                                                          *)
(* Connections can share a gateway. It then replaces the earlier one by     *)
(* itself, when the later one first sends input. A gateway also forgets a   *)
(* session that says nothing for a while: the client then says hello again. *)
(*                                                                          *)
(* An entity leaves the zone when its player says nothing for a while. It   *)
(* comes back for an input sent after the player saw it gone. The zone then *)
(* reads the number in the store, as after a crash.                         *)
EXTENDS Naturals, Sequences, FiniteSets

CONSTANTS
    Clients,
    MaxConnections, \* over all clients
    MaxCrashes,
    MaxLeaves,      \* how many times the entity leaves the zone, whether its player is silent or not
    MaxForgotten,   \* how many sessions the gateways forget
    MaxLostAnswers, \* how many times a gateway never hears that the store took its write
    GatewayOf,      \* the gateway of each connection, in the order they open
    MaxTicks,       \* with two clients, how long the run goes on. The zone ticks when its answer changes
    CheckWrite,     \* the store refuses a number if another came since the read
    WaitForClient,  \* the gateway writes once the client has seen a tick from after the read
    NotAhead,       \* the gateway reads once it has heard all that the client has seen
    ReadNumber      \* a zone that loads an entity reads the number in the store

VARIABLES
    \* The clients
    current,        \* the connection of each client, 0 before the first
    shown,          \* the newest tick that each client has seen
    out,            \* clients told that another connection replaced theirs
    \* The gateways
    opened,         \* how many connections there have been
    owner,
    number,         \* 0 until the store has given one
    read,           \* what the gateway read in the store, and the tick it had heard then
    heard,          \* of each gateway, the newest state from the zone: its tick, and the number in control
    plays,          \* connections that the gateway takes input from
    replaced,
    forgotten,
    \* The store
    stored,         \* the number of the last connection
    \* The zone server
    tick,
    load,           \* input from a client that has not seen this tick is refused
    control,        \* the number in control, and whose it is: 0 when it comes from the store
    present,        \* the zone has the entity
    \* The network
    inputs, forwards, states, news,
    writes,         \* to the store
    \* Only for the checks
    asked,          \* connections that a gateway took input from
    lost,           \* those that had the entity when another client took over
    back,           \* one of these has had it again
    crashes, leaves, lostAnswers

clients  == <<current, shown, out>>
gateways == <<opened, owner, number, read, heard, plays, replaced, forgotten>>
zone     == <<tick, load, control, present>>
network  == <<inputs, forwards, states, news, writes>>
checks   == <<asked, lost, back, crashes, leaves, lostAnswers>>
vars     == <<clients, gateways, stored, zone, network, checks>>

Connections == 1..MaxConnections
Open        == 1..opened
NotRead     == [number |-> 0, tick |-> 0, done |-> FALSE]

\* For the configurations
Apart     == <<1, 2, 3>>
Together  == <<1, 1, 1>>
ThereBack == <<1, 2, 1>>

Gateways == {GatewayOf[s] : s \in Connections}
At(s)    == heard[GatewayOf[s]]

Init ==
    /\ current = [c \in Clients |-> 0]
    /\ shown = [c \in Clients |-> 0]
    /\ out = {}
    /\ opened = 0
    /\ owner = [s \in Connections |-> CHOOSE c \in Clients : TRUE]
    /\ number = [s \in Connections |-> 0]
    /\ read = [s \in Connections |-> NotRead]
    /\ heard = [g \in Gateways |-> [tick |-> 0, number |-> 0]]
    /\ plays = {} /\ replaced = {} /\ forgotten = {}
    /\ stored = 0
    /\ tick = 1 /\ load = 1 /\ control = [number |-> 0, of |-> 0] /\ present = FALSE
    /\ inputs = {} /\ forwards = {} /\ states = {[tick |-> 1, number |-> 0]} /\ news = {} /\ writes = {}
    /\ asked = {} /\ lost = {} /\ back = FALSE /\ crashes = 0 /\ leaves = 0 /\ lostAnswers = 0

-----------------------------------------------------------------------------
\* The clients

\* The first connection, another gateway after a silence, or the same one after
\* it forgot the session. The one it leaves may be dead, or alive and still
\* holding packets.
Connect(c) ==
    /\ opened < MaxConnections /\ c \notin out
    /\ opened' = opened + 1
    /\ owner' = [owner EXCEPT ![opened + 1] = c]
    /\ current' = [current EXCEPT ![c] = opened + 1]
    /\ UNCHANGED <<shown, out, number, read, heard, plays, replaced, forgotten, stored, zone, network, checks>>

Send(c) ==
    /\ current[c] # 0 /\ c \notin out
    /\ inputs' = inputs \cup {[from |-> current[c], seen |-> shown[c]]}
    /\ UNCHANGED <<clients, gateways, stored, zone, forwards, states, news, writes, checks>>

\* Through its gateway. To see a tick late is the same as to see it at once, and send nothing for a while.
See(c) ==
    /\ current[c] # 0 /\ At(current[c]).tick > shown[c]
    /\ shown' = [shown EXCEPT ![c] = At(current[c]).tick]
    /\ UNCHANGED <<current, out, gateways, stored, zone, network, checks>>

HearReplaced(c) ==
    /\ c \notin out /\ current[c] \in news
    /\ out' = out \cup {c}
    /\ UNCHANGED <<current, shown, gateways, stored, zone, network, checks>>

-----------------------------------------------------------------------------
\* The gateways

Hear(g, state) ==
    /\ g \in {GatewayOf[s] : s \in Open} /\ state \in states /\ state.tick > heard[g].tick
    /\ heard' = [heard EXCEPT ![g] = state]
    \* The model forgets what no gateway can hear any more.
    /\ states' = {one \in states : \E any \in Gateways : one.tick > heard'[any].tick}
    /\ UNCHANGED <<clients, opened, owner, number, read, plays, replaced, forgotten, stored, zone, inputs, forwards,
                   news, writes, checks>>

\* The other connections on the same gateway that have the entity there.
Rivals(s) == {r \in plays : r # s /\ GatewayOf[r] = GatewayOf[s]}

Take(input) ==
    LET s == input.from
        later == number[s] # 0 /\ At(s).number > number[s]
        loses == \E r \in Rivals(s) : r > s
        \* Those that hear that they are replaced.
        Replace(set) ==
            /\ replaced' = replaced \cup set
            /\ plays' = (plays \cup {s}) \ (replaced \cup set)
            /\ news' = news \cup set
    IN
    /\ input \in inputs /\ s \notin forgotten
    /\ asked' = asked \cup {s}
    /\ IF s \in replaced \/ later \/ loses
       THEN Replace({s}) /\ UNCHANGED <<forwards, writes>>
       ELSE
        /\ Replace(Rivals(s))
        /\ IF number[s] # 0
           THEN /\ forwards' = IF input.seen < load THEN forwards
                                ELSE forwards \cup {[number |-> number[s], from |-> s, seen |-> input.seen]}
                /\ UNCHANGED writes
           ELSE /\ writes' = IF read[s].done /\ (input.seen > read[s].tick \/ ~WaitForClient)
                             THEN writes \cup {[from |-> s, number |-> read[s].number + 1]} ELSE writes
                /\ UNCHANGED forwards
    /\ UNCHANGED <<clients, opened, owner, number, read, heard, forgotten, stored, zone, inputs, states,
                   lost, back, crashes, leaves, lostAnswers>>

Read(s) ==
    /\ s \in plays /\ number[s] = 0 /\ ~read[s].done
    \* The client may come from a gateway that was ahead of this one. Once here, it only sees what this one hears.
    /\ \E input \in inputs : input.from = s /\ (input.seen <= At(s).tick \/ ~NotAhead)
    /\ read' = [read EXCEPT ![s] = [number |-> stored, tick |-> At(s).tick, done |-> TRUE]]
    /\ UNCHANGED <<clients, opened, owner, number, heard, plays, replaced, forgotten, stored, zone, network, checks>>

\* A write can reach the store long after the client has left. If the answer is lost or says no, the gateway reads again.
Store(w) ==
    /\ w \in writes
    /\ writes' = writes \ {w}
    /\ LET takes == w.number = stored + 1 \/ ~CheckWrite IN
        \/ /\ takes
           /\ stored' = w.number
           /\ number' = [number EXCEPT ![w.from] = w.number]
           /\ read' = [read EXCEPT ![w.from] = NotRead]
           /\ UNCHANGED lostAnswers
        \/ /\ ~takes \/ lostAnswers < MaxLostAnswers
           /\ lostAnswers' = IF takes THEN lostAnswers + 1 ELSE lostAnswers
           /\ stored' = IF takes THEN w.number ELSE stored
           /\ read' = [read EXCEPT ![w.from] = NotRead]
           /\ UNCHANGED number
    /\ UNCHANGED <<clients, opened, owner, heard, plays, replaced, forgotten, zone, inputs, forwards, states, news,
                   asked, lost, back, crashes, leaves>>

\* A session that says nothing for a while. Its client may have left, or sleep.
Forget(s) ==
    /\ Cardinality(forgotten) < MaxForgotten
    /\ s \in Open \ forgotten
    /\ s = current[owner[s]] => opened < MaxConnections
    /\ forgotten' = forgotten \cup {s}
    /\ plays' = plays \ {s}
    /\ UNCHANGED <<clients, opened, owner, number, read, heard, replaced, stored, zone, network, checks>>

-----------------------------------------------------------------------------
\* The zone server

FromStore == [number |-> IF ReadNumber THEN stored ELSE 0, of |-> 0]

\* The entity comes in for an input, but the input itself does not count: the ones that follow do.
Enter ==
    /\ ~present /\ \E f \in forwards : f.seen >= load
    /\ present' = TRUE /\ control' = FromStore
    /\ tick' = tick + 1
    /\ states' = states \cup {[tick |-> tick + 1, number |-> control'.number]}
    /\ UNCHANGED <<clients, gateways, stored, load, inputs, forwards, news, writes, checks>>

\* A packet of the connection in control changes nothing that counts here, unless the zone only had its number.
Apply(f) ==
    /\ f \in forwards /\ present /\ f.seen >= load
    /\ f.number > control.number \/ (f.number = control.number /\ control.of = 0)
    /\ control' = [number |-> f.number, of |-> f.from]
    /\ tick' = tick + 1
    /\ states' = states \cup {[tick |-> tick + 1, number |-> f.number]}
    /\ lost' = lost \cup {s \in Open : s \in asked /\ number[s] # 0 /\ number[s] < f.number /\ owner[s] # owner[f.from]}
    /\ back' = (back \/ f.from \in lost)
    /\ UNCHANGED <<clients, gateways, stored, load, present, inputs, forwards, news, writes, asked, crashes, leaves,
                   lostAnswers>>

\* The model forgets the packets that the zone will refuse from now on.
OnlyFrom(newLoad) == forwards' = {f \in forwards : f.seen >= newLoad}

\* A new server starts at a later tick, and loads the entity.
Crash ==
    /\ crashes < MaxCrashes /\ present
    /\ crashes' = crashes + 1
    /\ tick' = tick + 1 /\ load' = tick + 1 /\ control' = FromStore
    /\ states' = states \cup {[tick |-> tick + 1, number |-> control'.number]}
    /\ OnlyFrom(tick + 1)
    /\ UNCHANGED <<clients, gateways, stored, present, inputs, news, writes, asked, lost, back, leaves,
                   lostAnswers>>

Leave ==
    /\ leaves < MaxLeaves /\ present
    /\ leaves' = leaves + 1
    /\ tick' = tick + 1 /\ load' = tick + 1 /\ present' = FALSE /\ control' = [number |-> 0, of |-> 0]
    /\ states' = states \cup {[tick |-> tick + 1, number |-> 0]}
    /\ OnlyFrom(tick + 1)
    /\ UNCHANGED <<clients, gateways, stored, inputs, news, writes, asked, lost, back, crashes, lostAnswers>>

\* Ticks never stop. The model only runs one that changes nothing while a gateway waits for it, to know that its client
\* is still there.
Pass ==
    /\ \E s \in plays : number[s] = 0 /\ read[s].done /\ read[s].tick = tick
    /\ tick' = tick + 1
    /\ states' = states \cup {[tick |-> tick + 1, number |-> control.number]}
    /\ UNCHANGED <<clients, gateways, stored, load, control, present, inputs, forwards, news, writes, checks>>

-----------------------------------------------------------------------------
Next ==
    \/ \E c \in Clients : Connect(c) \/ Send(c) \/ See(c) \/ HearReplaced(c)
    \/ \E g \in Gateways, state \in states : Hear(g, state)
    \/ \E s \in Connections : Forget(s) \/ Read(s)
    \/ \E input \in inputs : Take(input)
    \/ \E w \in writes : Store(w)
    \/ \E f \in forwards : Apply(f)
    \/ Enter \/ Crash \/ Leave \/ Pass

\* Fairness: messages sent all the time get through in the end. The newest one
\* stands for all those that would follow it.
Newest(c) == [from |-> current[c], seen |-> shown[c]]

Spec ==
    /\ Init /\ [][Next]_vars
    /\ WF_vars(Enter)
    /\ WF_vars(Pass)
    /\ \A c \in Clients :
        /\ WF_vars((current[c] = 0 \/ current[c] \in forgotten) /\ Connect(c))
        /\ WF_vars(Send(c))
        /\ WF_vars(HearReplaced(c))
        /\ WF_vars(See(c))
        /\ WF_vars(current[c] # 0 /\ \E state \in states : state.tick = tick /\ Hear(GatewayOf[current[c]], state))
        /\ WF_vars(Take(Newest(c)))
        /\ WF_vars(current[c] # 0 /\ Read(current[c]))
        /\ WF_vars(\E w \in writes : w.from = current[c] /\ Store(w))
        /\ WF_vars(\E f \in forwards : /\ f.from = current[c] /\ f.seen = shown[c] /\ Apply(f))

Bounded == tick <= MaxTicks

-----------------------------------------------------------------------------
OnlyForAnother == \A c \in out : \E s \in asked : owner[s] # c

NeverBack == ~back

InControl == \A c \in Clients : <>[](control.of = current[c] /\ c \notin out)
=============================================================================
