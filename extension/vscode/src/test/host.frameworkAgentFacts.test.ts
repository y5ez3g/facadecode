/*---------------------------------------------------------------------------------------------
 *  Licensed under the MIT License. See LICENSE.txt in the project root for license information.
 *--------------------------------------------------------------------------------------------*/

import * as assert from 'assert';
import type { AgentInfo } from '../base/frameworkProtocol';
import { agentFacts } from '../host/framework/agentFacts';

const REFERENCE = { machine_id: '00000000-0000-4000-8000-000000000001', agent_id: 'a7' };
const RECORD: AgentInfo = {
	reference: REFERENCE, address: 'a7@here', type: 'managed', name: 'Fixture', cli: 'codex', args: [], cwd: '/work',
	process: 'running', state: 'idle', created_at: new Date(0).toISOString(), started_at: new Date(0).toISOString(),
	root: REFERENCE, yolo: true, tools_state: 'available', session: 'session-1', title: '✳ Fix the login'
};
const VIEW = { local: true, disconnected: false };

suite('Facade Framework agents: what the details name the session by (VIEW-33, DAPI-17)', () => {
	test('where the agents watch gives the editor the CLI\'s name for the session (Facade Framework 0.0.3), the facts keep it, trimmed, beside the title', () => {
		const facts = agentFacts({ ...RECORD, session_name: '  Login redirect loop  ' } as AgentInfo, VIEW);
		assert.deepStrictEqual([facts.sessionName, facts.title], ['Login redirect loop', '✳ Fix the login']);
	});

	test('where it gives none - Facade Framework 0.0.2 gives the editor none - or a blank one, the facts have no session name and keep the title', () => {
		const without = agentFacts(RECORD, VIEW);
		const blank = agentFacts({ ...RECORD, session_name: ' ' } as AgentInfo, VIEW);
		assert.deepStrictEqual([without.sessionName, without.title, blank.sessionName, blank.title], [undefined, '✳ Fix the login', undefined, '✳ Fix the login']);
	});
});

suite('Facade Framework agents: who sent the last item (VIEW-29)', () => {
	test('the source is the record\'s sender, and the text is the record\'s own: a notice keeps its title', () => {
		const text = 'Agent Maker (a3@devbox) · Blocked The CLI is waiting for a response.';
		const sent = (from: string, from_name?: string) => {
			const said = { from, text, at: RECORD.created_at, ...from_name === undefined ? {} : { from_name } };
			const facts = agentFacts({ ...RECORD, said } as AgentInfo, VIEW);
			assert.strictEqual(facts.said, text);
			return facts.saidSource;
		};
		assert.deepStrictEqual([sent('human'), sent('command_line'), sent('facade'), sent('a2', 'Maker'), sent('a2')],
			[{ kind: 'person' }, { kind: 'commandLine' }, { kind: 'facade' }, { kind: 'agent', name: 'Maker', alias: 'a2' }, { kind: 'agent', alias: 'a2' }]);
	});
});
