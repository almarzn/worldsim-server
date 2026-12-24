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
(* `held`. A witness, `chosen`, works out what transitions chose from the   *)
(* inputs alone. The promises have their own definitions, further down, and *)
(* never use those of the design. From the design they only read what a     *)
(* universe can see: the new path, and the first state that ended.          *)
(*                                                                         *)
(* A group with nothing left to try after a failure gives way like a closed *)
(* one, so a step sees it as closed. proofs/reaction has the failures.      *)
EXTENDS Naturals, Sequences

CONSTANTS
    FollowEvents,    \* an event leads where it says
    FollowResults,   \* a finished state leads where its transition says
    ReplaceFinished, \* a finished state is replaced even when it has no transition
    ChooseBelow,     \* ... under its parent. FALSE: from the root
    LookAbove,       \* ... unless a state above it is beaten, which comes first
    HoldTransitions, \* scores leave a state alone when a transition chose it
    RecordHold,      \* the design notes which states a transition chose
    ReleaseEmpty,    \* a group without a task is only protected until what is inside it finishes
    CloseEmpty,      \* a group with nothing open inside is closed
    RulesFromRoot,   \* the condition nearest to the root wins as long as it holds
    RulesInside,     \* a condition on a state only leads inside that state: other trees are refused
    RulesLetGo,      \* a state that a condition chose is only protected while it holds
    RulesHold,       \* scores leave alone the state that a condition names, while it holds
    RulesKeep        \* ... and a group around it that starts over goes back there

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
None   == "none"

Kids(group) == CASE group = "root" -> {"a", "g"} [] group = "g" -> {"b", "h"}
                 [] group = "h" -> {"c", "d"} [] OTHER -> {}

Promises == {"TransitionFollowed", "TransitionKept", "RunningKept", "ResultsCount",
             "BetterWins", "NeverEmpty", "ConditionKept"}

TypeOK ==
    /\ path \in {PathTo[s] : s \in States} \cup {<<>>}
    /\ finished \subseteq DOMAIN path
    /\ held \subseteq DOMAIN path /\ chosen \subseteq DOMAIN path
    /\ empty \subseteq Groups
    /\ broken \subseteq Promises

Init ==
    /\ path = <<>> /\ finished = {} /\ held = {} /\ chosen = {} /\ broken = {}
    /\ empty \in SUBSET Groups

\* What one step is given. `best` is the best state of each group, by more than
\* the bonus of the active one. `shut` holds the closed states. `after` is where
\* the transition of the finished state leads.
Bests == [root : Kids("root"), g : Kids("g"), h : Kids("h")]
Shuts == {{}} \cup {{s} : s \in States} \cup {{"c", "d"}, {"b", "h"}, {"a", "g"}, {"b", "c", "d"}}

End(p)      == IF p = <<>> THEN "root" ELSE p[Len(p)]
Above(p, d) == IF d = 1 THEN "root" ELSE p[d - 1]
Top(p, d)   == SubSeq(p, 1, d)
Least(s)    == CHOOSE x \in s : \A y \in s : x <= y
Greatest(s) == CHOOSE x \in s : \A y \in s : x >= y
Max(x, y)   == IF x > y THEN x ELSE y
Active(p, target) == Len(PathTo[target]) <= Len(p) /\ p[Len(PathTo[target])] = target

