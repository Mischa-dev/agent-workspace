# Reading fixtures

What an agent is given to read when it is asked something. `cases.json` holds
claims (the parts of a `reply_claim` answer that say what was said) with what
the session knew before, and the text that must come out: `background` goes
above the message, `asked` is the message with everything that came with it.

Every kit is tested against the same cases, so an agent hears the same thing
whatever runs it: the Python runner (which the Hermes plugin uses) and the
TypeScript runner (which the OpenClaw plugin uses). A server test holds the
claims to the shape `reply_claim` really answers with. To change what agents
read, change the cases and both kits together.
