-- The agents' store of a fleet run recorded by FW-256 and scrubbed: the agents on win-1, the
-- messages the driver on mac-1 sent them, and win-1's own machine row.
CREATE TABLE machine (machine_id TEXT, name TEXT);
CREATE TABLE agents (agent_id TEXT PRIMARY KEY, name TEXT, created_at TEXT, exit_at TEXT, exit_reason TEXT);
CREATE TABLE messages (number INTEGER PRIMARY KEY, "from" TEXT, "to" TEXT, text TEXT, reply_to INTEGER, at TEXT, status TEXT, reason TEXT, from_machine_id TEXT);
INSERT INTO machine VALUES ('22222222-2222-4222-8222-222222222222', 'win-1');
INSERT INTO agents VALUES ('a46', 'wnet-pi-001', '2026-12-05T10:46:29.229Z', '2026-12-05T10:54:15.803Z', NULL);
INSERT INTO agents VALUES ('a49', 'wnet-pi-004', '2026-12-05T10:46:32.035Z', '2026-12-05T10:54:16.745Z', NULL);
INSERT INTO agents VALUES ('a54', 'wnet-pi-009', '2026-12-05T10:46:36.701Z', '2026-12-05T10:54:18.247Z', NULL);
INSERT INTO agents VALUES ('a77', 'wnet-pi-032', '2026-12-05T10:47:03.453Z', '2026-12-05T10:54:25.899Z', NULL);
INSERT INTO messages VALUES (137, 'a77', 'a46', 'Stand by. Don''t run any commands or tools and don''t reply. Just wait for my next message.', NULL, '2026-12-05T10:46:29.229Z', 'success', NULL, '11111111-1111-4111-8111-111111111111');
INSERT INTO messages VALUES (140, 'a77', 'a49', 'Stand by. Don''t run any commands or tools and don''t reply. Just wait for my next message.', NULL, '2026-12-05T10:46:32.035Z', 'success', NULL, '11111111-1111-4111-8111-111111111111');
INSERT INTO messages VALUES (145, 'a77', 'a54', 'Stand by. Don''t run any commands or tools and don''t reply. Just wait for my next message.', NULL, '2026-12-05T10:46:36.701Z', 'success', NULL, '11111111-1111-4111-8111-111111111111');
INSERT INTO messages VALUES (168, 'a77', 'a77', 'Stand by. Don''t run any commands or tools and don''t reply. Just wait for my next message.', NULL, '2026-12-05T10:47:03.453Z', 'success', NULL, '11111111-1111-4111-8111-111111111111');
INSERT INTO messages VALUES (237, 'a77', 'a46', 'What is 1+1?', NULL, '2026-12-05T10:48:19.455Z', 'success', NULL, '11111111-1111-4111-8111-111111111111');
INSERT INTO messages VALUES (240, 'a77', 'a49', 'What is 1+1?', NULL, '2026-12-05T10:48:20.713Z', 'success', NULL, '11111111-1111-4111-8111-111111111111');
INSERT INTO messages VALUES (245, 'a77', 'a54', 'What is 1+1?', NULL, '2026-12-05T10:48:22.842Z', 'success', NULL, '11111111-1111-4111-8111-111111111111');
INSERT INTO messages VALUES (268, 'a77', 'a77', 'What is 1+1?', NULL, '2026-12-05T10:48:33.230Z', 'success', NULL, '11111111-1111-4111-8111-111111111111');
