Reconsider a finished module, feature or whole repository, including quiet code with green measures. Start with `slimfit next --kind rethink` or the task from `next --all`. [Configuration](help:config) names the user problem and the interface. The worker conducts the review. Measurement, task listing and gates never start a model.

## Before disclosure

Check that the task still matches the current facts. Use a **fresh second agent**, with no inherited conversation, project instructions about the implementation, tools or repository access in this phase. Check that `evidence.brief` contains only the user problem, external constraints and required behaviour. Send only that object and the blind prompt below. Withhold the task, file names, source, diffs, existing solutions and author reasoning. If the brief leaks a solution, independence is unavailable or evidence is missing, report the limitation and leave the scope unreviewed.

### Blind prompt

Design from scratch. What is the user trying to accomplish? Could a different definition of the problem remove work, even the whole feature? What is essential and what is the simplest way to use, understand and change it? Which decisions should a small interface hide? Where does each fact live once? How can operations compose? What must last across runs, failures and future changes? Describe your proposed interface, an example and what could disprove your design. Use only the supplied problem, constraints and required behaviour. Stop before any inspection.

## Save the design

Use the task's `evidence.facts` and distinct session ids. Save the answer verbatim before revealing anything else.

```sh
slimfit record-rethink --facts "$facts" --initiator "$me" --reviewer "$peer" --design "$design"
```

Keep the returned `record` path as `after`. A dry run or a design alone leaves the task open.

## Compare

Now give the **same** reviewer the scope, interface, files and read-only access to this repository. Have it trace actual callers, test its design against the implementation and seek counterexamples in both directions. Compare necessity, simplicity, the problem definition, module depth, sources of truth, composition and durability. Include the value a deletion would lose. Prefer lower understanding, use and change costs, even when removing a concept adds lines. Any later change still follows [growth review](help:reviewer). No score, deletion target or requirement to find fault.

Have it return a JSON array with at least one finding. Each object needs all of these strings.

- `reference` cites a checkable interface, call path or scenario.
- `cost` and `value` explain today's burden and what is worth keeping.
- `alternative` compares the blind design to what exists. `counterexample` gives a case that challenges the recommendation or what the reviewer tried to disprove it.
- `impact` covers users, compatibility and migration. `verify` says how to check the claim.
- `verdict` is `keep` with the reasons above, or `ask-user` for a proposal. Explicitly flag any user-visible change, removal or compatibility break for the user's decision.

```sh
slimfit record-rethink --facts "$facts" --initiator "$me" --reviewer "$peer" --after "$after" --findings "$findings"
slimfit next --all --kind rethink
```

Check that the scope left the list. Commit only both records under `.slimfit/rethink/`. Never act on a proposal, authorize follow-up work or infer consent. The records establish a saved design followed by a linked comparison. Session ids, isolation and the truth of the findings are the caller's word. The gate never judges a conclusion.
