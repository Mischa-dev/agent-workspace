# The access rules, as they stand

Who can see what is decided in PostgreSQL, by functions that migrations
replace whole. Each file here is one of those functions as the migrations
leave it today: read a rule here instead of hunting for its last
`CREATE OR REPLACE` under `migrations/`.

The files are written by a test, not by hand, and nothing runs them. The
test (`apps/server/tests/integration/awd243_access_rules_on_file.rs`) fails
when a file and a freshly migrated database differ. So a pull request that
changes a rule can't merge without the rule's file, and the review shows
the change as a diff of the whole function, next to the migration that
makes it.

Which functions are here: the ones queries ask by name
(`conversation_visible_to`, `space_readable_by`, `subject_visible_to`,
`doc_open_to` and the others the test lists), the ones a row policy calls,
and every function of ours any of those calls.

## After a migration changes one

```bash
ACCESS_RULES_WRITE=1 cargo test -p agent-workspace-server --test integration -- access_rules_on_file
```

Commit the files it changed, added or removed with the migration. Then run
the visibility oracle (the `visibility-oracle` skill): a rule changed on
purpose changes in the kernel's model too.
