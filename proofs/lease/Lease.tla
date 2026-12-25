-------------------------------- MODULE Lease ---------------------------------
(* One zone, one server at a time. The server that runs the zone holds a    *)
(* lease: a key in the store, that it writes again and again.               *)
(*                                                                          *)
(* Design: docs/architecture.md, "When a zone server dies". Nothing in the  *)
(* store knows the time. A server that waits for the zone looks at the key, *)
(* and takes it once it has not changed for TakeAfter. The one that holds   *)
(* it stops StopAfter after it sent the last write that was accepted. It    *)
(* can take the zone again without a wait if its name is still in the key.  *)
(*                                                                          *)
(* What must hold: OneServer, two servers never run the zone together.      *)
(*                                                                          *)
(* Taken for granted: clocks run at the same speed. They need not show the  *)
(* same time: a server only measures how long ago it saw or did something.  *)
(* Time goes on whatever the servers do, so a server can be slow for as     *)
(* long as it likes. It looks at its clock before it runs a tick.           *)
(*                                                                          *)
(* Writes and answers take any time, or never arrive. A server that dies    *)
(* comes back as another one: its name in the key is new.                   *)
EXTENDS Naturals, FiniteSets

CONSTANTS
    Servers,
    MaxTime,
    MaxWrites,      \* that the store accepts
    StopAfter, TakeAfter,
    CheckChange,    \* the store refuses a write if the key changed since the server read it
    CountFromSend   \* the time to stop counts from when the write left, not from its answer

VARIABLES
    now,
    key,            \* the store: how many times it was written, and by whom last
    state,          \* "waits", "holds" or "dead"
    known,          \* the last change that each server knows of
    since,          \* one that waits: when it first saw that change. One that holds: when its lease counts from
    writes, answers

vars == <<now, key, state, known, since, writes, answers>>

Init ==
    /\ now = 0
    /\ key = [change |-> 0, by |-> 0]
    /\ state = [s \in Servers |-> "waits"]
    /\ known = [s \in Servers |-> 0]
    /\ since = [s \in Servers |-> 0]
    /\ writes = {} /\ answers = {}

Runs(s) == state[s] = "holds" /\ now - since[s] < StopAfter

Pass == now < MaxTime /\ now' = now + 1 /\ UNCHANGED <<key, state, known, since, writes, answers>>

\* Two messages of one server on their way are enough for one to overtake the other.
Flying(s) == Cardinality({w \in writes : w.by = s}) + Cardinality({a \in answers : a.to = s})

\* Only a write that the store can still take.
Write(s) == Flying(s) < 2 /\ (known[s] = key.change \/ ~CheckChange) /\ writes' = writes \cup {[by |-> s, after |-> known[s], sent |-> now]}

Look(s) ==
    /\ state[s] = "waits" /\ key.change # known[s]
    /\ known' = [known EXCEPT ![s] = key.change]
    /\ since' = [since EXCEPT ![s] = now]
    /\ UNCHANGED <<now, key, state, writes, answers>>

Take(s) ==
    /\ state[s] = "waits"
    \* Its own name: nobody else can be running the zone.
    /\ now - since[s] >= TakeAfter \/ (known[s] = key.change /\ key.by = s)
    /\ Write(s)
    /\ UNCHANGED <<now, key, state, known, since, answers>>

Renew(s) == Runs(s) /\ Write(s) /\ UNCHANGED <<now, key, state, known, since, answers>>

Store(w) ==
    /\ w \in writes
    /\ w.after = key.change \/ ~CheckChange
    /\ key' = [change |-> key.change + 1, by |-> w.by]
    /\ answers' = answers \cup {[to |-> w.by, change |-> key.change + 1, sent |-> w.sent]}
    \* With the check, the store will never take the others: the model forgets them.
    /\ writes' = IF CheckChange THEN {} ELSE writes \ {w}
    /\ UNCHANGED <<now, state, known, since>>

Later(a, b) == IF a > b THEN a ELSE b

Hear(a) ==
    LET s == a.to
        from == IF CountFromSend THEN a.sent ELSE now
    IN
    /\ a \in answers /\ state[s] # "dead"
    /\ state[s] = "holds" => Runs(s)
    /\ state' = [state EXCEPT ![s] = "holds"]
    /\ known' = [known EXCEPT ![s] = Later(@, a.change)]
    /\ since' = [since EXCEPT ![s] = IF state[s] = "holds" THEN Later(@, from) ELSE from]
    /\ answers' = answers \ {a}
    /\ UNCHANGED <<now, key, writes>>

\* The answer to its last write got lost. It reads its own name in the key, and goes on from there. That does not
\* give it more time.
Recognize(s) ==
    /\ Runs(s) /\ key.by = s /\ key.change # known[s]
    /\ known' = [known EXCEPT ![s] = key.change]
    /\ UNCHANGED <<now, key, state, since, writes, answers>>

\* Its time is up.
Stop(s) ==
    /\ state[s] = "holds" /\ ~Runs(s)
    /\ state' = [state EXCEPT ![s] = "waits"]
    /\ since' = [since EXCEPT ![s] = now]
    /\ UNCHANGED <<now, key, known, writes, answers>>

Die(s) ==
    /\ state[s] # "dead"
    /\ state' = [state EXCEPT ![s] = "dead"]
    /\ UNCHANGED <<now, key, known, since, writes, answers>>

Lose(a) == a \in answers /\ answers' = answers \ {a} /\ UNCHANGED <<now, key, state, known, since, writes>>

Next ==
    \/ Pass
    \/ \E s \in Servers : Look(s) \/ Take(s) \/ Renew(s) \/ Recognize(s) \/ Stop(s) \/ Die(s)
    \/ \E w \in writes : Store(w)
    \/ \E a \in answers : Hear(a) \/ Lose(a)

Spec == Init /\ [][Next]_vars

Bounded == key.change <= MaxWrites

OneServer == \A s, t \in Servers : Runs(s) /\ Runs(t) => s = t

\* To see that the design can do something: it must fail.
NobodyEverTakesOver == \A s \in Servers : ~(Runs(s) /\ \E t \in Servers \ {s} : state[t] = "holds")
=============================================================================
