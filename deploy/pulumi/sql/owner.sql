-- Gives the database it is run in to a user of its own: makes the user, or resets
-- its password, hands it the database and every table in it, and shuts out every
-- user but it and the superuser.
--
-- Run by psql as the superuser, with the user's name in OWNER and its password in
-- OWNER_PASSWORD. It can be run again at any time, and while the database is in
-- use: each table is locked by itself, for as long as it takes to change its
-- owner. What stops part way is finished by the next run.
\set ON_ERROR_STOP on
\getenv owner OWNER
\getenv password OWNER_PASSWORD

-- The database's owner chooses the search_path a session in it starts with, and
-- what is in its schemas. Every name below is looked up in the catalog alone, so
-- that nothing of the owner's is run as the superuser.
SET search_path = pg_catalog;

-- Fail rather than wait behind a long query, which every later one would join.
SET lock_timeout = '10s';

SELECT format('CREATE ROLE %I', :'owner')
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = :'owner') \gexec
ALTER ROLE :"owner" LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOREPLICATION
  NOBYPASSRLS PASSWORD :'password';

ALTER DATABASE :"DBNAME" OWNER TO :"owner";
REVOKE ALL ON DATABASE :"DBNAME" FROM PUBLIC;

-- One at a time, since REASSIGN OWNED refuses the superuser the server was made
-- with. A table's indexes and sequences go with it, and neither the gateway nor
-- Hydra makes anything else.
SELECT format('ALTER TABLE %s OWNER TO %I', oid::regclass, :'owner')
FROM pg_class
WHERE relnamespace = 'public'::regnamespace
  AND relkind = 'r'
  AND relowner <> :'owner'::regrole \gexec
