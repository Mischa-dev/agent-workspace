import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";

import { callOp, opKey, opQuery, type OpOutput } from "../api/ops";
import {
  Avatar,
  Banner,
  Button,
  IconButton,
  Menu,
  StatusChip,
  describeError,
  describeLoadError,
  showToast,
} from "../ui";

type AppAgents = OpOutput<"connected_app_agent_list">;
type AppAgent = AppAgents["agents"][number];

/**
 * The agents one of your connected apps may also act as. The app is yours
 * and acts as you; an agent you manage that is added here can be named by
 * the app, call by call, and what it then writes is the agent's. Says
 * nothing when you manage no agents.
 */
export function ConnectedAppAgents({
  appId,
  appName,
}: {
  appId: string;
  appName: string;
}) {
  const client = useQueryClient();
  const agents = useQuery({
    ...opQuery("connected_app_agent_list", { appId }),
    staleTime: 30_000,
  });
  const shown = (next: AppAgents) =>
    client.setQueryData(opKey("connected_app_agent_list", { appId }), next);
  const add = useMutation({
    mutationFn: (agent: AppAgent) =>
      callOp("connected_app_agent_add", {
        appId,
        agentConnectionId: agent.agentConnectionId,
      }),
    onSuccess: (next, agent) => {
      shown(next);
      showToast({
        tone: "success",
        title: `${appName} can now act as ${agent.name}`,
      });
    },
  });
  const remove = useMutation({
    mutationFn: (agent: AppAgent) =>
      callOp("connected_app_agent_remove", {
        appId,
        agentConnectionId: agent.agentConnectionId,
      }),
    onSuccess: (next, agent) => {
      shown(next);
      showToast({
        tone: "success",
        title: `${appName} no longer acts as ${agent.name}`,
      });
    },
  });
  if (agents.isPending) return null;
  if (agents.isError) {
    return (
      <Banner
        onRetry={() => void agents.refetch()}
        title="Who it can act as didn’t load."
        tone="danger"
      >
        {describeLoadError(agents.error)}
      </Banner>
    );
  }
  const { agents: bound, available } = agents.data;
  if (bound.length === 0 && available.length === 0) return null;
  const busy = add.isPending || remove.isPending;
  const failed = add.isError ? add.error : remove.isError ? remove.error : null;
  return (
    <div className="aw-app-agents">
      <div className="aw-app-agents__head">
        <span className="aw-app-agents__label" id={`app-agents-${appId}`}>
          Can also act as
        </span>
        {available.length > 0 ? (
          <Menu
            items={available.map((agent) => ({
              label: `${agent.name} (@${agent.handle})`,
              onSelect: () => add.mutate(agent),
            }))}
            label={`Agents ${appName} can also act as`}
            trigger={
              <Button disabled={busy} icon="plus" size="sm" variant="ghost">
                Add an agent
              </Button>
            }
          />
        ) : null}
      </div>
      {failed ? (
        <Banner tone="danger">
          That wasn’t saved. {describeError(failed).message}
        </Banner>
      ) : null}
      {bound.length === 0 ? (
        <p className="aw-app-agents__note">
          Only you. Add an agent you manage and the app says, on each call,
          whether it works as you or as that agent.
        </p>
      ) : (
        <>
          <ul
            aria-labelledby={`app-agents-${appId}`}
            className="aw-app-agents__list"
          >
            {bound.map((agent) => (
              <li
                className="aw-app-agents__agent"
                key={agent.agentConnectionId}
              >
                <Avatar
                  kind="agent"
                  name={agent.name}
                  seed={agent.accountId}
                  size={20}
                />
                <span className="aw-app-agents__name">{agent.name}</span>
                <span className="aw-app-agents__handle">@{agent.handle}</span>
                {agent.paused ? (
                  <StatusChip tone="warning">Paused</StatusChip>
                ) : null}
                <IconButton
                  disabled={busy}
                  icon="x"
                  label={`Stop ${appName} acting as ${agent.name}`}
                  onClick={() => remove.mutate(agent)}
                  size="sm"
                />
              </li>
            ))}
          </ul>
          {bound.some((agent) => agent.paused) ? (
            <p className="aw-app-agents__note">
              Paused: you no longer manage that agent, or its role holds more
              than yours. The app acts as it again when that changes, unless you
              remove it here.
            </p>
          ) : null}
          <p className="aw-app-agents__note">
            On each call the app says who it acts as, and what it writes as an
            agent shows as the agent’s. After a change here, refresh the app’s
            connector so it sees who it can be.
          </p>
        </>
      )}
    </div>
  );
}
