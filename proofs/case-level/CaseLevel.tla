----------------------------- MODULE CaseLevel -----------------------------
(***************************************************************************)
(* How bad a case is must outlive the module that decided it. The module   *)
(* has no database, and a new instance only reads the recent part of the   *)
(* stream. What made the case bad can be older than that.                  *)
(*                                                                         *)
(* So the module notes the level in the stream when it goes up, and again  *)
(* from time to time for as long as the case is open.                      *)
(*                                                                         *)
(* Design: docs/architecture.md, "Police". The case stays open all along:  *)
(* people go on reporting the suspect, without saying why it is hunted.    *)
(***************************************************************************)
EXTENDS Integers

CONSTANTS
    Window,         \* How far back a new instance reads.
    Every,          \* Time from one note to the next.
    LongestOutage,  \* How long the police can go without doing its work, at most. An instance that dies before it
                    \* has caught up and noted what is due does not end the outage.
    LastTime,
    MaxRestarts,
    Notes,          \* The module notes the level.
    NotesAgain      \* It does so again from time to time.

VARIABLES
    now,
    stream,     \* What the bus keeps.
    flight,     \* Published, and not stored yet.
    bad,        \* The case really is bad.
    up,
    caughtUp,   \* The running instance has read all that it can.
    knows,      \* It knows that the case is bad.
    noted,      \* The time of the newest note that it knows, or -1.
    worked,     \* The last time that the police had nothing left to do.
    restarts

vars == <<now, stream, flight, bad, up, caughtUp, knows, noted, worked, restarts>>

Times == 0..LastTime
Messages == [kind : {"cause", "note"}, at : Times]

TypeOK ==
    /\ now \in Times /\ stream \subseteq Messages /\ flight \subseteq Messages
    /\ bad \in BOOLEAN /\ up \in BOOLEAN /\ caughtUp \in BOOLEAN /\ knows \in BOOLEAN
    /\ noted \in Times \cup {-1} /\ worked \in Times /\ restarts \in 0..MaxRestarts

Init ==
    /\ now = 0 /\ stream = {} /\ flight = {} /\ bad = FALSE
    /\ up = TRUE /\ caughtUp = FALSE /\ knows = FALSE /\ noted = -1
    /\ worked = 0 /\ restarts = 0

\* Something happens that makes the case bad. The bus has it.
GetsBad ==
    /\ ~bad
    /\ bad' = TRUE
    /\ stream' = stream \cup {[kind |-> "cause", at |-> now]}
    /\ caughtUp' = FALSE
    /\ UNCHANGED <<now, flight, up, knows, noted, worked, restarts>>

InReach == {m \in stream : now - m.at <= Window}
NewestNote == {m.at : m \in {n \in InReach : n.kind = "note"}} \cup {noted}

Read ==
    /\ up /\ ~caughtUp
    /\ caughtUp' = TRUE
    /\ knows' = (knows \/ InReach # {})
    /\ noted' = CHOOSE t \in NewestNote : \A other \in NewestNote : other <= t
    /\ UNCHANGED <<now, stream, flight, bad, up, worked, restarts>>

Due == Notes /\ knows /\ (noted = -1 \/ (NotesAgain /\ now - noted >= Every))

Note ==
    /\ up /\ caughtUp /\ Due
    /\ flight' = flight \cup {[kind |-> "note", at |-> now]}
    /\ noted' = now
    /\ UNCHANGED <<now, stream, bad, up, caughtUp, knows, worked, restarts>>

Store(m) ==
    /\ m \in flight
    /\ flight' = flight \ {m}
    /\ stream' = stream \cup {m}
    /\ UNCHANGED <<now, bad, up, caughtUp, knows, noted, worked, restarts>>

\* What it had published and the bus had not stored is lost, or not.
Die ==
    /\ up /\ restarts < MaxRestarts
    /\ up' = FALSE /\ caughtUp' = FALSE /\ knows' = FALSE /\ noted' = -1
    /\ flight' \in {flight, {}}
    /\ restarts' = restarts + 1
    /\ UNCHANGED <<now, stream, bad, worked>>

Start ==
    /\ ~up
    /\ up' = TRUE
    /\ UNCHANGED <<now, stream, flight, bad, caughtUp, knows, noted, worked, restarts>>

\* A running module works many times faster than the time between two notes.
Tick ==
    /\ now < LastTime
    /\ up => caughtUp /\ ~Due /\ flight = {}
    /\ ~up => now - worked < LongestOutage
    /\ now' = now + 1
    /\ worked' = IF up THEN now ELSE worked
    /\ UNCHANGED <<stream, flight, bad, up, caughtUp, knows, noted, restarts>>

Next == GetsBad \/ Read \/ Note \/ Die \/ Start \/ Tick \/ \E m \in flight : Store(m)

Spec == Init /\ [][Next]_vars

\* An instance that has caught up knows how bad the case is.
NeverForgotten == (up /\ caughtUp /\ bad) => knows
=============================================================================
