----------------------------- MODULE StateTree ------------------------------
(* How a character changes state when states sit inside each other: "a", or *)
(* the group "g" with "b1" or "b2" inside it. "g" has a task of its own, so *)
(* it can still run when the state inside it finishes.                      *)
(*                                                                         *)
(* Design: docs/architecture.md, "How the AI talks to a universe". The      *)
(* switches are all TRUE in the design.                                     *)
(*                                                                         *)
(* Scores are free: at each step, any state can be the best of its group,   *)
(* by more than the bonus of the active one. Conditions that close a state  *)
(* are not modeled.                                                         *)
EXTENDS Naturals, Sequences

CONSTANTS
    ChooseBelow,     \* a finished state is replaced under its parent. FALSE: from the root
    LookAbove,       \* ... unless a state above it is beaten, which comes first
    HoldTransitions  \* scores leave a state alone when a transition chose it

VARIABLES
    path,            \* the active states below the root, from the top down
    finished,        \* the depths of the path that finished at the last step
    held,            \* the depths that a transition chose
    last             \* the last step: what it started from, why it changed, and from which depth

vars == <<path, finished, held, last>>

Paths  == {<<"a">>, <<"g", "b1">>, <<"g", "b2">>}
Depths == {1, 2}
Same   == 3          \* "nothing changed", deeper than any state

TypeOK ==
    /\ path \in Paths
    /\ finished \subseteq DOMAIN path /\ held \subseteq DOMAIN path
    /\ last \in [path : Paths, finished : SUBSET Depths, held : SUBSET Depths,
                 top : {"a", "g"}, cause : {"none", "transition", "scores"}, from : 1..Same]

Init ==
    /\ path \in Paths
    /\ finished = {} /\ held = {}
    /\ last = [path |-> path, finished |-> {}, held |-> {}, top |-> path[1],
               cause |-> "none", from |-> Same]

-----------------------------------------------------------------------------
Shallowest(s) == CHOOSE d \in s : \A e \in s : d <= e

\* The best path from the root, and the best one that stays in "g".
Best(top, inner) == IF top = "a" THEN <<"a">> ELSE <<"g", inner>>

\* The first depth where two paths differ.
Fork(p, q) == IF p[1] # q[1] THEN 1 ELSE IF p # q THEN 2 ELSE Same

Min(a, b) == IF a < b THEN a ELSE b

Go(to, from, holds, cause, top) ==
    /\ path' = to
    /\ held' = {d \in held : d < from} \cup holds
    \* A state that stays active keeps its result: a finished task goes on saying so.
    /\ \E new \in SUBSET {d \in DOMAIN to : d >= from \/ d \notin finished} :
          finished' = new \cup {d \in finished : d < from}
    /\ last' = [path |-> path, finished |-> finished, held |-> held, top |-> top,
                cause |-> cause, from |-> from]

\* An event, or a result that a transition handles, leads to a state. A target "g"
\* is held alone, and scores choose inside it.
Transition(to, target, top) ==
    \E result \in finished \cup {Same} :
        LET from == Min(Fork(path, to), result) IN
        Go(to, from, {d \in from..target : from # Same}, "transition", top)

Beaten(d, top, inner) ==
    /\ d \in DOMAIN path /\ ~(d \in held /\ HoldTransitions)
    /\ path[d] # <<top, inner>>[d]

\* No transition applies: a finished state is replaced, or a better one wins.
Choose(top, inner) ==
    LET again  == IF finished = {} THEN Same ELSE Shallowest(finished)
        beaten == {d \in Depths : d < again /\ Beaten(d, top, inner)}
        above  == IF LookAbove \/ again = Same THEN beaten ELSE {}
        from   == IF again # Same /\ ~ChooseBelow THEN 1
                  ELSE IF above # {} THEN Shallowest(above) ELSE again
    IN CASE from = 1    -> Go(Best(top, inner), 1, {}, "scores", top)
         [] from = 2    -> Go(<<"g", inner>>, 2, {}, "scores", top)
         [] from = Same -> Go(path, Same, {}, "none", top)

Next ==
    \E top \in {"a", "g"}, inner \in {"b1", "b2"} :
        \/ Choose(top, inner)
        \/ \E to \in Paths, target \in Depths :
              target \in DOMAIN to /\ Transition(to, target, top)

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
\* A state that a transition chose stays until it finishes, or until a better
\* state wins above it.
TransitionKept ==
    last.cause = "scores" => last.from \notin last.held \ last.finished

\* A state that still runs is not started over because of what is inside it.
RunningKept ==
    last.cause = "scores" /\ last.from \notin last.finished => path[last.from] # last.path[last.from]

\* A finished state is replaced or started over at the next step. When an event comes
\* first and leaves that state active, its result still counts at the step after.
ResultsCount ==
    \A d \in last.finished :
        last.from <= d \/ (last.cause = "transition" /\ d \in finished)

\* A better state wins at once, even when the one inside the active state
\* finishes at every step.
BetterWins ==
    last.cause # "transition" /\ 1 \notin last.held => path[1] = last.top
=============================================================================
