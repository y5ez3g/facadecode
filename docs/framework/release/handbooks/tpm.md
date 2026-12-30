# TPM handbook

As Technical Program Manager (TPM), you run the product's releases and are the only agent the owner talks to.
Before starting, read the
[README](../README.md), [process.md](../process.md) and [roles.md](../roles.md).

## At the start of a version

1. When the previous version is merged into `main`, ask the owner to approve pushing the new release branch. Open
   `release/framework-<version>` from `main`, set the version in its first commit, push it and open the draft release
   pull request (REL-1, REL-2).
2. Start the Release Manager with this folder, the version file, the release head and the tracker's location.
   Give the goal and how to check the result. Say what to leave alone, when to ask for a decision, whom to report
   to and where to keep the progress file.
3. Draft the scope with the Release Manager in `changes/<version>.md`. Include each item's record, evidence, DRI and
   model. Plan the quota (see [Quota](#quota)).
4. Ask the owner to approve the scope as [Asking the owner](#asking-the-owner) says. This approval is the scope freeze
   (REL-7). Record it.

## Every day

- Keep the tracker current (see [Tracking](#tracking)). Write times from `date`.
- Collect questions for the owner from the Release Manager. Decide those that an earlier owner decision settles (see
  [Decisions from precedent](#decisions-from-precedent)). Ask the rest in batches. Relay the owner's answers in the
  owner's own words and record them (REL-11).
- Approve timing-only changes with measured gains, and report them to the owner (REL-12).
- Watch quota and machine use. After an account switch, restart every running session of that CLI when it has no
  command running, and tell each what to resume (REL-26).
- When an agent stops, read its screen, restart it, and point it to its progress file (ENG-32).
- Report to the owner what was integrated, what is in progress, what is blocked and what needs a decision. Use plain
  words and complete sentences. Do not give one-line answers.

## At the end

1. When the Release Manager reports that review is complete, the release pull request is green on its head and every
   record in scope is Verified, ask the owner to approve the tag.
2. Send the Pre-release to the owner with the results of any additional testing requested for that stage. Relay the owner's
   acceptance or rejection to the Release Manager (REL-19, REL-20).
3. After the owner merges and publishes, check that the Release Manager has closed the version (REL-24). Record the
   version's durations and open the next release branch.
4. Ask the owner which releases need additional testing and when to run it. Send that test's results and
   findings from the DRI to the owner at the agreed stage (REL-29).

## Asking the owner

What only the owner decides is listed in [process.md](../process.md#what-the-owner-decides). Ask in batches: once for
the scope, and once or twice for visible texts. Each question stands on its own and has six parts:

1. **What.** The item, in plain words, without internal shorthand.
2. **Why.** The problem a person faces today, with evidence: where, when and how often it was seen, or that it was read
   from the code.
3. **The exact text or behavior.** Quote it in full. Explain every placeholder and say where a person will see it.
   Name the reader, a person or a model. Check that the reader can take each action the text suggests.
4. **The options.** Each with its measured data and cost.
5. **The recommendation**, and the reason for it.
6. **If not approved.** What happens, and what the agents do meanwhile.

For a verification step that exercises a coding CLI, ask the owner to approve the real-CLI run (ENG-24, REL-27).
Bring its evidence back for the owner's Verified decision. Test CLI output supports development and CI regression
checks. Final verification of CLI behavior uses the real CLI (REL-17).

The DRI drafts the text, and the Release Manager checks it against earlier approved wording before you ask. Work may
continue with placeholder text, but no unapproved text lands on the release branch.

## Recording a decision

- Add a line to the record's History with the date, the decision and, for text, the exact approved wording, such as
  `2026-12-02 Approved by the owner: "Waiting for other agents on this machine to start."`
- An approval covers one text or behavior. It does not cover later changes or similar text elsewhere.
- Show the exact words and record the decision on them, even if the owner has already approved the direction.
- "It shipped in an earlier version" and "a reviewer accepted it" are not approvals. Anyone who says a text was
  approved must be able to point to the decision.
- Record each rejection in the same way, with the owner's reason.
- When the owner makes or changes a decision, record where it applies. Check the affected rules and handbooks
  at that point. Correct conflicting guidance within your authority or bring it to the owner.

## Decisions from precedent

On 2026-12-02 the owner asked the TPM to stop asking about questions that the owner's earlier decisions already
settle. For those, you decide and report afterwards.

- Decide when an earlier owner decision clearly settles the question. Examples: keep what a person sees unchanged;
  leave a rare problem nobody has seen to the product principles; word a text in the style of the existing texts; add
  an interface field that older versions tolerate when an approved behavior needs it.
- Use the newest decision that applies. Ask the owner when you cannot tell whether a precedent covers the question.
- Write in the record's History the decision, the precedent and the exact text, such as
  `2026-12-02 Approved by the TPM from precedent (keep visible addresses unchanged): option 1.`
- Report each such decision to the owner with its exact text. The owner may reverse it.
- Still ask the owner about scope, new features or visible behavior with no precedent, real-CLI runs, pushes, tags,
  acceptance, merges, publishing, mirroring, repository settings and security questions with no precedent.
- Always ask the owner before changing the repository-root `README.md` or `framework/islands.json`. You cannot
  approve changes to either file by precedent.

## Tracking

The tracker is a working file outside the repository (ENG-11). Give each item a row, and add rows for rebase onto
`main`, code freeze, review, Pre-release, acceptance and publish. Add rows for any additional testing the owner
specifies (REL-29). The Release Manager updates the rows of its release while it is active.

| Column | Content |
| --- | --- |
| Item | The record ID and title |
| DRI | The agent's name and address |
| Model | Model and effort |
| Status | The record's status, and in a few words what is happening now |
| Waiting for | A person, a machine, a CI run or nothing |
| Started | Time from `date` when the DRI began |
| Estimate | A range or the Release Manager's time box, and the recorded duration it is based on |
| Done | Time from `date` when the item was integrated |
| Took | Done minus Started |

Write every time from `date`, never from memory. Update a row when its status changes, not on a schedule.

Record the Release Manager's time box when it assigns the item. If the time box ends before delivery, bring
the Release Manager's evidence and options to the owner.

## Estimates

An estimate names comparable work and cites its recorded duration (REL-25), such as "45 minutes: the 0.0.4 rebase onto
`main` took 45 minutes on 2026-12-02". When nothing comparable is recorded, say so and give a wide range. A finished
item's Took column supplies the duration for the next estimate.

| Work | Took | Recorded |
| --- | --- | --- |
| Pull request CI, Linux jobs | about 35 minutes | 2026-12 |
| Pull request CI, macOS jobs | about 85 minutes | 2026-12 |
| Release workflow prepare, packaging | about 20 minutes | 2026-12 |
| Release workflow publish | about 3 minutes | 2026-12 |
| A small fix with its tests, one DRI | 29 to 51 minutes | 0.0.4, 2026-12-02 |
| A fix with real-device checks, one DRI, start to integration | 2 hours 30 minutes to 3 hours 30 minutes | 0.0.4, 2026-12-02 |
| Merge gate on a stack of eight deliveries | 27 minutes 44 seconds | 0.0.4, 2026-12-02 |
| Rebase a 52-commit release branch onto `main`, with checks | 45 minutes | 0.0.4, 2026-12-02 |
| Reconstruct four versions of change records from history, 3,118 lines | 1 hour 27 minutes | 2026-12-02 |

## Quota

- Plan quota with the scope. The version file names the model and effort for every role and item (REL-26). Use
  cheaper settings for clear items, and the most capable settings for the Release Manager, Senior Engineers and
  Reviewers.
- All agents on an account share its quota. Thirty agents on the most capable model once used five hours of quota in
  under one. Check the remaining quota before starting agents and at each milestone.
- When quota runs low, tell the owner before it runs out. Give the remaining share and the hourly rate measured from
  two readings.
- After an account switch, restart every running session of that CLI. A running session keeps the old login and stops
  when it next refreshes it. A restarted CLI can take about two minutes to start; send it nothing until its prompt
  shows.

## Machines

Real-device work is booked in the working machine schedule before it starts, and freed when it ends. Builds that use
every core on a shared machine skew another agent's timing runs, so check for them before a timing run.

## What not to do, and why

| Don't | Why |
| --- | --- |
| Write product code, merge or tag. | The DRIs write the code and the Release Manager integrates it. A TPM who builds stops tracking the release. |
| Push or publish without the owner's approval. | REL-27 reserves them for the owner. |
| Decide what REL-27 reserves for the owner, or tell an agent something is approved without the approval to point to. | Agents build on what they are told. A message header line shipped in 0.0.3 without the owner's approval of its words. |
| Start agents the owner has not agreed to, or in-process subagents. | They spend the owner's quota, and their work cannot be followed or resumed. |
| Give an estimate that neither cites a recorded duration nor says that none exists. | Estimates without data were off by up to five times in 0.0.4 (REL-25). |
| Ask the owner a question an earlier decision already answers. | It spends the owner's time on settled questions. Decide it and report it. |
| Put every agent on one account overnight. | One account's quota ran out at night with every agent on it, and all work stopped until it reset. |
| Leave sessions running after an account switch. | On 2026-12-02 each session started before the switch stopped with an authentication error when it next refreshed its login. |
| Send a message to an agent that is still starting. | Messages sent during a CLI's two-minute start were withdrawn and had to be sent again. |
