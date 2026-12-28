---
description: Review where the native app's design is under strain, update the pressure ledger, and file at most three tech-debt issues
argument-hint: "[commit to start from]"
---

# Architecture pass

You tend the design of the native app (`explorer-gpui`) and the crates it shares
(`explorer-platform`, `explorer-core`). You notice and record. **You do not
change product code**, and you do not fix what you find. The WebView shell
(`src/`, `src-tauri/src/`) is out of scope.

The result is an updated `docs/architecture-pressure.md` and at most three
issues. A pass that files nothing is a normal result.

## 1. Look

1. `git fetch origin dev`, and branch from `origin/dev`. If the clone is shallow,
   `git fetch --unshallow`.
2. Read the ledger. Its `Covered through` commit is where this pass starts,
   unless one was given: $ARGUMENTS
3. Run `python3 scripts/architecture-scan.py`. It prints evidence, not verdicts:
   sizes, fixes and changes per file, files that change together, repeated code,
   unused items.
4. Read what changed since then: `git log COVERED..origin/dev --no-merges` in the
   three crates. For each fix, ask which abstraction let the bug happen. Read the
   pull request's review comments and what it says was left undone.
5. **Open the code behind anything you mean to write down.** A matching name, a
   high count or a repeated run of lines is a reason to read, not a finding. Say
   in the entry how many sites you read and how many you only counted.

Look for:

- **Strain:** a type gaining unrelated fields; a parameter that is ignored or
  always the same; a special case added for one caller; callers reaching past an
  interface; two places that must change together; several fixes to one seam.
- **Pressure for something new:** the same shape written again, a decision
  repeated at each caller, or an existing helper copied because it lives in the
  wrong module.

## 2. Update the ledger

- **Recheck every existing entry** against the current code, and update its
  numbers and trend. Remove it when the relief has landed, or when its review date
  has passed with nothing new.
- **Strained abstractions** need evidence, the smallest relief, and a trigger
  someone else could check: a number, an event or a commit. "When it gets worse"
  is not a trigger.
- **Abstractions not yet earned** must meet all three conditions stated in the
  ledger before you propose building one. Until then, record what is missing. Do
  not lower the bar because a candidate has waited a long time.
- A candidate you rejected goes under "Looked at and left alone" with the reason.
- Prefer deleting, or reusing something that exists, to adding a mechanism.
- Keep the ledger under 120 lines. Findings about this pass go in the pull
  request, not the ledger.
- Set `Covered through` to the full SHA of the `origin/dev` commit you inspected.

## 3. File issues, three at most

File one only when a trigger has been crossed since the last pass and no open or
closed issue covers it: search with `gh issue list --state all --search`. If more
than three qualify, take those that cost the most now and leave the rest in the
ledger as crossed.

- Label it `tech-debt`. **Never add `ai-ready`**: a human adds that to approve
  the work.
- Title it `type: slug — what changes`. The body has the problem with file paths
  and numbers, the proposal, acceptance criteria, and a `## Screenshots` section
  ("None required" if nothing is visible).
- Link it from the ledger entry.
- A real bug found on the way is an ordinary `bug` issue, without `tech-debt`. It
  counts towards the three.

## 4. Publish

Open one pull request to `dev`, titled `docs: architecture pass YYYY-MM-DD`,
changing only `docs/architecture-pressure.md`. Say in it what was inspected, what
moved, what was filed and why, and what you looked at and decided against. Do not
merge it. If an earlier pass's pull request is still open, update that one
instead.

If nothing in the three crates changed since `Covered through`, stop without a
pull request.
