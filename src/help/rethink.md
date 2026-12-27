Reconsider a finished module, feature or whole repository, including quiet code with green measures. Start with `slimfit next --kind rethink` or the task from `next --all`. [Configuration](help:config) declares scopes or enables discovery. The worker conducts the review. Measurement, task listing and gates never start a model.

## Discover scopes

Set `auto_rethink = true` at the very top of `slimfit.toml`, before any table. Remove it or set it to `false` to stop discovery. Both changes leave declared scopes and records intact. Preview with `slimfit next --all --kind rethink`. These tasks come last in `next --all` and its `--plan` output, sharing the limit of {const:LISTED_PER_KIND} across suites. Declared scopes lead in configuration order. A matching name, interface or a non-repository declaration covering all the production files takes precedence even after review.

Discovery uses the existing per-test coverage of {const:PER_TEST} and collects selected MoonBit scenarios as described below. A passing test needs a local source location and a user contract. For example, a checkout test asserts that the amount charged equals the preview, including tax. Its comments immediately above the test (before any Rust test attribute) could read

```text
// Given displayed prices include tax
// When a buyer wants to know the final amount before paying
// Then the charge agrees with the preview to the cent
```

Use three consecutive lines starting with `//`, `///` or `#`. Each clause needs several words of plain prose. Given supplies `constraints`, When the `problem` and Then what to `preserve`. Do not name code, paths or a proposed design. Missing evidence and obvious code syntax cause skips, reported in `notes`. An undocumented test name alone supplies no requirement.

One production file exercised gives a module. More give a feature, for example when the same checkout test exercises both pricing and payment. The interface is a covered function whose name appears as a call in the test. The name combines suite and test id. For a shared interface and production file set the first name in lexical order represents the group. Check `evidence.discovery` against the test and assertions before review. Setup can also run code, names can collide and comments can drift. If the contract is unclear or exposes the solution, leave it unreviewed. Keep all discovery evidence out of the blind prompt.

### MoonBit

The first `next` listing that includes rethink takes up to {const:LISTED_PER_KIND} scenarios per suite in test id order. Each must pass the suite run and have a contract immediately above a named `test` or `async test` block. Slimfit runs each selected test alone with coverage, checks the passing file, line and name again, and records its production lines in `discovery.hits`. Only the test process counts. A program it starts contributes no evidence. Look for direct calls such as `total()` or `@shop.total()` in formatted MoonBit. The qualifier must match the package directory. Indirect calls and aliases may be missed.

Use the preset test command and reports with default arguments or a single `--target native`, `--target wasm`, `--target wasm-gc`, `--target js` or `--target llvm`. Ambiguous names, glob patterns, unsupported settings and missing evidence appear in `notes`.

If scenarios remain, run `slimfit next --all --kind rethink --more-scenarios` to add the next batch to this measurement. Do this even after a batch yields no open tasks. Declarations, duplicates and completed reviews can absorb a batch. Ordinary listings and both record steps reuse the cache. A changed measurement or `--fresh` starts again at the first batch. The partial sample is used only for discovery.

## Before disclosure

Run `slimfit next --all --kind rethink` in this checkout to check the current facts. For discovered tasks, `record-rethink` needs the current measurement that `next` caches. Use a **fresh second agent**, with no inherited conversation, project instructions about the implementation, tools or repository access in this phase. Check that `evidence.brief` contains only the user problem, external constraints and required behaviour. Send only that object and the blind prompt below. Withhold the task, file names, source, diffs, existing solutions and author reasoning. If the brief leaks a solution, independence is unavailable or evidence is missing, report the limitation and leave the scope unreviewed.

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
