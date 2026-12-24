----------------------------- MODULE StateTree ------------------------------
(* How a character changes state when states sit inside each other:         *)
(*                                                                         *)
(*     a                                                                    *)
(*     g:  b                                                                *)
(*         h:  c                                                            *)
(*             d                                                            *)
(*                                                                         *)
(* Any state can be the best of its group, closed, named by an event, or    *)
(* named by the transition of a finished one. The groups "g" and "h" have a *)
(* task of their own or not.                                                *)
(*                                                                         *)
(* Design: docs/architecture.md, "How the AI talks to a universe". The      *)
(* switches are all TRUE in the design.                                     *)
(*                                                                         *)
(* The design keeps its own list of the states to protect from scores,      *)
(* `held`. A witness, `chosen`, notes what transitions really chose. The    *)
(* promises only trust the witness.                                         *)
EXTENDS Naturals, Sequences

CONSTANTS
    ReplaceFinished, \* a finished state is replaced even when it has no transition
    ChooseBelow,     \* a finished state is replaced under its parent. FALSE: from the root
    LookAbove,       \* ... unless a state above it is beaten, which comes first
    HoldTransitions, \* scores leave a state alone when a transition chose it
    RecordHold,      \* the design notes which states a transition chose
    ReleaseEmpty,    \* a group without a task is only protected until what is inside it finishes
    KeepGroup        \* a group with nothing open inside looks again, and does not start over

VARIABLES
    path,            \* the active states below the root, from the top down
    finished,        \* the depths of the path that finished at the last step
    held,            \* the depths that the design protects from scores
    chosen,          \* the witness: the depths that transitions chose, and that still count
    empty,           \* the groups without a task of their own
    broken           \* the promises that a step has broken

vars == <<path, finished, held, chosen, empty, broken>>

PathTo == [a |-> <<"a">>, g |-> <<"g">>, b |-> <<"g", "b">>, h |-> <<"g", "h">>,
           c |-> <<"g", "h", "c">>, d |-> <<"g", "h", "d">>]
States == DOMAIN PathTo
Groups == {"g", "h"}
Depths == 1..3
None   == "none"

Kids(group) == CASE group = "root" -> {"a", "g"} [] group = "g" -> {"b", "h"}
                 [] group = "h" -> {"c", "d"} [] OTHER -> {}

Promises == {"TransitionKept", "RunningKept", "ResultsCount", "BetterWins"}

TypeOK ==
    /\ path \in {PathTo[s] : s \in States} \cup {<<>>}
    /\ finished \subseteq DOMAIN path
    /\ held \subseteq DOMAIN path /\ chosen \subseteq DOMAIN path
    /\ empty \subseteq Groups
    /\ broken \subseteq Promises

Init ==
    /\ path = <<>> /\ finished = {} /\ held = {} /\ chosen = {} /\ broken = {}
    /\ empty \in SUBSET Groups

-----------------------------------------------------------------------------
\* What one step is given. `best` is the best state of each group, by more than
\* the bonus of the active one. `shut` holds the closed states. `after` is where
\* the transition of the finished state leads.
Bests == [root : Kids("root"), g : Kids("g"), h : Kids("h")]
\* A closed state is never the best, unless its whole group is closed.
Fits(best, shut) == \A p \in DOMAIN best :
    IF Kids(p) \subseteq shut THEN best[p] = CHOOSE s \in Kids(p) : TRUE ELSE best[p] \notin shut
Shuts == {{}} \cup {{s} : s \in States} \cup {{"c", "d"}, {"b", "h"}, {"a", "g"}}

End(p)     == IF p = <<>> THEN "root" ELSE p[Len(p)]
Above(p, d) == IF d = 1 THEN "root" ELSE p[d - 1]
Top(p, d)  == SubSeq(p, 1, d)
Least(s)   == CHOOSE x \in s : \A y \in s : x <= y

