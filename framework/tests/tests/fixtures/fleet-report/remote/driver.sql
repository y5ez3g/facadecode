-- The driver's store of the same run, on mac-1: the driver, the replies and notices it received
-- from or about the agents above, and mac-1's own machine row.
CREATE TABLE machine (machine_id TEXT, name TEXT);
CREATE TABLE agents (agent_id TEXT PRIMARY KEY, name TEXT, created_at TEXT, exit_at TEXT, exit_reason TEXT);
CREATE TABLE messages (number INTEGER PRIMARY KEY, "from" TEXT, "to" TEXT, text TEXT, reply_to INTEGER, at TEXT, status TEXT, reason TEXT, from_machine_id TEXT);
INSERT INTO machine VALUES ('11111111-1111-4111-8111-111111111111', 'mac-1');
INSERT INTO agents VALUES ('a77', 'driver-wnet-pi', '2026-12-05T10:46:24.135Z', '2026-12-05T10:55:46.933Z', NULL);
INSERT INTO messages VALUES (244, 'a46', 'a77', '2', 237, '2026-12-05T10:48:26.404Z', 'success', NULL, '22222222-2222-4222-8222-222222222222');
INSERT INTO messages VALUES (253, 'a54', 'a77', '1+1 = 2', 245, '2026-12-05T10:48:32.016Z', 'success', NULL, '22222222-2222-4222-8222-222222222222');
INSERT INTO messages VALUES (270, 'a77', 'a77', '1+1 = 2', 268, '2026-12-05T10:48:38.888Z', 'success', NULL, '22222222-2222-4222-8222-222222222222');
INSERT INTO messages VALUES (331, 'a54', 'a77', 'FYI: I handled a request from devin (a43@win-1) to start a pi agent and relay its reply. The pi agent (a146@win-1) replied "done", but devin has since ended, so the relay could not be delivered.', 245, '2026-12-05T10:49:04.237Z', 'success', NULL, '22222222-2222-4222-8222-222222222222');
