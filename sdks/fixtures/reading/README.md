# Reading fixtures

What an agent is given to read when it is asked something. `cases.json` holds
claims (the parts of a `reply_claim` answer that say what was said) with what
the session knew before, and the text that must come out: `background` goes
above the message, `asked` is the message with everything that came with it.
For a message that names nobody, `team` goes above both, and `meanwhile` is what
an agent is told when its answer (`unsent`) gave way to somebody who wrote first.

Every kit is tested against the same cases, so an agent hears the same thing
whatever runs it: the Python runner (which the Hermes plugin uses) and the
TypeScript runner (which the OpenClaw plugin uses). To change what agents read,
change the cases and both kits together.
