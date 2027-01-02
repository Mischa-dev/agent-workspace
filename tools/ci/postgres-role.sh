#!/usr/bin/env bash
# GitHub CI: prepares the job's throwaway PostgreSQL service.
#
# The service's own role is a superuser, and row rules never bind a
# superuser: the checks connect as a plain role instead, as the server does,
# so the tests prove every query keeps to its workspace (H1.63).
#
# Nothing in it has to survive a crash, so it skips flushing to disk. Every
# test copies a migrated template database, and with fsync on each copy
# waited on the runner's disk. The tests see the same SQL either way.
#
# Nor does it compile queries (jit): the server turns that off in every scoped
# transaction (db.rs), but the tests' own heavy queries ran without it off,
# and PostgreSQL compiled them again on every call. The isolation sweep over
# every tool took seven minutes that way and takes one without.
set -euo pipefail

superuser="postgres://aw_ci:aw_ci@127.0.0.1:5432/postgres"
psql -d "${superuser}" -v ON_ERROR_STOP=1 \
  -c "CREATE ROLE aw_app LOGIN PASSWORD 'aw_app' CREATEDB NOSUPERUSER NOBYPASSRLS" \
  -c "GRANT pg_signal_backend TO aw_app" \
  -c "ALTER SYSTEM SET fsync = off" \
  -c "ALTER SYSTEM SET synchronous_commit = off" \
  -c "ALTER SYSTEM SET full_page_writes = off" \
  -c "ALTER SYSTEM SET jit = off" \
  -c "SELECT pg_reload_conf()"
# Search's text match is marked leakproof by the administrator on a real
# host (deploy/redhat/app-role.sql), so its indexes work under row rules.
# Every test database is made from template1: mark it there.
psql -d "${superuser%/postgres}/template1" -v ON_ERROR_STOP=1 \
  -c "ALTER FUNCTION pg_catalog.ts_match_vq(tsvector, tsquery) LEAKPROOF"
psql -d "${superuser}" -Atc "SELECT name || '=' || setting FROM pg_settings WHERE name IN ('fsync', 'synchronous_commit', 'full_page_writes', 'jit')"
