------------------------------- MODULE Memory -------------------------------
(* What one character remembers of a few others. What it learns can arrive  *)
(* late, twice or in any order: that must change nothing.                   *)
(*                                                                         *)
(* Design: docs/architecture.md, "How the AI talks to a universe", "Memory  *)
(* is short". The switches are all TRUE in the design.                      *)
(*                                                                         *)
(* One tick here is one half-life. A trace with doubt d has certainty       *)
(* 1/2^d when it is learned, so its certainty at tick t is                  *)
(* 1/2^(d + t - at), and it is forgotten once that exponent is over Limit.  *)
(* Traces that fade at the same pace keep their order: the greater          *)
(* at - d is the surer one, at any tick.                                    *)
EXTENDS Integers, FiniteSets

CONSTANTS
    Subjects,        \* numbers, so that a tie can be broken
    MaxTime, MaxDoubt, Limit,
    Capacity,        \* how many subjects fit
    MaxTraces,       \* how many different traces to explore
    KeepSurest,      \* of two traces about one subject, the surer one stays. FALSE: the later one
    BreakTies,       \* two equally sure traces are settled by time, then by content
    DropWeakest      \* over capacity the least sure subject goes. FALSE: the one just learned

VARIABLES
    now,
    heard,           \* every trace that has arrived at least once
    memory           \* the traces kept, at most one per subject

vars == <<now, heard, memory>>

Traces == [subject : Subjects, at : 0..MaxTime, doubt : 0..MaxDoubt, known : {1, 2}]

TypeOK ==
    /\ now \in 0..MaxTime
    /\ heard \subseteq Traces /\ memory \subseteq heard
    /\ \A t, u \in memory : t.subject = u.subject => t = u
    /\ Cardinality(memory) <= Capacity

Strength(t) == t.at - t.doubt
Faded(t)    == t.doubt + now - t.at > Limit

\* t replaces u, which is about the same subject.
Beats(t, u) ==
    IF ~KeepSurest THEN t.at > u.at
    ELSE \/ Strength(t) > Strength(u)
         \/ /\ BreakTies /\ Strength(t) = Strength(u)
            /\ t.at > u.at \/ (t.at = u.at /\ t.known > u.known)

\* t goes before u when there is no room for both.
Weaker(t, u) ==
    \/ Strength(t) < Strength(u)
    \/ Strength(t) = Strength(u) /\ t.subject > u.subject

Weakest(s) == CHOOSE t \in s : \A u \in s \ {t} : Weaker(t, u)

Init == now = 0 /\ heard = {} /\ memory = {}

\* A trace arrives for the first time, or once more.
Learn(t) ==
    /\ t.at <= now
    /\ t \in heard \/ Cardinality(heard) < MaxTraces
    /\ heard' = heard \cup {t}
    /\ LET same == {u \in memory : u.subject = t.subject}
           kept == IF \E u \in same : ~Beats(t, u) THEN memory ELSE (memory \ same) \cup {t}
       IN memory' = IF Cardinality(kept) <= Capacity THEN kept
                    ELSE kept \ {IF DropWeakest THEN Weakest(kept) ELSE t}
    /\ UNCHANGED now

Free ==
    /\ memory' = {t \in memory : ~Faded(t)}
    /\ UNCHANGED <<now, heard>>

Wait == now < MaxTime /\ now' = now + 1 /\ UNCHANGED <<heard, memory>>

Next == Wait \/ Free \/ \E t \in Traces : Learn(t)

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
\* What the character should know, said from what arrived and not from the order.
Surer(t, u) ==
    \/ Strength(t) > Strength(u)
    \/ Strength(t) = Strength(u) /\ (t.at > u.at \/ (t.at = u.at /\ t.known > u.known))

Surest == {t \in heard : \A u \in heard : u.subject = t.subject /\ u # t => Surer(t, u)}
Fits   == {t \in Surest : Cardinality({u \in Surest : u # t /\ Weaker(t, u)}) < Capacity}
Shown(s) == {t \in s : ~Faded(t)}

\* Order, repeats and freeing what has faded change nothing that shows.
OrderChangesNothing == Shown(memory) = Shown(Fits)

\* A rumor never shows in place of something surer about the same subject.
\* Among traces that have all faded, which one is kept does not matter.
SurestStays == \A t \in Shown(memory), u \in heard :
    t.subject = u.subject => Strength(t) >= Strength(u)
=============================================================================
