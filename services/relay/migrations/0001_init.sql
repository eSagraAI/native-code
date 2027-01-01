-- Registered Native Code host machines. The relay stores only the SHA-256
-- hash of each machine token; the raw token is returned once at registration.
CREATE TABLE IF NOT EXISTS machines (
    id uuid PRIMARY KEY,
    owner_sub text NOT NULL,
    name text NOT NULL,
    platform text NOT NULL,
    arch text NOT NULL,
    host_version text NOT NULL,
    public_key text NOT NULL,
    token_hash text NOT NULL UNIQUE,
    created_at timestamptz NOT NULL,
    last_seen_at timestamptz
);

CREATE INDEX IF NOT EXISTS machines_owner_sub_idx ON machines (owner_sub);
