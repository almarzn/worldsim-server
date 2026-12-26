----------------------------- MODULE Connection -----------------------------
(* Which connection controls an entity, while each gateway numbers its own  *)
(* connections from its own clock. ../gateway takes for granted that a      *)
(* later connection has a higher number. Here a clock can be wrong by any   *)
(* amount, so a later connection can start with a lower one.                *)
(*                                                                          *)
(* Design: when a gateway hears from the zone that a higher number has the  *)
(* entity, it asks whether the zone ever had this connection.               *)
(*  - Yes: a later connection took over. The player is told so.             *)
(*  - No: the other one was there first. This one takes a higher number,    *)
(*    once an input shows that the player has seen the other in control.    *)
(*                                                                          *)
(* What must hold:                                                          *)
(*  - OnlyForAnother: a client is only put out by another client that      *)
(*    plays, never by a connection of its own.                              *)
(*  - NeverBack: a connection that its gateway heard to have the entity     *)
(*    never takes it back from another client.                              *)
(*  - InControl: a client alone ends up in control.                         *)
(*                                                                          *)
(* The network never drops a message here. It delivers it late, several     *)
(* times, out of order or never, which covers a loss.                       *)
(*                                                                          *)
(* A client leaves a gateway after a second of silence. With LatePackets,   *)
(* what it had sent there can still arrive after that. The design holds for *)
(* that with right clocks. With wrong ones it is a known gap: the zone      *)
(* never had the first connection, the client is in control through the     *)
(* second, and then a packet of the first arrives with its higher number.   *)
(* It closes when the snapshot store gives the numbers.                     *)
(*                                                                          *)
(* Connections can share a gateway. It then replaces the earlier one by     *)
(* itself, when the later one first sends input. A gateway also forgets a   *)
(* session that says nothing for a while: the client then says hello again. *)
(*                                                                          *)
(* An entity leaves the zone when its player says nothing for a while.      *)
(* Nobody has it any more. It comes back for an input sent after the player *)
(* saw it gone, whatever the number, as after a crash.                      *)
(*                                                                          *)
(* Taken for granted: two gateways never give the same number. The code     *)
(* adds a random part to a raised one, which makes that unlikely.           *)
EXTENDS Naturals, Sequences, FiniteSets

CONSTANTS
    Clients,
    MaxConnections, \* over all clients
    MaxClock,       \* a clock gives any number up to this
    MaxCrashes,
    MaxLeaves,      \* how many times the entity leaves the zone, whether its player is silent or not
    MaxForgotten,   \* how many sessions the gateways forget
    GatewayOf,      \* the gateway of each connection, in the order they open
    MaxTicks,       \* with two clients, how long the run goes on. The zone ticks when its answer changes
    RightClocks,    \* a later connection starts with a higher number
    LatePackets,    \* packets of a connection that the client has left can still arrive
    Raise,          \* a connection that the zone never had takes a higher number than the one it hears of
    CheckHad,       \* a connection that the zone had does not
    HearAtOnce,     \* a gateway notes who has the entity when the state comes, not at the next input
    LeaveNumber,    \* the zone forgets the number of an entity that left, and asks for an input sent after that
    CheckSeen       \* it only does so for an input sent after the player saw the other in control

VARIABLES
    \* The clients
    current,        \* the connection of each client, 0 before the first
    shown,          \* the newest tick that each client has seen
    out,            \* clients told that another connection replaced theirs
    \* The gateways
    opened,         \* how many connections there have been
    owner, number,
    had,            \* the zone has said that this connection has the entity
    heard,          \* of each gateway, the newest state from the zone: its tick, the number in control, the first tick
                    \* with that number
    last,           \* the highest number that each gateway gave
    plays,          \* connections that the gateway takes input from
    replaced,
    forgotten,
    \* The zone server
    tick,
    load,           \* input from a client that has not seen this tick is refused
    control,        \* the number in control, and whose it is
    floor,          \* without LeaveNumber, the number of the entity that left
    \* The network
    inputs, forwards, states, news,
    \* Only for the checks
    used,           \* every number given so far
    asked,          \* connections that a gateway took input from
    told,           \* those that their gateway heard to have the entity
    held,           \* connections that had the entity
    lost,           \* those of `told` that had it when another client took over
    back,           \* one of these has had it again
    crashes, leaves

clients  == <<current, shown, out>>
gateways == <<opened, owner, number, had, heard, last, plays, replaced, forgotten>>
zone     == <<tick, load, control, floor>>
network  == <<inputs, forwards, states, news>>
checks   == <<used, asked, told, held, lost, back, crashes, leaves>>
vars     == <<clients, gateways, zone, network, checks>>

Connections == 1..MaxConnections
Open        == 1..opened
Nobody      == [number |-> 0, of |-> 0]

\* For the configurations
Apart     == <<1, 2, 3>>
Together  == <<1, 1, 1>>
ThereBack == <<1, 2, 1>>

