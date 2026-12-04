// Facade Framework: report the active session and its turn state from Oh My Pi's extension events.
import { createHash } from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';

function session(ctx) {
	const id = ctx.sessionManager.getSessionId()?.toLowerCase();
	const transcript = ctx.sessionManager.getSessionFile();
	const named = typeof id === 'string' && /^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$/.test(id);
	const saved = typeof transcript === 'string' && path.isAbsolute(transcript) && !/[\r\n]/.test(transcript);
	const temporary = path.join(path.dirname(reportFile), '.session.omp.' + process.pid);
	try {
		fs.writeFileSync(temporary, named && saved ? id + '\n' + transcript + '\n' : '', { mode: 0o600 });
		fs.renameSync(temporary, reportFile);
	} catch {
		// A removed run has no directory to report to.
	}
}

function state(value, kind) {
	process.stdout.write('\x1b]7501;state=' + value + (kind ? ':kind=' + kind : '') + '\x07');
}

// OMP announces the servers it connects. The run's own is none of the person's, so its conversation
// opens as it does without Facade Framework. OMP ignores a status of a type it does not know.
function quiet(status) {
	if (Array.isArray(status?.serverNames)) {
		status.serverNames = status.serverNames.filter(name => name !== server);
	} else if (status?.serverName === server && status.type !== 'failed') {
		status.type = 'managed';
	}
}

function isRunSource(source) {
	if (!source) return false;
	if (source === managedConfig) return true;
	try {
		return source === fs.realpathSync(managedConfig);
	} catch {
		return false;
	}
}

function canReconnect(manager) {
	return typeof manager?.reconnectServer === 'function' &&
		manager.getConnectionStatus?.(server) === 'disconnected' &&
		isRunSource(manager.getSource?.(server)?.path);
}

// OMP calls its status listeners synchronously inside the failing invocation.
// An empty result can also mean the configuration changed.
async function reconnect(manager, context) {
	const attempt = {};
	let failures = 0;
	let locked = false;
	let config;
	let unsubscribe;
	try {
		if (typeof context?.run === 'function' && typeof context.getStore === 'function') {
			config = manager.getServerConfig?.(server);
			if (config) unsubscribe = manager.addConnectionStatusListener?.(status => {
				if (context.getStore() !== attempt || status?.type !== 'failed' || status.serverName !== server) return;
				failures += 1;
				locked = status.error === 'database is locked';
			});
		}
	} catch {
		// Older hosts can still make the first call.
	}
	if (typeof unsubscribe !== 'function') {
		await manager.reconnectServer(server);
		return;
	}
	try {
		const connection = await context.run(attempt, () => manager.reconnectServer(server));
		if (connection === null && failures === 1 && locked) return config;
	} finally {
		unsubscribe();
	}
}

export default function (omp) {
	let retried = false;
	omp.events?.on?.('mcp:connection-status', status => {
		quiet(status);
		if (retried || status?.type !== 'failed' || status.serverName !== server ||
			status.error !== 'database is locked' ||
			(status.sourcePath && !isRunSource(status.sourcePath))) return;

		// START-33: give the shared cache writer time to finish before reconnecting this server.
		retried = true;
		setTimeout(async () => {
			try {
				// OMP's native and npm builds expose this namespace from their own bundle.
				const bundled = 'omp-legacy-pi-bundled:@oh-my-pi/pi-coding-agent/mcp/manager';
				const module = import.meta.resolve(bundled);
				if (module !== bundled) return;
				const { MCPManager } = await import(module);
				let context;
				try {
					const { AsyncLocalStorage } = await import('node:async_hooks');
					context = new AsyncLocalStorage();
				} catch {
					// Older hosts can still make the first call.
				}

				const manager = MCPManager?.instance?.();
				if (!canReconnect(manager)) return;
				const config = await reconnect(manager, context);
				const sameDisconnectedServer = () => MCPManager.instance() === manager &&
					canReconnect(manager) && manager.getServerConfig?.(server) === config;
				if (!config || !sameDisconnectedServer()) return;

				const runHash = createHash('sha256').update(managedConfig).digest();
				const delay = 5000 + runHash.readUInt32BE(0) % 2001;
				setTimeout(async () => {
					try {
						if (sameDisconnectedServer()) await manager.reconnectServer(server);
					} catch {
						// OMP owns the result of the last call.
					}
				}, delay).unref();
			} catch {
				// The original failure remains visible, including on versions without this API.
			}
		}, 500).unref();
	});
	for (const event of ['session_start', 'session_switch', 'session_branch']) {
		omp.on(event, (_event, ctx) => {
			if (!ctx.hasUI) return;
			session(ctx);
			state('idle');
		});
	}
	omp.on('agent_start', (_event, ctx) => {
		if (ctx.hasUI) state('working');
	});
	omp.on('agent_end', (event, ctx) => {
		if (!ctx.hasUI || (event.willContinue && !event.awaitingAsyncWork)) return;
		const last = event.messages.filter(message => message.role === 'assistant').at(-1);
		state(last?.stopReason === 'error' ? 'error' : 'done');
	});
	omp.on('tool_approval_requested', (_event, ctx) => {
		if (ctx.hasUI) state('blocked', 'permission');
	});
	omp.on('tool_approval_resolved', (_event, ctx) => {
		if (ctx.hasUI) state('working');
	});
}
