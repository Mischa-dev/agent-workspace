-- A start call's receiver can answer a rate limit with when to call again
-- (Retry-After). The wait is kept on the connection, so nothing more is
-- sent to it, and no attempt is spent, until it is over: the events of one
-- call are not the only ones that would reach the same limit.
ALTER TABLE agent_connections
    ADD COLUMN push_wait_until TIMESTAMPTZ;