Gateways   == {GatewayOf[s] : s \in Connections}
At(s)      == heard[GatewayOf[s]]
Least(set) == CHOOSE n \in set : \A m \in set : n <= m
\* The first number from n on that nobody has.
FreeFrom(n) == Least({m \in n .. n + 2 * MaxConnections : m \notin used})

Init ==
    /\ current = [c \in Clients |-> 0]
    /\ shown = [c \in Clients |-> 0]
    /\ out = {}
    /\ opened = 0
    /\ owner = [s \in Connections |-> CHOOSE c \in Clients : TRUE]
    /\ number = [s \in Connections |-> 0]
    /\ had = {}
    /\ heard = [g \in Gateways |-> [tick |-> 0, number |-> 0, since |-> 0]]
    /\ last = [g \in Gateways |-> 0]
    /\ plays = {} /\ replaced = {} /\ forgotten = {}
    /\ tick = 1 /\ load = 1 /\ control = Nobody /\ floor = 0
    /\ inputs = {} /\ forwards = {} /\ states = {[tick |-> 1, number |-> 0]} /\ news = {}
    /\ used = {} /\ asked = {} /\ told = {} /\ held = {} /\ lost = {} /\ back = FALSE /\ crashes = 0 /\ leaves = 0

-----------------------------------------------------------------------------
\* The clients

\* The first connection, another gateway after a silence, or the same one after
\* it forgot the session. The one it leaves may be dead, or alive and still
\* holding packets.
Connect(c) ==
    /\ opened < MaxConnections /\ c \notin out
    /\ \E clock \in 1..MaxClock :
       LET g == GatewayOf[opened + 1]
           n == FreeFrom(IF clock > last[g] THEN clock ELSE last[g] + 1)
       IN
        /\ clock \notin used \/ clock <= last[g]
        /\ RightClocks => \A m \in used : n > m
        /\ last' = [last EXCEPT ![g] = n]
        /\ opened' = opened + 1
        /\ owner' = [owner EXCEPT ![opened + 1] = c]
        /\ number' = [number EXCEPT ![opened + 1] = n]
        /\ current' = [current EXCEPT ![c] = opened + 1]
        /\ used' = used \cup {n}
    /\ LET kept(packets) == {p \in packets : LatePackets \/ p.from # current[c]} IN
        /\ inputs' = kept(inputs)
        /\ forwards' = kept(forwards)
    /\ UNCHANGED <<shown, out, had, heard, plays, replaced, forgotten, zone, states, news, asked, told, held, lost, back, crashes, leaves>>

Send(c) ==
    /\ current[c] # 0 /\ c \notin out
    /\ inputs' = inputs \cup {[from |-> current[c], seen |-> shown[c]]}
    /\ UNCHANGED <<clients, gateways, zone, forwards, states, news, checks>>

\* Through its gateway, so never later than what the gateway has heard.
See(c, t) ==
    /\ current[c] # 0 /\ t \in shown[c] + 1 .. At(current[c]).tick
    /\ shown' = [shown EXCEPT ![c] = t]
    /\ UNCHANGED <<current, out, gateways, zone, network, checks>>

HearReplaced(c) ==
    /\ c \notin out /\ current[c] \in news
    /\ out' = out \cup {c}
    /\ UNCHANGED <<current, shown, gateways, zone, network, checks>>

-----------------------------------------------------------------------------
\* The gateways

Hear(g, state) ==
    /\ g \in {GatewayOf[s] : s \in Open} /\ state \in states /\ state.tick > heard[g].tick
    /\ heard' = [heard EXCEPT ![g] =
            [tick |-> state.tick, number |-> state.number,
             since |-> IF state.number = @.number THEN @.since ELSE state.tick]]
    /\ told' = told \cup {s \in Open : GatewayOf[s] = g /\ number[s] = state.number}
    /\ had' = IF HearAtOnce THEN had \cup told' ELSE had
    /\ UNCHANGED <<clients, opened, owner, number, last, plays, replaced, forgotten, zone, network,
                   used, asked, held, lost, back, crashes, leaves>>

