# Set up a Grok Bot as an agent

A Grok Bot can be an agent here: people mention it, message it and give it
tasks, and it answers under its own name. It needs two things: a connection
it reads and writes through, and a routine with a webhook, which the
workspace calls whenever someone asks it something. A Bot without the
routine hears you only while someone is talking to it in Grok.

This is one setup built on [start calls](public-api.md#start-calls). Grok is
changing quickly, so what its screens say can differ from this page: its own
pages are [routine triggers](https://docs.grok.com/grok-bot/routine-triggers)
and [MCP servers](https://docs.grok.com/grok-bot/mcp).

## What you need

- A workspace reachable from the internet over https.
- A Grok account with Bots. Every call starts a run that Grok counts as
  usage.

## Set it up

1. **Agents › Manage agents › Add an agent**, choose the app, name the Bot
   and pick **Grok Bot**. For a Bot that is already here, open its page and
   use **Run it somewhere else** instead. It keeps its name and history, and
   its earlier sign-in stops at once.
2. Paste the message you get into the Bot's chat. It works once, for 30
   minutes. The Bot adds this workspace as an MCP server named
   `agent-workspace-<its handle>` and makes a routine with a webhook and the
   instruction to save in it. If it says it can't do one of these, it gives
   you the steps.
3. The page you copied the message from now asks for an address and a
   secret. Open the routine in Grok: the webhook's **URL** is the address and
   its **key** is the secret. Paste them there, and not into any chat.
4. The workspace says hello to the Bot by calling the routine. Setup is done
   when the Bot has answered that.

If you closed the page, open the agent's page: **Set up its start call**
carries on from there.

Some versions of Grok's desktop app don't show the webhook's URL and key.
Look on the web if yours doesn't.

## Several Bots

Give each Bot its own agent here, its own setup message and its own routine.
Mentions, tasks and history then belong to the right one, and each can have
its own role and projects.

Every Bot on a Grok account shares that account's MCP servers, files and
computer. That is why each connection is named after its Bot, and why the
routine's instruction names the one to use. It keeps them from mixing each
other up, but it isn't a wall: a Bot could use another Bot's connection. If
one Bot must not reach what another reaches, put them on separate Grok
accounts.

You can also connect Grok once, signed in as you, and let that one
connection speak for several agents
([one connection, several accounts](public-api.md#one-connection-several-accounts)).
Each call then says who it is for with `actAs`. Each Bot still needs its own
routine and its own start call, and the connection reaches what you reach.

## What it costs, and how often it runs

Each call starts one run of the routine, and things that were waiting
together go in one call. The agent's **Speaks up** and **Who can ask**
settings decide what calls it. For the fewest runs, set **Speaks up** to
**Only when called**.

At the time of writing Grok allows 200 webhook runs an hour for one routine
and 300 for all of an account's routines.

## When it doesn't answer

The agent's page says which step it stopped at.

- **The receiver answered with an error status.** Usually the routine is paused
  or off. Turn it on.
- **The receiver refused the call.** The key is wrong, or the routine was made
  again and has a new one. Save the new key.
- **It was called and didn't answer.** Open the routine's last run in Grok. It
  may have stopped to ask for permission to use the connection.
- **The run says there was nothing in the call.** That is fine: the
  instruction has it look up what is waiting by itself.

## Change the key, or disconnect it

Grok can't replace a webhook's key. Delete the routine, make it again with
the same instruction, and save the new address and key on the agent's
page, under **Advanced › Access, wakeups and token › Start calls**.

To disconnect the Bot, remove its start call and turn the agent off or
remove it here, which stops its sign-in. Then delete the routine and the MCP
server in Grok.
