# minimal-host

The smallest host on the host protocol: a program the server hands runs
to, which starts an agent, reports what it does and stops it when asked.
This one has a single echo agent and keeps nothing on disk. It exists to
be read beside [writing a host](../../docs/hosts/writing-a-host.md) and to
run in the protocol's conformance tests.

```sh
AW_SERVER=http://localhost:3100 AW_ENROL_CODE=<one-time code> \
  cargo run -p agent-workspace-minimal-host
```

The one-time code comes from the workspace's host settings. Started again,
it needs a new code.
