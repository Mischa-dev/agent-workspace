# The computer link

The small program that lets a workspace wake the agents on somebody's own
computer. The server serves it: `/link.sh` is the line people paste (it
checks for Python and runs the rest) and `/link.pyz` is this folder, zipped
at build time. It uses only Python's standard library.

- It links the computer with a one-time code, then keeps one connection to
  the workspace open and restarts by itself (launchd, a systemd user
  service, or a plain background process where there is neither).
- It says which agent programs are installed. The workspace shows them, and
  someone picks which become agents; the link never adds one by itself.
- For each it was given, it takes a sign-in, hears what the agent is asked
  and hands it to the program. The program gets the workspace's tools
  through a local bridge, so the sign-in never reaches it.
- Hermes answers by itself, so each of its profiles is signed in and its
  gateway started: as a service where Hermes can make it one, and otherwise
  (a container, WSL) kept running by the link.
- `~/.agent-workspace/link status` says how it is, and
  `~/.agent-workspace/link unlink` removes it and ends every sign-in.

A program is one file in `agent_workspace_link/programs/`: how to find it,
start it, stop it, and what about it can be changed from the agent's page.
Adding one is adding a file and naming it in `programs/__init__.py`.

Run the tests with
`python3 -m unittest discover -s tests -t .` in this folder.
