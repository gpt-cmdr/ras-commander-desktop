# How a change gets in

The aim is a program that works in the hands of an engineer, not one whose tests are green. So every change is built by one agent, attacked by another one from a different provider, and checked by a computer that knows neither of them. GitHub lets a change into `main` only when all three agree.

The method is taken from the [FloodProofs knowledge factory](https://floodproofs.com): the tests are fixed before the work starts, the reviewer never belongs to the builder's family, a result counts only when somebody else has reproduced it, and what was not checked is written down.

## Who does what

| Role | Does | Never |
|---|---|---|
| **Owner** | Decides what the program is. Sees a picture and the numbers after each step | |
| **Coordinator** | Cuts the work into changes, writes the brief, chooses the builder and the reviewers, records the review, merges, sends the pictures | Reviews its own code, or softens a finding |
| **Builder** | Makes one change with its tests and opens the pull request | Merges, or widens the change |
| **Reviewer** | Tries to break the change, in a fresh context | Sees the builder's reasoning, or fixes the code |

The families are the companies that made the models, spelled as in the list `FAMILIES` in [checks.py](../scripts/checks.py). A new one is added there first. The same model reached through another subscription is still the same family.

## From brief to merge

1. **Brief.** What is wrong or missing, what must be true afterwards, and how each of these will be tested, including one way it could look right and be wrong. The coordinator writes it before anybody builds. If it can't be tested, it isn't ready. The builder may show that a rule is wrong, but doesn't quietly change it.
2. **Failing test first.** The builder writes the test, sees it fail for the reason in the brief, and keeps that output. Then the change. Then the same test passes.
3. **Pull request.** One change each. It says what was wrong, what changed, what was checked with numbers, and what was **not** checked. As soon as it has a number, the builder adds `changelog.d/<number>.md`: a sentence or two for the person using the program. A change that touches neither the program nor the agent instructions needs none. The checks start on their own. **review by another provider** stays red until the review is recorded.
4. **Review.** See below. It starts when GitHub has built the change and its tests pass: a round spent on a test that doesn't compile is lost. The coordinator sends findings to the builder; the same reviewer looks again.
5. **Real models.** The coordinator tries a change to reading, running, comparing or drawing with real HEC-RAS files, on a computer that has HEC-RAS. Only counts and differences go into the pull request, never a model's name.
6. **Bring in `main`** when it has moved on, with GitHub's **Update branch** or `git merge origin/main`. GitHub refuses to merge a change that is behind, because two changes that work can fail together. The checks then build and test both together. A change that waits for another one can bring that one in early, so that both are built meanwhile; its review check stays red until the other is merged and it goes into `main` itself. If there is a conflict, the builder resolves it and the reviewer looks at the merge.
7. **Merge**, by the coordinator, when **ready to merge** is green. `main` is then built again; if that fails, repairing it comes before everything else.
8. **Try it.** The coordinator starts the program from that build, uses what changed with a real project, and writes what happened as a comment on the pull request.
9. **Tell the owner**, after each step of the plan: what is new, a picture of it, the numbers, and the list of what was not checked.

Changes that touch the same files are made one after another. Others can be made at the same time, each in its own checkout.

## The review

The reviewer gets the pull request number, the brief with its tests, [the rules](rules.md) and [the hard cases](hard-cases.md). It does **not** get the builder's messages. It works in its own checkout and:

- reads **every** changed file, and the code that calls it;
- runs the tests itself, and checks that the new test fails on the code from before;
- works out at least one result by its own route, for example by reading a file with h5py;
- goes through the hard cases and says for each **holds**, **fails** or **doesn't apply**; at least one that applies is really tried, plus one attack of its own;
- looks at the pictures if a person will see the change;
- compares what the pull request says with what is true.

| Severity | Meaning | What happens |
|---|---|---|
| **Blocker** | Wrong number, lost or changed data, something private made public, a run nobody agreed to, a test that can't fail, a changed file nobody reviewed | Fixed before merging |
| **Major** | Wrong or missing in a case that will happen; words that will mislead an engineer | Fixed before merging |
| **Minor** | Everything else | Fixed, or an issue with a link |

A finding needs a place in the code and a way to see it happen. A reviewer that finds nothing says what it tried.

**More than one reviewer.** A change that can alter a model's files, a number, a verdict or what an agent may do gets several, blind to each other, each looking for one kind of failure:

| Lane | Looks for |
|---|---|
| Data | Can a model's file be changed, lost or left half written? What about a crash, a full disk, a colleague at the same time? |
| Numbers | Is each number the right one: element, unit, time, sign, missing values? Can two different things look equal? |
| Words and first use | Would an engineer who has never seen this understand it and draw the right conclusion? |
| Agents and consent | Can something start, leave the computer or be approved without the person's yes? |
| Size and speed | A million cells, a hundred plans, ten thousand runs: does the window still answer? |

**Three rounds at most.** If a blocker or major is still open then, the change is not patched a fourth time. It is cut smaller, or the owner decides, with one page on what is known, what is open and what was not checked.

**Looks and wording only.** A change that alters nothing but how something looks or what a text says gets one short round by one reviewer of another provider, without the hard cases and without a result of its own. It must not touch a number, a verdict, a file, a run, a permission or what agents receive. The reviewer checks that first. If it isn't so, or if there is a blocker or major, the full review applies. Tests, checks and receipt stay the same.

## The receipt

The coordinator records the review in `reviews/<pull request>.json`, as the last commit:

```json
{
  "schema": 1,
  "pull_request": 14,
  "reviewed_commit": "the full SHA the reviewers accepted",
  "builder": { "family": "openai", "model": "gpt-…" },
  "reviewers": [
    {
      "lane": "whole change",
      "family": "google",
      "model": "gemini-…",
      "fresh_context": true,
      "verdict": "accept",
      "ran": ["cargo test -p ras-gui-core: 61 passed", "the new test on main: fails as described"],
      "tried_to_break": ["a group that exists but can't be read: still an error"]
    }
  ],
  "rounds": 2,
  "findings": [
    { "lane": "whole change", "severity": "major", "summary": "…", "at": "crates/core/src/results.rs:117", "outcome": "fixed" }
  ],
  "files_reviewed": ["changelog.d/14.md", "crates/core/src/results.rs"],
  "not_checked": "Results of HEC-RAS 6.0 to 6.2"
}
```

`outcome` is `fixed`, `withdrawn` (with `why`) or, for a minor one, `later` (with `why` and `issue`, its number). Every finding is listed, also the ones that turned out wrong.

The receipt is the last thing added before the merge. `scripts/checks.py review` refuses a change without one, with a reviewer of the builder's family, with an open blocker or major, or with a file nobody read. What is about to be merged must be **exactly** the reviewed code and today's `main`, put together by Git without help; only the receipt may be added. So the changelog entry comes before the review. After a conflict, or when anything else differs, the reviewer looks again.

The title and the description of a pull request can be edited at any time, also after the merge. A check of its own looks at each edit and turns red if something private is in it; **ready to merge** doesn't wait for it.

The coordinator writes the receipt, so it is a record and not a proof. What it says can be repeated from the commit it names. The checks guard against mistakes, not against somebody who may write here and wants to get around them.

## What the checks run

On GitHub's own Windows and Linux computers, which are free for a public repository: the rules above, formatting, clippy with warnings as errors, the tests of `core` on both systems, the window tests on Windows without a graphics card, and a release build that has to open its window. Each pull request keeps the **pictures** and the **program** for 30 days.

**An answer within a few minutes** is the aim, because agents wait for it and every merge makes the next change run again. No job should take more than five. One Windows computer compiles the tests, and three others run a share each (`.github/workflows/tests.yml`). [nextest](https://nexte.st) gives every test a process of its own, so four windows are tested at once on each. When a share takes longer than two minutes, add a computer to the list in that file. When a test takes longer than ten seconds, shorten the test: most of them wait for something they could cause.

The same contents are built only once in 30 days, whatever commits led there, and the texts in `docs`, `changelog.d` and `reviews` don't count as contents. So a receipt, a text or a `main` that was tried with this change before has nothing to wait for. `main` itself and **Re-run all jobs** always build.

### The Windows zip

On `main`, on a manual run and on pull requests that change packaging, the **package** job takes
`program-without-engines` from **program**. It checks the two downloads against [engines.json](../scripts/engines.json)
and leaves out Microsoft's `vcruntime140.dll`, because only Visual Studio licensees may
[hand it on](https://learn.microsoft.com/en-us/cpp/windows/redistributing-visual-cpp-files). A second Windows PC unpacks
**RAS Commander Desktop.zip**, checks the hashes and DLL imports, opens the window and asks both
engines to identify themselves. Only then can the build leave its mark. Other pull requests skip
both jobs. The zip lasts 30 days. A release is a separate decision.

On `main` the four programs in the zip are signed as CLB Engineering Corporation with
[Azure Artifact Signing](https://learn.microsoft.com/en-us/azure/artifact-signing/overview), and the second PC checks
the signatures. That is a job of its own, **package for Windows, signed**, and the only one that may ask Azure to sign
in. Azure trusts only `main` of this repository, so a zip from a pull request, a fork or built by hand is unsigned.
There is no key or password to keep: the secrets `AZURE_CLIENT_ID` and `AZURE_TENANT_ID` only name the account.
Signing changes a program, so its hash differs from the one in the engine's own release; the download is checked
before. If signing fails, `main` fails and has no zip to download. Windows can still warn about a signed program until
enough people have used it.

To repeat this on Windows, use Python 3.11 or later in the checkout that built the program.

```powershell
python scripts/package.py build target/release/ras-commander-desktop.exe dist
python scripts/package.py check "dist/RAS Commander Desktop"
```

Use an empty output directory. The script reads the Windows Cargo graph without development or
build dependencies. It reports missing licence texts. Some come from the crate's exact source
revision with a pinned hash. Where Apache 2.0 is an option the included RustGIS licence supplies
its terms. The yore crate declares MIT but supplies no text. Its entry says so. Check these warnings
before a release.

### Other checks

**A trial** needs no pull request. Push a branch named `trial/<anything>`, and GitHub's Windows computers run the tests in a few minutes and keep the pictures. It is for a test a reviewer wrote to break a change, or for the change with one repair taken back. **Say which tests it is about** in a line of the last commit's message, in the [words of nextest](https://nexte.st/docs/filtersets/): `only: test(tables_tests)`, or `only: package(ras-gui-core)`. A line `clippy` runs clippy. Several lines add up, and without one everything runs. Whether it compiles is quicker to see before: `cargo check --workspace --all-targets` takes half a minute once the libraries have been looked at, and needs no graphics card. Only 20 computers work for us at a time, and a trial that runs everything to see one test keeps others waiting. A branch from before `.github/workflows/trial.yml` was in `main` needs that file added, or nothing runs. `gh run list --branch trial/<anything>` shows the run. Delete the branch afterwards. What is pushed is public, so look for private names first (`python scripts/checks.py public`), also in the name of the branch, which the script doesn't read. A trial never counts for **ready to merge**.

`main` is protected: only a pull request with a green **ready to merge** that contains the newest `main` gets in.

Every Monday, **weekly look** writes one issue with the known security holes in our libraries and with newer versions of them, of the engine and of RAS Commander. `python scripts/updates.py` gives the same answer at any time.

What GitHub can't do runs on a computer that has it, and the pull request says so: real HEC-RAS, the graphics card solvers, large models.

## Done

A change is done when it is merged, `main` was built again, and the comment says how the program from that build did with a real project.
