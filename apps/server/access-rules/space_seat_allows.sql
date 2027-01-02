-- The access rule `space_seat_allows` as the migrations leave it. The test
-- `access_rules_on_file` wrote this file and fails when it and the
-- database differ: change the function in a migration, then write
-- the files again (`apps/server/access-rules/README.md`).

CREATE OR REPLACE FUNCTION space_seat_allows(account uuid, space uuid, permission text)
RETURNS boolean
LANGUAGE plpgsql STABLE
AS $function$#variable_conflict use_column
BEGIN
    RETURN (
    SELECT EXISTS (
        SELECT 1
        FROM project_memberships seat
        WHERE seat.project_id = space
          AND seat.actor_id = account
          AND seat.enabled
          AND (role_allows(seat.role, seat.role_id, permission)
               OR (seat.role <> 'worker'
                   AND permission = ANY (space_group_permissions(account, space))))
    )
    );
END$function$;
