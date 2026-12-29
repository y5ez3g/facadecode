-- A store Facade Framework 0.0.2 (tag framework/0.0.2) wrote: its Store::open, then one agent
-- record and its session through its insert and record_session. Dumped with sqlite3 .dump.
BEGIN TRANSACTION;
CREATE TABLE numbers (next INTEGER NOT NULL);
INSERT INTO numbers VALUES(1);
CREATE TABLE message_numbers (next INTEGER NOT NULL);
INSERT INTO message_numbers VALUES(1);
CREATE TABLE agents (
		agent_id TEXT PRIMARY KEY,
		name TEXT NOT NULL,
		cli TEXT NOT NULL,
		cwd TEXT NOT NULL,
		pid INTEGER NOT NULL,
		created_at TEXT NOT NULL,
		exit_code INTEGER,
		exit_signal TEXT,
		exit_at TEXT,
		exit_reason TEXT,
		rule TEXT,
		session TEXT,
		creator TEXT,
		creator_machine_id TEXT,
		start_machine_id TEXT NOT NULL,
		start_window_id TEXT,
		root TEXT NOT NULL,
		root_machine_id TEXT NOT NULL,
		yolo INTEGER NOT NULL,
		request_id TEXT,
		prompt INTEGER,
		result_message_id TEXT,
		result_message_machine_id TEXT,
		location_id TEXT NOT NULL,
		location_machine_id TEXT,
		location_window_id TEXT
	, started_at TEXT, run_auth_version INTEGER, run_auth_birth TEXT, run_credential_digest BLOB, creation_source TEXT, launch_options TEXT, launch_command TEXT, creator_stop TEXT);
INSERT INTO agents VALUES('a1','Pixel','claude','/work',42,'2026-11-09T17:22:05.123Z',NULL,NULL,NULL,NULL,'claude','86da4482-2bae-4a45-b193-a5664c19826a',NULL,NULL,'test-machine',NULL,'a1','test-machine',1,NULL,NULL,NULL,NULL,'loc-0c9a453fad615c83',NULL,NULL,'2026-11-09T17:22:05.123Z',3,NULL,NULL,NULL,NULL,NULL,NULL);
CREATE TABLE machine (
		singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
		machine_id TEXT NOT NULL,
		name TEXT NOT NULL
	);
INSERT INTO machine VALUES(1,'d6b4cc53-85d6-4006-81e3-3f561283280b','v7-fixture');
CREATE TABLE integration_files (
			cli TEXT NOT NULL,
			file TEXT NOT NULL,
			before BLOB,
			written BLOB NOT NULL,
			added_at TEXT NOT NULL,
			PRIMARY KEY (cli, file)
		);
CREATE TABLE saved_connections (
            machine_id TEXT PRIMARY KEY,
            ssh_destination TEXT NOT NULL,
            remote_home TEXT
        , ssh_args TEXT);
CREATE TABLE known_machines (
            machine_id TEXT PRIMARY KEY,
            name TEXT NOT NULL
        , last_seen TEXT);
CREATE TABLE messages (
			number INTEGER PRIMARY KEY,
			"from" TEXT NOT NULL,
			from_name TEXT,
			"to" TEXT NOT NULL,
			text TEXT NOT NULL,
			reply_to INTEGER,
			at TEXT NOT NULL,
			status TEXT NOT NULL,
			reason TEXT,
			text_written TEXT NOT NULL,
			enter_written INTEGER,
			deadline TEXT,
			delivered_via TEXT,
			delivered_at TEXT,
			paste INTEGER,
			from_window TEXT,
			call_id TEXT,
			result_owed INTEGER,
			result_owed_machine_id TEXT,
			result TEXT,
			request_id TEXT,
			request_window_id TEXT,
			human_windows TEXT,
			from_machine_id TEXT,
			reply_to_machine_id TEXT
		, private_receipt INTEGER NOT NULL DEFAULT 0, withdrawn INTEGER NOT NULL DEFAULT 0, command_line_reply INTEGER NOT NULL DEFAULT 0, notify_failure INTEGER NOT NULL DEFAULT 0, paste_header INTEGER, paste_draft BLOB);
CREATE TABLE windows (
			window_id TEXT PRIMARY KEY,
			label TEXT NOT NULL,
			environment TEXT NOT NULL,
			workspace TEXT,
			folders TEXT NOT NULL,
			branch_prefix TEXT,
			sequence INTEGER NOT NULL,
			instance TEXT NOT NULL
		);
CREATE TABLE guests (
			agent_id TEXT PRIMARY KEY,
			name TEXT NOT NULL,
			cli TEXT NOT NULL,
			session TEXT NOT NULL,
			cwd TEXT NOT NULL,
			created_at TEXT NOT NULL,
			heard_at TEXT NOT NULL
		, yolo INTEGER);
CREATE TABLE agent_windows (
            agent_id TEXT NOT NULL,
            machine_id TEXT NOT NULL,
            window_id TEXT NOT NULL,
            PRIMARY KEY (agent_id, machine_id, window_id)
        );
INSERT INTO agent_windows VALUES('a1','test-machine','terminal');
CREATE TABLE legacy_machines (machine_id TEXT PRIMARY KEY, name TEXT NOT NULL);
CREATE TABLE remembered_routes (machine_id TEXT PRIMARY KEY, route TEXT NOT NULL);
CREATE TABLE send_routes (
             sender TEXT NOT NULL,
             request_id TEXT NOT NULL,
             target TEXT NOT NULL,
             machine_id TEXT NOT NULL,
             agent_id TEXT NOT NULL,
             reply_message_id TEXT,
             reply_machine_id TEXT,
             at TEXT NOT NULL,
             PRIMARY KEY (sender, request_id, target)
         );
CREATE TABLE agent_removals (agent_id TEXT PRIMARY KEY, expired INTEGER NOT NULL);
CREATE INDEX messages_inbox ON messages ("to", number);
CREATE INDEX messages_undelivered ON messages ("to", number) WHERE status != 'success';
CREATE INDEX agent_windows_by_window ON agent_windows (machine_id, window_id);
CREATE INDEX messages_request ON messages
             ("from", from_machine_id, "to", request_id, at) WHERE request_id IS NOT NULL;
COMMIT;
PRAGMA user_version = 7;
