# When something is wrong with the server

The server checks itself every minute and keeps a list of what is wrong:
Settings › Workspace › Server, "Problems". A problem stays on the list from
when it is first seen until it is over, and leaves by itself.

It looks for:

- background work that failed for good, or keeps failing;
- live updates running late, or set aside after failing;
- an agent whose wake-up address keeps refusing;
- clean-up that can't keep up;
- a backup that failed, didn't run, can't be read or was never set up
  (`backups.md`);
- the disk under the data folder filling up, before uploads stop.

## Who is told

The accounts that run the server are told once for each problem, in their
inbox and on every phone or computer where they turned on push. They choose
where in Settings › Account › Notifications, "The server: problems and updates".
These are the accounts with the server role, and the sign-in names in
`AGENT_WORKSPACE_OPERATOR_LOGINS`.

"Who looks first" on the Server page picks an agent to ask before that (or,
through the API, any account that takes reply requests). It gets one
message, from the person who picked it, with what is wrong and what the
server said, and is asked for the likely cause. The operators are told when
it answers, or after 30 minutes when it doesn't. Being picked gives it the
right to read the list and no other: what an agent can do about a problem
depends on the tools it already has.

"Hide" keeps a known problem off the list until it is over. Agents and
scripts have the same three things: `server_problem_list`,
`server_problem_hide` and `server_first_look_set`.

## Updates of the app

The same people are told when a new version waits for their yes, and how it
went (`updates.md`).

## What it can't tell you

Nothing runs when the whole server is down, so it can't say so. Have
something on **another** machine ask for `/health/ready` on the public
address every few minutes and tell you when it doesn't answer 200: any
uptime checker does, hosted or your own. That also catches the network, the
proxy and the certificate, which the server can't see from inside.
