#!/bin/sh
# Runs once, when PostgreSQL initializes an empty data volume.
# Creates the server's login role (not a superuser) and its own database.
set -eu
psql -v ON_ERROR_STOP=1 --username "${POSTGRES_USER:-postgres}" --dbname postgres \
    --set=app_password="$(cat /run/secrets/rothcold-pg-app)" <<'SQL'
CREATE ROLE rothcold_host LOGIN PASSWORD :'app_password';
CREATE DATABASE rothcold OWNER rothcold_host;
SQL