\* Whether another connection on the same gateway has the entity there.
Rivals(s) == {r \in plays : r # s /\ GatewayOf[r] = GatewayOf[s]}

Take(input) ==
    LET s == input.from
        g == GatewayOf[s]
        has == s \in had \/ At(s).number = number[s]
        later == At(s).number > number[s]
        first == Raise /\ (~has \/ ~CheckHad)
        loses == \E r \in Rivals(s) : number[r] > number[s]
        \* Those that hear that they are replaced.
        Replace(set) ==
            /\ replaced' = replaced \cup set
            /\ plays' = (plays \cup {s}) \ (replaced \cup set)
            /\ news' = news \cup set
        Forward(n) == forwards' = forwards \cup {[number |-> n, from |-> s, seen |-> input.seen]}
        Nothing == UNCHANGED <<number, last, forwards, used>>
    IN
    /\ input \in inputs /\ s \notin forgotten
    /\ had' = IF has THEN had \cup {s} ELSE had
    /\ asked' = asked \cup {s}
    /\ IF s \in replaced \/ (later /\ ~first) \/ loses
       THEN Replace({s}) /\ Nothing
       ELSE
        /\ Replace(Rivals(s))
        /\ IF ~later
           THEN Forward(number[s]) /\ UNCHANGED <<number, last, used>>
           ELSE IF input.seen < At(s).since /\ CheckSeen
           THEN Nothing
           ELSE LET n == FreeFrom(1 + IF last[g] > At(s).number THEN last[g] ELSE At(s).number) IN
                /\ number' = [number EXCEPT ![s] = n]
                /\ last' = [last EXCEPT ![g] = n]
                /\ used' = used \cup {n}
                /\ Forward(n)
    /\ UNCHANGED <<clients, opened, owner, heard, forgotten, zone, inputs, states, told, held, lost, back, crashes, leaves>>

\* A session that says nothing for a while. Its client may have left, or sleep.
Forget(s) ==
    /\ Cardinality(forgotten) < MaxForgotten
    /\ s \in Open \ forgotten
    /\ s = current[owner[s]] => opened < MaxConnections
    /\ forgotten' = forgotten \cup {s}
    /\ plays' = plays \ {s}
    /\ UNCHANGED <<clients, opened, owner, number, had, heard, last, replaced, zone, network, checks>>

-----------------------------------------------------------------------------
\* The zone server

\* A packet of the connection in control changes nothing that counts here. The
\* model forgets those that no server will ever take: after a crash, the zone
\* refuses them for what the player had seen.
Apply(f) ==
    /\ f \in forwards /\ f.number > control.number /\ f.number > floor /\ f.seen >= load
    /\ control' = [number |-> f.number, of |-> f.from]
    /\ tick' = tick + 1
    /\ states' = states \cup {[tick |-> tick + 1, number |-> f.number]}
    /\ held' = held \cup {f.from}
    /\ lost' = IF control.of \in told /\ owner[control.of] # owner[f.from]
               THEN lost \cup {control.of} ELSE lost
    /\ back' = (back \/ f.from \in lost)
    /\ forwards' = {g \in forwards : g.number > f.number}
    /\ floor' = 0
    /\ UNCHANGED <<clients, gateways, load, inputs, news, used, asked, told, crashes, leaves>>

\* A new server starts at a later tick and knows no connection.
Crash ==
    /\ crashes < MaxCrashes
    /\ crashes' = crashes + 1
    /\ tick' = tick + 1 /\ load' = tick + 1 /\ control' = Nobody
    /\ states' = states \cup {[tick |-> tick + 1, number |-> 0]}
    /\ floor' = 0
    /\ UNCHANGED <<clients, gateways, inputs, forwards, news, used, asked, told, held, lost, back, leaves>>

\* The entity leaves. Whoever had it has lost nothing to anyone.
Leave ==
    /\ leaves < MaxLeaves /\ control # Nobody
    /\ leaves' = leaves + 1
    /\ tick' = tick + 1 /\ control' = Nobody
    /\ load' = IF LeaveNumber THEN tick + 1 ELSE load
    /\ floor' = IF LeaveNumber THEN 0 ELSE control.number
    /\ states' = states \cup {[tick |-> tick + 1, number |-> 0]}
    /\ lost' = {}
    /\ UNCHANGED <<clients, gateways, inputs, forwards, news, used, asked, told, held, back, crashes>>

-----------------------------------------------------------------------------
Next ==
    \/ \E c \in Clients : Connect(c) \/ Send(c) \/ HearReplaced(c)
    \/ \E c \in Clients, t \in 1..tick : See(c, t)
    \/ \E g \in Gateways, state \in states : Hear(g, state)
    \/ \E s \in Connections : Forget(s)
    \/ \E input \in inputs : Take(input)
    \/ \E f \in forwards : Apply(f)
    \/ Crash
    \/ Leave

\* Fairness: messages sent all the time get through in the end. The newest one
\* stands for all those that would follow it.
Newest(c) == [from |-> current[c], seen |-> shown[c]]

Spec ==
    /\ Init /\ [][Next]_vars
    /\ \A c \in Clients :
        /\ WF_vars((current[c] = 0 \/ current[c] \in forgotten) /\ Connect(c))
        /\ WF_vars(Send(c))
        /\ WF_vars(HearReplaced(c))
        /\ WF_vars(See(c, tick))
        /\ WF_vars(current[c] # 0 /\ \E state \in states : state.tick = tick /\ Hear(GatewayOf[current[c]], state))
        /\ WF_vars(Take(Newest(c)))
        /\ WF_vars(\E f \in forwards : /\ f.from = current[c] /\ f.seen = shown[c]
                                       /\ f.number = number[current[c]] /\ Apply(f))

Bounded == tick <= MaxTicks

-----------------------------------------------------------------------------
OnlyForAnother == \A c \in out : \E s \in asked : owner[s] # c

NeverBack == ~back

InControl == \A c \in Clients : <>[](control.of = current[c] /\ c \notin out)
=============================================================================
