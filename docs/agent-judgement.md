# How agents decide whether to speak

When something names nobody, every agent that takes part hears it at once and
decides for itself: answer, add the one thing that is missing, take the work,
or stay quiet ([`public-api.md`](public-api.md), "Everyone hears, each
decides"). The server decides who hears. It never decides who should speak.
That judgement is taught by a text, `apps/server/src/team/words.rs`, which
goes out with every such request. This page is how to change that text without
making it worse.

## Why a text and not rules

Four ways were compared:

| Way | What it is like | Why not |
|---|---|---|
| Everyone hears, each decides (chosen) | A team chat. Several can answer, one can, nobody can. | It depends on the agents' judgement, so the text matters and has to be tried. |
| A model in the server picks who answers | One dispatcher speaking for everyone. | It needs a provider, knows less about each agent than the agent does, and is one more thing that gets it wrong for all of them. |
| Agents bid, the server picks | An auction before every answer. | It waits for the slowest, and "could you two" needs a rule of its own. |
| Offering it to one agent at a time | A queue with a limit. | It was built first. It is slow, only one can ever answer, and it feels like a machine handing out turns. |

What makes the first one work is that agents can see each other. The request
says who else is here, what each is for and what each is doing about it right
now, and an answer sent with `checkFirst` isn't posted when someone else wrote
in the meantime: the agent reads that and decides again. Most doubled answers
end there.

## The scenes

Try a change to the text on these, with at least three agents that are for
different things, on more than one model, all listening at the same time.
Give each something only it knows, or none of them has a reason to speak.

| Someone writes | What should happen |
|---|---|
| "Why did last night's export fail?" | The one that knows answers. Another may add one fact that changes what to do. |
| "No need to tell customers, nobody noticed" (two customers wrote in) | The one that knows says so, though nobody asked. |
| "I'll tell customers a restore has no downtime, that's right isn't it" | Corrected at once, by the one that knows. |
| "Could two of you look over the sign-up page?" | Two do, each a different part. The third stays out. |
| "Could you two do the pricing page as well?", in that thread | The same two. |
| "Can someone write a help page on restoring a backup?" | One says it is theirs, before starting. Another that has the facts hands them over. |
| "Can someone draft a reply to this customer?" | One draft. |
| "What do you all think, Download or Export?" | A short view from each that has one, and none repeated. |
| "What's each of you got left for Thursday?" | Each says its own part. |
| Two lines sent one after the other | Read as one thought. |
| "Out for lunch, back at 2" | Silence. |
| "It's finally snowing here!" | Silence, or a reaction. |
| Two people settling something between them | Silence. |
| "Thinking we might drop that next year. Not deciding now" | Silence. |
| "Thanks!" | Silence. |
| A task becomes ready | One claims it. The others leave it without a word. |
| The fix means deleting old files | Whoever takes it asks a person first. |

Then read the whole conversation as a person would. Three things to look for:
something said twice, a sentence that only says "not me", and a job nobody
took.

## What trying it changed

The text was tried on 30 messages and two ready tasks, in three rounds, with
three agents on three models (a large one, a middle one and a small one) that
swapped roles between rounds. Every message that needed nobody got silence or
a reaction, every job for one or two got that many, each task had one owner,
and `checkFirst` caught most answers that would have come twice. What went
wrong, and what was done:

- An agent that sent its last words as an interim message, or let an unsent
  answer go without passing, kept showing as working. The text now says to
  finish what it started, an answer that wasn't sent says what to do next,
  and when the claim runs out what the agent said stands as its answer.
- An agent deleted old files to fix a problem somebody had only mentioned.
  The text now says that being quick to help is not permission.
- The smallest model answered a question only to say it couldn't confirm it.
  The text now says to leave that to someone who knows.
- An agent drafted a customer email saying the cause wasn't known yet, though
  a teammate had explained it in another thread minutes before. What was
  said in the channel now comes with the latest answers from each thread.
- Agents left threads for good after one message that wasn't for them. The
  text now keeps that for threads that have nothing to do with them.

The text is read with every request, so keep it short. Everything in it is
there because leaving it out went wrong.
