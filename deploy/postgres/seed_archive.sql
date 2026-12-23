-- Run once as a schema owner, not as the worker. Provision the login separately.
BEGIN;
CREATE SCHEMA permeant;
CREATE TABLE permeant.reports (
    service text NOT NULL,
    request text NOT NULL,
    payload text NOT NULL,
    PRIMARY KEY (service, request)
);
CREATE TABLE permeant.totals (
    service text PRIMARY KEY,
    jobs bigint NOT NULL CHECK (jobs > 0)
);
GRANT USAGE ON SCHEMA permeant TO permeant_worker;
GRANT SELECT, INSERT ON permeant.reports TO permeant_worker;
GRANT SELECT, INSERT, UPDATE (jobs) ON permeant.totals TO permeant_worker;
COMMIT;