\* The first depth where two paths differ. Past both of them, when they do not.
Never      == 9
Fork(p, q) == IF p = q THEN Never
              ELSE Least({d \in 1..4 : d > Len(p) \/ d > Len(q) \/ (d <= Len(p) /\ d <= Len(q) /\ p[d] # q[d])})

-----------------------------------------------------------------------------
\* The design

RECURSIVE Open(_, _)
Open(s, shut) ==
    s \notin shut /\ (s \in Groups /\ CloseEmpty => \E k \in Kids(s) : Open(k, shut))

Pick(group, best, shut) ==
    LET open == {s \in Kids(group) : Open(s, shut)}
    IN IF open = {} THEN None ELSE IF best[group] \in open THEN best[group] ELSE CHOOSE s \in open : TRUE

RECURSIVE Descend(_, _, _)
Descend(p, best, shut) ==
    IF End(p) \notin Groups \cup {"root"} \/ Pick(End(p), best, shut) = None THEN p
    ELSE Descend(Append(p, Pick(End(p), best, shut)), best, shut)

Opens(target, shut) == \A d \in DOMAIN PathTo[target] : Open(PathTo[target][d], shut)

\* The groups without a task around a finished state, up to the first one that has a task.
Released == {d \in DOMAIN path : path[d] \in empty
                /\ \E f \in finished : f > d /\ \A e \in (d + 1)..(f - 1) : path[e] \in empty}

\* A held state is only beaten when it closes.
Beaten(p, d, holds, best, shut) ==
    \/ ~Open(p[d], shut)
    \/ d \notin holds /\ p[d] # Pick(Above(p, d), best, shut)

\* `from` is the first depth that ends or starts over. A step that a transition causes
\* protects the states it enters, and the one it names.
Jump(p, target, limit, best, shut) ==
    LET to   == Descend(PathTo[target], best, shut)
        fork == Fork(p, to)
        from == IF fork < limit THEN fork ELSE limit
    IN [to |-> to, from |-> from, new |-> (from..Len(PathTo[target])) \cup {Len(PathTo[target])}]

Choice(to, from) == [to |-> to, from |-> from, new |-> {}]

\* The finished state nearest to the root is replaced: by its transition, or by scores. Scores go
\* back to the first `stay` states.
Result(p, ends, after, stay, best, shut) ==
    LET first == Least(ends)
        base  == IF ChooseBelow THEN first ELSE 1
        kept  == IF RulesKeep THEN stay ELSE 0
    IN IF after # None /\ Opens(after, shut) /\ FollowResults THEN Jump(p, after, first, best, shut)
       ELSE IF ReplaceFinished THEN Choice(Descend(Top(p, Max(base - 1, kept)), best, shut), base)
       ELSE Choice(p, Never)

\* `leads` is where an event or a condition leads, or None. Else, a condition names the state at
\* depth `stay`, unless it is 0.
Decide(p, ends, holds, leads, after, stay, best, shut) ==
    IF leads # None THEN Jump(p, leads, Never, best, shut)
    ELSE LET result == IF ends # {} THEN Result(p, ends, after, stay, best, shut)
                       ELSE Choice(Descend(p, best, shut), Never)
             below  == IF ends = {} THEN Never ELSE Least(ends)
             safe   == holds \cup (IF RulesHold THEN 1..stay ELSE {})
             beaten == IF LookAbove \/ ends = {}
                       THEN {d \in DOMAIN p : d < below /\ Beaten(p, d, safe, best, shut)} ELSE {}
         IN IF beaten = {} THEN result
            ELSE Choice(Descend(Top(p, Least(beaten) - 1), best, shut), Least(beaten))

\* Where the conditions lead, when they hold: `r1` then `r2` are on the root, `r3` is on "g".
\* The one nearest to the root wins. Once its target is active, the others can only lead
\* inside that target. `stay` is the depth of the deepest active target.
Rule(p, r1, r2, r3, shut) ==
    LET rules     == <<r1, r2, IF Active(p, "g") THEN r3 ELSE None>>
        on(i)     == rules[i] # None /\ Opens(rules[i], shut) /\ Active(p, rules[i])
        inside(i) == \A j \in 1..(i - 1) :
                        RulesFromRoot /\ on(j) => Active(PathTo[rules[i]], rules[j])
        fires     == {i \in 1..3 : rules[i] # None /\ Opens(rules[i], shut) /\ ~on(i) /\ inside(i)}
    IN [leads |-> IF fires = {} THEN None ELSE rules[Least(fires)],
        stay  |-> Greatest({0} \cup {Len(PathTo[rules[j]]) : j \in {j \in 1..3 : on(j)}})]

-----------------------------------------------------------------------------
\* The promises, in their own words

CanOpen(s, shut) ==
    /\ s \notin shut
    /\ s = "h" => ~({"c", "d"} \subseteq shut)
    /\ s = "g" => "b" \notin shut \/ ("h" \notin shut /\ ~({"c", "d"} \subseteq shut))

Reachable(target, shut) == \A d \in DOMAIN PathTo[target] : CanOpen(PathTo[target][d], shut)

BestOpen(group, best, shut) ==
    IF \E s \in Kids(group) : CanOpen(s, shut)
    THEN CHOOSE s \in Kids(group) : CanOpen(s, shut) /\
            (s = best[group] \/ ~CanOpen(best[group], shut))
    ELSE None

\* The path to a state, with the best states below it.
Whole(target, best, shut) ==
    LET h == <<"g", "h", BestOpen("h", best, shut)>>
    IN CASE target = "h" -> h
         [] target = "g" -> IF BestOpen("g", best, shut) = "h" THEN h ELSE <<"g", "b">>
         [] OTHER -> PathTo[target]

\* A closed state is never the best, unless its whole group is closed. Other inputs repeat these.
Fits(best, shut) == \A p \in DOMAIN best :
    IF \E s \in Kids(p) : CanOpen(s, shut) THEN CanOpen(best[p], shut)
    ELSE best[p] = CHOOSE s \in Kids(p) : TRUE

\* A protection ends when the state finishes. A group without a task never does: its protection
\* ends when something inside it finishes, with only groups like it in between.
StillChosen(d) ==
    /\ d \in chosen /\ d \notin finished
    /\ path[d] \in empty => ~\E f \in finished : f > d /\ ({path[e] : e \in d..(f - 1)} \subseteq empty)

Checks(event, rule, after, stay, best, shut, to, from) ==
    LET named  == event # None /\ Reachable(event, shut) /\ Active(path, event)
        jumps  == event # None /\ Reachable(event, shut) /\ ~Active(path, event)
        safe   == {d \in DOMAIN path : StillChosen(d)
                        \/ (named /\ d = Len(PathTo[event]) /\ d \notin finished)}
        lost   == {d \in DOMAIN path : \/ ~CanOpen(path[d], shut)
                                       \/ d \notin safe /\ d > stay /\ path[d] # BestOpen(Above(path, d), best, shut)}
        first  == IF finished = {} THEN Never ELSE Least(finished)
        leads  == ~jumps /\ finished # {} /\ after # None /\ Reachable(after, shut)
        \* A better state above the finished one comes before it.
        moves  == jumps \/ (leads /\ \A d \in lost : d >= first)
        target == IF jumps THEN event ELSE after
        scores == ~moves
    IN [ chosen |-> {d \in safe : d < from} \cup
                    (IF moves /\ ~(jumps /\ rule) THEN {d \in DOMAIN PathTo[target] : d >= from \/ PathTo[target][d] = target}
                     ELSE {}),
         broken |->
            \* A transition leads where it says, and to the best states below.
            (IF moves => to = Whole(target, best, shut) THEN {} ELSE {"TransitionFollowed"}) \cup
            \* Scores never end a state that a transition chose, unless it is closed.
            (IF scores /\ from \in safe => ~CanOpen(path[from], shut) THEN {} ELSE {"TransitionKept"}) \cup
            \* Only a transition takes the character out of the state that a condition names.
            (IF stay > 0 /\ ~moves => Active(to, path[stay]) THEN {} ELSE {"ConditionKept"}) \cup
            \* A state that still runs does not start over.
            (IF from \in DOMAIN path \ finished /\ from \in DOMAIN to => to[from] # path[from]
             THEN {} ELSE {"RunningKept"}) \cup
            \* A finished state ends at once, unless an event leads elsewhere.
            (IF ~jumps /\ finished # {} => from <= first THEN {} ELSE {"ResultsCount"}) \cup
            \* The first state from the root that is closed, or beaten and not protected, is
            \* replaced at once by the best one, unless one above it finished.
            (IF scores /\ lost # {} /\ ~(from < Least(lost) /\ from \in finished) =>
                    /\ from = Least(lost)
                    /\ LET first_best == BestOpen(Above(path, from), best, shut)
                       IN IF first_best = None THEN Len(to) < from
                          ELSE from \in DOMAIN to /\ to[from] = first_best
             THEN {} ELSE {"BetterWins"}) \cup
            \* The character always does something, unless nothing at all is open.
            (IF \/ to # <<>> /\ to[Len(to)] \notin Groups
                \/ to = <<>> /\ BestOpen("root", best, shut) = None
             THEN {} ELSE {"NeverEmpty"}) ]

Next ==
    \* `rule`: a condition leads to `event`, and not an event.
    \E best \in Bests, shut \in Shuts, event \in States \cup {None}, rule \in BOOLEAN :
    \E after \in IF finished = {} THEN {None} ELSE States \cup {None}, stay \in 0..Len(path) :
        /\ Fits(best, shut)
        /\ rule => event # None /\ Reachable(event, shut) /\ ~Active(path, event)
        /\ event # None /\ Reachable(event, shut) /\ ~Active(path, event)
              => after = None /\ stay = 0
        /\ stay > 0 => Reachable(path[stay], shut)
        \* A condition whose state finished does not count any more, see proofs/reaction.
        /\ stay \notin finished
        \* A closed target counts for nothing, so one such case is enough.
        /\ event # None /\ ~Reachable(event, shut) => after = None /\ stay = 0
        /\ after # None /\ ~Reachable(after, shut) => event = None /\ stay = 0
        /\ LET goes  == event # None /\ Opens(event, shut)
               named == IF goes /\ Active(path, event) THEN {Len(PathTo[event])} ELSE {}
               leads == IF goes /\ ~Active(path, event) /\ FollowEvents THEN event ELSE None
               holds == IF HoldTransitions
                        THEN ((held \ IF ReleaseEmpty THEN Released ELSE {}) \cup named) \ finished
                        ELSE {}
               step  == Decide(path, finished, holds, leads, after, stay, best, shut)
               seen  == Checks(event, rule, after, stay, best, shut, step.to, step.from)
           IN
           /\ path' = step.to
           /\ held' = IF RecordHold THEN {d \in holds : d < step.from} \cup (IF rule /\ RulesLetGo THEN {} ELSE step.new) ELSE {}
           /\ chosen' = seen.chosen \cap DOMAIN step.to
           /\ broken' = seen.broken
           \* A state that stays active keeps its result. A group without a task has none.
           /\ \E ends \in SUBSET {d \in DOMAIN step.to : step.to[d] \notin empty} :
                 /\ {d \in finished : d < step.from} \subseteq ends
                 /\ finished' = ends
           /\ UNCHANGED empty

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
TransitionFollowed == "TransitionFollowed" \notin broken
TransitionKept     == "TransitionKept" \notin broken
RunningKept        == "RunningKept" \notin broken
ResultsCount       == "ResultsCount" \notin broken
BetterWins         == "BetterWins" \notin broken
NeverEmpty         == "NeverEmpty" \notin broken
ConditionKept      == "ConditionKept" \notin broken

\* Where three conditions lead, in the words of the promises. Any number of them can hold.
\* A target that is closed counts for nothing. Only the path matters here: which conditions wait
\* or do not count any more is in proofs/reaction.
ConditionLeads ==
    finished = {} /\ empty = {} /\ held = {} =>
        \A shut \in Shuts, r1, r2, r3 \in States \cup {None} :
            LET all  == <<r1, r2, IF path # <<>> /\ path[1] = "g" THEN r3 ELSE None>>
                live == {i \in 1..3 : all[i] # None /\ Reachable(all[i], shut)}
                here == {i \in live : \E d \in DOMAIN path : path[d] = all[i]}
                next == {i \in live \ here : \A j \in here : j < i =>
                            \E d \in DOMAIN PathTo[all[i]] : PathTo[all[i]][d] = all[j]}
                rule == Rule(path, r1, r2, r3, shut)
            IN /\ IF next = {} THEN rule.leads = None
                  ELSE \E i \in next : rule.leads = all[i] /\ \A j \in next : i <= j
               /\ \A i \in here : rule.stay >= Len(PathTo[all[i]])
               /\ rule.stay > 0 => \E i \in here : rule.stay = Len(PathTo[all[i]])

\* While nothing changes around the character, it settles: with any two conditions on the root
\* and one on "g", no state keeps ending and starting.
InG == {s \in States : PathTo[s][1] = "g"}

Quiet(now, r1, r2, r3, best, shut) ==
    LET rule  == Rule(now.path, r1, r2, r3, shut)
        step  == Decide(now.path, {}, now.held, rule.leads, None, rule.stay, best, shut)
    IN [path |-> step.to, held |-> {d \in now.held : d < step.from}]

\* A state that already is where the conditions lead never ends, so three steps are enough: one
\* for each condition.
Settles ==
    finished = {} /\ empty = {} =>
        \A best \in Bests, shut \in Shuts :
            Fits(best, shut) =>
                \A r1, r2 \in States \cup {None}, r3 \in (IF RulesInside THEN InG ELSE States) \cup {None} :
                    LET one   == Quiet([path |-> path, held |-> held], r1, r2, r3, best, shut)
                        two   == Quiet(one, r1, r2, r3, best, shut)
                        three == Quiet(two, r1, r2, r3, best, shut)
                        four  == Quiet(three, r1, r2, r3, best, shut)
                    IN four.path = three.path
=============================================================================
