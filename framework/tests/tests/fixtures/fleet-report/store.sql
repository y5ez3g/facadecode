-- A fleet run recorded by FW-256 and scrubbed: the agents and messages columns the fleet
-- report reads, for the driver and the run's agents.
CREATE TABLE agents (agent_id TEXT PRIMARY KEY, name TEXT, created_at TEXT, exit_at TEXT, exit_reason TEXT);
CREATE TABLE messages (number INTEGER PRIMARY KEY, "from" TEXT, "to" TEXT, text TEXT, reply_to INTEGER, at TEXT, status TEXT, reason TEXT);
INSERT INTO agents VALUES ('a23', 'driver-mac-probe-n', '2026-12-05T06:14:19.864Z', '2026-12-05T06:16:53.324Z', NULL);
INSERT INTO agents VALUES ('a24', 'mac-probe-n-claude', '2026-12-05T06:14:25.523Z', '2026-12-05T06:16:25.694Z', NULL);
INSERT INTO agents VALUES ('a25', 'mac-probe-n-codex', '2026-12-05T06:14:28.343Z', '2026-12-05T06:16:27.508Z', NULL);
INSERT INTO agents VALUES ('a26', 'mac-probe-n-agy', '2026-12-05T06:14:31.379Z', '2026-12-05T06:16:29.706Z', NULL);
INSERT INTO agents VALUES ('a27', 'mac-probe-n-muse', '2026-12-05T06:14:36.268Z', '2026-12-05T06:16:32.299Z', NULL);
INSERT INTO agents VALUES ('a28', 'mac-probe-n-opencode', '2026-12-05T06:14:41.712Z', '2026-12-05T06:16:34.178Z', NULL);
INSERT INTO agents VALUES ('a29', 'mac-probe-n-pi', '2026-12-05T06:14:44.609Z', '2026-12-05T06:16:36.333Z', NULL);
INSERT INTO agents VALUES ('a30', 'mac-probe-n-devin', '2026-12-05T06:14:47.172Z', '2026-12-05T06:16:38.104Z', NULL);
INSERT INTO agents VALUES ('a31', 'mac-probe-n-grok', '2026-12-05T06:14:49.806Z', '2026-12-05T06:16:41.204Z', NULL);
INSERT INTO agents VALUES ('a32', 'mac-probe-n-kiro-cli', '2026-12-05T06:14:52.809Z', '2026-12-05T06:16:42.365Z', NULL);
INSERT INTO agents VALUES ('a33', 'mac-probe-n-omp', '2026-12-05T06:14:55.325Z', '2026-12-05T06:16:44.879Z', NULL);
INSERT INTO agents VALUES ('a34', 'mac-probe-n-copilot', '2026-12-05T06:14:58.186Z', '2026-12-05T06:16:45.498Z', NULL);
INSERT INTO messages VALUES (72, 'a23', 'a24', 'Stand by. Don''t run any commands and don''t reply to this message. Just wait for my next message.', NULL, '2026-12-05T06:14:25.523Z', 'success', NULL);
INSERT INTO messages VALUES (75, 'facade', 'a23', 'mac-probe-n-codex (a25) has started.
Your prompt m74 could not be delivered. Nothing was entered in the terminal.
a25''s input was not recognized as empty until the deadline.', NULL, '2026-12-05T06:14:58.925Z', 'success', NULL);
INSERT INTO messages VALUES (76, 'a23', 'a26', 'Stand by. Don''t run any commands and don''t reply to this message. Just wait for my next message.', NULL, '2026-12-05T06:14:31.379Z', 'success', NULL);
INSERT INTO messages VALUES (78, 'a23', 'a27', 'Stand by. Don''t run any commands and don''t reply to this message. Just wait for my next message.', NULL, '2026-12-05T06:14:36.268Z', 'success', NULL);
INSERT INTO messages VALUES (80, 'a23', 'a28', 'Stand by. Don''t run any commands and don''t reply to this message. Just wait for my next message.', NULL, '2026-12-05T06:14:41.712Z', 'success', NULL);
INSERT INTO messages VALUES (82, 'a23', 'a29', 'Stand by. Don''t run any commands and don''t reply to this message. Just wait for my next message.', NULL, '2026-12-05T06:14:44.609Z', 'success', NULL);
INSERT INTO messages VALUES (84, 'a23', 'a30', 'Stand by. Don''t run any commands and don''t reply to this message. Just wait for my next message.', NULL, '2026-12-05T06:14:47.172Z', 'success', NULL);
INSERT INTO messages VALUES (86, 'a23', 'a31', 'Stand by. Don''t run any commands and don''t reply to this message. Just wait for my next message.', NULL, '2026-12-05T06:14:49.806Z', 'success', NULL);
INSERT INTO messages VALUES (88, 'a23', 'a32', 'Stand by. Don''t run any commands and don''t reply to this message. Just wait for my next message.', NULL, '2026-12-05T06:14:52.809Z', 'success', NULL);
INSERT INTO messages VALUES (90, 'a23', 'a33', 'Stand by. Don''t run any commands and don''t reply to this message. Just wait for my next message.', NULL, '2026-12-05T06:14:55.325Z', 'success', NULL);
INSERT INTO messages VALUES (92, 'a23', 'a34', 'Stand by. Don''t run any commands and don''t reply to this message. Just wait for my next message.', NULL, '2026-12-05T06:14:58.186Z', 'success', NULL);
INSERT INTO messages VALUES (94, 'a23', 'a24', 'What is 1+1?', NULL, '2026-12-05T06:15:00.628Z', 'success', NULL);
INSERT INTO messages VALUES (95, 'a24', 'a23', '1+1 = 2', 94, '2026-12-05T06:15:02.761Z', 'success', NULL);
INSERT INTO messages VALUES (97, 'a23', 'a26', 'What is 1+1?', NULL, '2026-12-05T06:15:05.253Z', 'success', NULL);
INSERT INTO messages VALUES (98, 'a23', 'a27', 'What is 1+1?', NULL, '2026-12-05T06:15:07.453Z', 'success', NULL);
INSERT INTO messages VALUES (99, 'a26', 'a23', '2', 97, '2026-12-05T06:15:08.203Z', 'success', NULL);
INSERT INTO messages VALUES (100, 'a23', 'a28', 'What is 1+1?', NULL, '2026-12-05T06:15:09.781Z', 'success', NULL);
INSERT INTO messages VALUES (101, 'a28', 'a23', '2', 100, '2026-12-05T06:15:11.788Z', 'success', NULL);
INSERT INTO messages VALUES (102, 'a23', 'a29', 'What is 1+1?', NULL, '2026-12-05T06:15:12.611Z', 'success', NULL);
INSERT INTO messages VALUES (103, 'a23', 'a30', 'What is 1+1?', NULL, '2026-12-05T06:15:14.699Z', 'success', NULL);
INSERT INTO messages VALUES (104, 'a29', 'a23', '2', 102, '2026-12-05T06:15:16.127Z', 'success', NULL);
INSERT INTO messages VALUES (105, 'a23', 'a31', 'What is 1+1?', NULL, '2026-12-05T06:15:16.856Z', 'success', NULL);
INSERT INTO messages VALUES (106, 'a30', 'a23', '2', 103, '2026-12-05T06:15:18.218Z', 'success', NULL);
INSERT INTO messages VALUES (107, 'a23', 'a32', 'What is 1+1?', NULL, '2026-12-05T06:15:19.013Z', 'success', NULL);
INSERT INTO messages VALUES (108, 'a23', 'a33', 'What is 1+1?', NULL, '2026-12-05T06:15:21.198Z', 'success', NULL);
INSERT INTO messages VALUES (109, 'a23', 'a34', 'What is 1+1?', NULL, '2026-12-05T06:15:24.896Z', 'success', NULL);
INSERT INTO messages VALUES (110, 'a31', 'a23', '2', 105, '2026-12-05T06:15:31.519Z', 'success', NULL);
INSERT INTO messages VALUES (111, 'facade', 'a23', 'Message m96@mac to a25@mac failed.
Delivery failed because a25@mac''s input was not recognized as empty until the deadline. No message text was entered. The submission key was not pressed. Facade withdrew the message. Check the recipient''s terminal before resending.', NULL, '2026-12-05T06:15:32.750Z', 'success', NULL);
INSERT INTO messages VALUES (112, 'facade', 'a23', 'mac-probe-n-kiro-cli (a32@mac) is in Error.
It has been in Error for 30 seconds. Use `read_screen` to decide what to do next.', NULL, '2026-12-05T06:15:49.735Z', 'success', NULL);
INSERT INTO messages VALUES (113, 'facade', 'a23', 'mac-probe-n-copilot (a34@mac) is in Error.
It has been in Error for 30 seconds. Use `read_screen` to decide what to do next.', NULL, '2026-12-05T06:15:56.291Z', 'success', NULL);
INSERT INTO messages VALUES (114, 'command_line', 'a23', 'Time is up: go on to step 4. muse (a27) and omp (a33) answered on their own screens. Type the draft into every agent that is not in Error: a24, a25, a26, a27, a28, a29, a30, a31, a33. Leave out kiro-cli (a32) and copilot (a34). Then do steps 5 and 6.', NULL, '2026-12-05T06:16:10.152Z', 'success', NULL);
