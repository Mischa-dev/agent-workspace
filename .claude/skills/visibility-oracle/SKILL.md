---
name: visibility-oracle
description: Use when changing who can see what in Agent Workspace's database (conversation_visible_to and its helpers, space_readable_by, spaces_readable_by, subject_visible_to, page_visible_to, doc_open_to, doc_hidden, a row policy, or anything under apps/server/access-rules/), when changing crates/kernel/src/visibility.rs, or when the visibility oracle or access_rules_on_file fails.
---

# Check a change to who sees what against the model

Who sees a space, a conversation, a doc or a thing with comments is
decided in PostgreSQL: by the access functions a query joins and by the
row rules under them. A migration replaces such a function whole, and a
rewrite that drops a clause still compiles and passes every test that
doesn't happen to stand in the gap. Three things hold the rules still.

1. **The model.** `crates/kernel/src/visibility.rs` is the same rules as
   one pure function of the rows the SQL reads (`World`, with
   `reads_space`, `sees_conversation`, `sees_subject`, `doc_open` and
   `row_shown`). `crates/kernel/tests/visibility.rs` holds the model to
   the promises themselves on generated rows: nobody reads a DM they aren't
   in, a switched-off account sees nothing, a guest sees only where they
   were added.
2. **The oracle.** `apps/server/tests/integration/awd243_visibility_oracle.rs`
   makes two thousand worlds in a real database and fails when PostgreSQL
   and the model answer differently about any thing and any account.
3. **The rules on file.** `apps/server/access-rules/` has each access
   function as the migrations leave it, and a test fails when a file and
   the database differ, so a change to a rule shows in review as a diff of
   the rule.

## Changing a rule on purpose

1. Write the migration (the `add-migration` skill). Replace only the
   function you mean to change (AGENTS.md, rule 7), in the form its file
   has: a rule that holds a query is PL/pgSQL (`RETURN (<the query>)`), so
   that PostgreSQL keeps its plan instead of planning it on every call.
2. Change `crates/kernel/src/visibility.rs` to say the same thing, with a
   test in `visibility/tests.rs` for the new clause, then
   `cargo test -p agent-workspace-kernel visibility` and
   `tools/ci/mutants.sh --file crates/kernel/src/visibility.rs`.
3. Write the rule's file again and commit it:
   `ACCESS_RULES_WRITE=1 cargo test -p agent-workspace-server --test integration -- access_rules_on_file`
4. Run the oracle: `cargo test -p agent-workspace-server --test integration -- awd243_visibility_oracle`
   (needs `AGENT_WORKSPACE_DATABASE_URL`; a few minutes). For a quick look
   first, `VISIBILITY_ORACLE_WORLDS=20` runs twenty worlds per seed.
5. If the change reads rows the worlds don't have or never change (a new
   table, a new column), add them to the seed and a change kind to
   `Known::change` in `support/visibility_worlds.rs`, and list the kind in
   `CHANGES`. The oracle fails when a question stops being answered both
   yes and no, or a kind of change is never made.

## What a world is

A world is two seeded workspaces after some random changes, in a transaction
that is rolled back. The headers of `support/visibility_worlds.rs` and
`awd243_visibility_oracle.rs` say what is seeded and what is asked. A change
the schema refuses is skipped; one the app's own operations would never make
is kept, because the oracle is about what the rules do with any rows the
tables accept. Each question is asked with no scope set, then again from
inside the account's own scope.

The same seed and world number always give the same changes.

## Reading a failure

```
PostgreSQL and the model disagree in world 44 of seed 1.
After these changes to the seed's rows (the fewest that still disagree):
  INSERT INTO doc_places (...) VALUES ('…0f0000003c', 'folder', …, '…0f00000014', true) ON CONFLICT (thing_id) DO UPDATE SET parent_id = EXCLUDED.parent_id;
they answer differently:
  doc_hidden, doc …0f0000000b for account …0a00000003: PostgreSQL says no, the model says yes
  rows of project_pages shown, project_pages …0f0000000b for account …0a00000003: PostgreSQL says no, the model says yes
Replay it alone with VISIBILITY_ORACLE_WORLD=44 and this test's name.
```

The ids say what a row is: the fifth group starts with `000a` for an
account, `000b` a workspace, `000c` a role, `000d` a space, `000e` a
conversation, `000f` a thing (pages from 10, sheets 20, whiteboards 30, a
collection 40, records 50, folders 60), `0010` a row the world added and
`0011` a group of accounts; the rest is its number in the seed. For
"doc_hidden" the answer compared is whether the doc is open, so both read
the same way round.

Then decide which side is wrong. Both happen.

- **The database is wrong** when the model's answer is what the rule is
  meant to be. Fix it in a migration. One that makes the schema refuse the
  rows counts, as the one for doc trees with a loop does.
- **The model is wrong** when it leaves out a clause the SQL has for a
  reason. Add the clause and a test for it.
- **Neither is wrong, the comparison is** when the two differ only inside
  a scope, because a row the answer is read from isn't shown there: a
  memory page of a conversation in another workspace, a doc put under a
  restricted folder of another workspace. Inside a scope the model is
  asked about the world that scope shows (`shown` in `scoped`,
  `support/visibility_worlds.rs`). If a table's rows are shown
  differently than `shown` says, change it there and say why.

Never make a disagreement pass by taking the question out, by leaving the
kind of change out of the worlds, by skipping rows in the generator, or by
teaching the model something the rule isn't meant to say.

## What it doesn't cover

- Routes. It checks the functions and the row rules, not that every query
  uses them (rule 7's guard and the isolation sweeps do that).
- Writes: who may post, edit or manage. That is the permission catalogue
  and `decide`, which the kernel proves.
- `actor_can_access_project`, files, runs, notifications and search
  indexes. They are on file in `access-rules/` where the rules reach them,
  but the model doesn't answer for them yet.
- Time. A share that has run out is a row the worlds set, not a clock they
  move.
- Two transactions at once.