\* The first depth where two paths differ. Past both of them, when they do not.
Never      == 9
Fork(p, q) == IF p = q THEN Never
              ELSE Least({d \in 1..4 : d > Len(p) \/ d > Len(q) \/ (d <= Len(p) /\ d <= Len(q) /\ p[d] # q[d])})

Pick(group, best, shut) ==
    LET open == Kids(group) \ shut
    IN IF open = {} THEN None ELSE IF best[group] \in open THEN best[group] ELSE CHOOSE s \in open : TRUE

RECURSIVE Descend(_, _, _)
Descend(p, best, shut) ==
    IF End(p) \notin Groups \cup {"root"} \/ Pick(End(p), best, shut) = None THEN p
    ELSE Descend(Append(p, Pick(End(p), best, shut)), best, shut)

Opens(target, shut)  == \A d \in DOMAIN PathTo[target] : PathTo[target][d] \notin shut
Active(target)       == Len(PathTo[target]) <= Len(path) /\ path[Len(PathTo[target])] = target

\* A group with nothing open inside fails.
Childless(p) == End(p) \in Groups

\* The groups without a task around a finished state, up to the first one that has a task.
Released == {d \in DOMAIN path : path[d] \in empty
                /\ \E f \in finished : f > d /\ \A e \in (d + 1)..(f - 1) : path[e] \in empty}

-----------------------------------------------------------------------------
\* The design

Beaten(d, holds, best, shut) ==
    \/ path[d] \in shut
    \/ d \notin holds /\ path[d] # Pick(Above(path, d), best, shut)

\* A step that a transition causes protects the states it enters, and the one it names.
Jump(target, limit, best, shut) ==
    LET to   == Descend(PathTo[target], best, shut)
        fork == Fork(path, to)
        from == IF fork < limit THEN fork ELSE limit
    IN [to |-> to, from |-> from, cause |-> "transition",
        new |-> (from..Len(PathTo[target])) \cup {Len(PathTo[target])}]

Choice(to, from) == [to |-> to, from |-> from, cause |-> "scores", new |-> {}]

\* The finished state nearest to the root is replaced: by its transition, or by scores. A
\* group that only fails because nothing opens inside goes on when its replacement is itself.
Result(after, best, shut) ==
    LET first == Least(finished)
        goes  == KeepGroup /\ Childless(path) /\ first = Len(path)
        base  == IF ChooseBelow THEN first ELSE 1
        again == Descend(Top(path, base - 1), best, shut)
    IN IF after # None /\ Opens(after, shut)
       THEN Jump(after, IF goes THEN Never ELSE first, best, shut)
       ELSE IF ~ReplaceFinished THEN Choice(path, Never)
       ELSE Choice(again, IF goes THEN Fork(path, again) ELSE base)

Decide(holds, event, after, best, shut) ==
    IF event # None /\ Opens(event, shut) /\ ~Active(event) THEN Jump(event, Never, best, shut)
    ELSE LET result == IF path = <<>> THEN Choice(Descend(<<>>, best, shut), 1)
                       ELSE IF finished = {} THEN Choice(path, Never)
                       ELSE Result(after, best, shut)
             beaten == IF LookAbove \/ finished = {}
                       THEN {d \in DOMAIN path : d < result.from /\ Beaten(d, holds, best, shut)} ELSE {}
         IN IF beaten = {} THEN result
            ELSE Choice(Descend(Top(path, Least(beaten) - 1), best, shut), Least(beaten))

-----------------------------------------------------------------------------
\* The promises, for one step. `safe` is what the witness protects at this step.

\* Scores never replace a state that a transition chose, unless it is closed.
KeepsTransition(step, safe, shut) ==
    step.cause = "scores" /\ step.from \in safe => path[step.from] \in shut

\* A state that still runs does not start over.
KeepsRunning(step) ==
    LET ended == IF Childless(path) THEN finished \ {Len(path)} ELSE finished
    IN step.from \in DOMAIN path \ ended /\ step.from \in DOMAIN step.to
          => step.to[step.from] # path[step.from]

\* A result counts at once, unless an event leads elsewhere. A group with nothing open
\* inside takes the first state that opens.
UsesResults(step, jumps, best, shut) ==
    ~jumps /\ finished # {} =>
        IF Childless(path) /\ Least(finished) = Len(path)
        THEN step.to = path => Pick(End(path), best, shut) = None
        ELSE step.from <= Least(finished)

\* The first state from the root that is closed, or beaten and not protected, is replaced at
\* once by the best one, unless a transition leads elsewhere.
TakesBetter(step, jumps, safe, best, shut) ==
    LET lost == {d \in DOMAIN path : Beaten(d, safe, best, shut)}
    IN ~jumps /\ lost # {} =>
          \/ step.cause = "transition" /\ step.from <= Least(lost)
          \/ step.cause = "scores" /\ step.from < Least(lost) /\ step.from \in finished
          \/ step.cause = "scores" /\ step.from = Least(lost)
                /\ LET best1 == Pick(Above(path, Least(lost)), best, shut)
                   IN IF best1 = None THEN Len(step.to) < Least(lost)
                      ELSE step.from \in DOMAIN step.to /\ step.to[step.from] = best1

Next ==
    \E best \in Bests, shut \in Shuts, event \in States \cup {None} :
    \E after \in IF finished = {} THEN {None} ELSE States \cup {None} :
        /\ Fits(best, shut)
        /\ (event # None /\ Opens(event, shut) /\ ~Active(event)) => after = None
        /\ LET stays == event # None /\ Opens(event, shut) /\ Active(event)
                jumps == event # None /\ Opens(event, shut) /\ ~Active(event)
                named == IF stays THEN {Len(PathTo[event])} ELSE {}
                holds == IF HoldTransitions
                         THEN ((held \ IF ReleaseEmpty THEN Released ELSE {}) \cup named) \ finished
                         ELSE {}
                safe  == ((chosen \ Released) \cup named) \ finished
                step  == Decide(holds, event, after, best, shut)
                stay  == {d \in finished : d < step.from /\ ~(Childless(path) /\ d = Len(path))}
                bad   == {p \in Promises :
                  ~CASE p = "TransitionKept" -> KeepsTransition(step, safe, shut)
                     [] p = "RunningKept"    -> KeepsRunning(step)
                     [] p = "ResultsCount"   -> UsesResults(step, jumps, best, shut)
                     [] p = "BetterWins"     -> TakesBetter(step, jumps, safe, best, shut)}
            IN
            /\ path' = step.to
            /\ held' = IF RecordHold THEN {d \in holds : d < step.from} \cup step.new ELSE {}
            /\ chosen' = {d \in safe : d < step.from} \cup step.new
            /\ broken' = bad
            \* A state that stays active keeps its result. A group without a task has none.
            /\ \E ends \in SUBSET {d \in DOMAIN step.to : step.to[d] \notin empty} :
                  /\ stay \subseteq ends
                  /\ finished' = IF Childless(step.to) THEN ends \cup {Len(step.to)} ELSE ends
            /\ UNCHANGED empty

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
TransitionKept == "TransitionKept" \notin broken
RunningKept    == "RunningKept" \notin broken
ResultsCount   == "ResultsCount" \notin broken
BetterWins     == "BetterWins" \notin broken
=============================================================================
